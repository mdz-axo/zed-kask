//! File-based cascade measurement over a qualified training route.
//!
//! Standalone instrument crate: it links `aprender-train` (the `entrenar`
//! library) in its own Cargo workspace because that dependency's SQLite
//! stack conflicts with the root zed-kask workspace. It records LoRA
//! parameter/optimizer trajectories with explicit coupling contracts and
//! computes finite-difference response propagators. It does not claim a
//! collective, wave-like, or thermodynamic mechanism.

pub mod hashing;
pub mod model;
pub mod propagator;
pub mod recorder;

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

pub const CASCADE_HARNESS: &str = concat!("dme-cascade/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LoraModule {
    QProj,
    VProj,
}

impl LoraModule {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QProj => "q",
            Self::VProj => "v",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "q" | "q_proj" => Some(Self::QProj),
            "v" | "v_proj" => Some(Self::VProj),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LoraFactor {
    A,
    B,
}

impl LoraFactor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "a" | "A" => Some(Self::A),
            "b" | "B" => Some(Self::B),
            _ => None,
        }
    }
}

/// One scalar coordinate in the LoRA parameter state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub struct ParameterId {
    pub layer: usize,
    pub module: LoraModule,
    pub factor: LoraFactor,
    pub index: usize,
}

impl ParameterId {
    /// Same tensor site, ignoring the flat coordinate within the tensor.
    #[must_use]
    pub fn same_site(self, other: Self) -> bool {
        self.layer == other.layer && self.module == other.module && self.factor == other.factor
    }
}

impl fmt::Display for ParameterId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}_{}:{}:{}",
            self.module.as_str(),
            self.factor.as_str(),
            self.layer,
            self.index
        )
    }
}

impl FromStr for ParameterId {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = value.split(':').collect();
        if parts.len() != 3 {
            return Err(format!(
                "parameter id must be <module>_<factor>:<layer>:<index>, got {value:?}"
            ));
        }
        let (module, factor) = parts[0]
            .split_once('_')
            .ok_or_else(|| format!("parameter id {value:?} lacks module_factor"))?;
        Ok(Self {
            module: LoraModule::parse(module)
                .ok_or_else(|| format!("unknown LoRA module {module:?}"))?,
            factor: LoraFactor::parse(factor)
                .ok_or_else(|| format!("unknown LoRA factor {factor:?}"))?,
            layer: parts[1]
                .parse()
                .map_err(|_| format!("invalid layer in {value:?}"))?,
            index: parts[2]
                .parse()
                .map_err(|_| format!("invalid index in {value:?}"))?,
        })
    }
}

/// A contiguous range of coordinates in one LoRA tensor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParameterSelector {
    pub module: LoraModule,
    pub factor: LoraFactor,
    pub layer: usize,
    pub start: usize,
    pub end: usize,
}

impl ParameterSelector {
    pub fn ids(&self) -> Vec<ParameterId> {
        (self.start..self.end)
            .map(|index| ParameterId {
                layer: self.layer,
                module: self.module,
                factor: self.factor,
                index,
            })
            .collect()
    }
}

impl FromStr for ParameterSelector {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let parts: Vec<&str> = value.split(':').collect();
        if parts.len() != 3 {
            return Err(format!(
                "selector must be <module>_<factor>:<layer>:<start>-<end>, got {value:?}"
            ));
        }
        let (module, factor) = parts[0]
            .split_once('_')
            .ok_or_else(|| format!("selector {value:?} lacks module_factor"))?;
        let (start, end) = match parts[2].split_once('-') {
            Some((start, end)) => (start, end),
            None => (parts[2], parts[2]),
        };
        let start: usize = start
            .parse()
            .map_err(|_| format!("invalid selector start in {value:?}"))?;
        let end: usize = end
            .parse()
            .map_err(|_| format!("invalid selector end in {value:?}"))?;
        let end = if parts[2].contains('-') {
            end
        } else {
            end.saturating_add(1)
        };
        if end <= start {
            return Err(format!("selector range is empty in {value:?}"));
        }
        Ok(Self {
            module: LoraModule::parse(module)
                .ok_or_else(|| format!("unknown LoRA module {module:?}"))?,
            factor: LoraFactor::parse(factor)
                .ok_or_else(|| format!("unknown LoRA factor {factor:?}"))?,
            layer: parts[1]
                .parse()
                .map_err(|_| format!("invalid selector layer in {value:?}"))?,
            start,
            end,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InterventionSpec {
    /// One-based training step at which the perturbation is applied.
    pub step: usize,
    pub parameter: ParameterId,
    pub delta: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parameter_id_round_trips() {
        let id: ParameterId = "q_a:3:17".parse().unwrap();
        assert_eq!(id.layer, 3);
        assert_eq!(id.index, 17);
        assert_eq!(id.to_string(), "q_a:3:17");
    }

    #[test]
    fn selector_parses_single_and_range() {
        let single: ParameterSelector = "v_b:2:7".parse().unwrap();
        assert_eq!(single.ids().len(), 1);
        assert_eq!(single.ids()[0].index, 7);

        let range: ParameterSelector = "q_a:1:4-8".parse().unwrap();
        assert_eq!(range.ids().len(), 4);
        assert_eq!(range.ids()[0].index, 4);
        assert_eq!(range.ids()[3].index, 7);
    }

    #[test]
    fn selector_rejects_empty_range() {
        assert!("q_a:0:5-5".parse::<ParameterSelector>().is_err());
    }

    #[test]
    fn same_site_ignores_flat_coordinate() {
        let base = ParameterId {
            layer: 2,
            module: LoraModule::QProj,
            factor: LoraFactor::A,
            index: 0,
        };
        let same = ParameterId { index: 17, ..base };
        let other_factor = ParameterId {
            factor: LoraFactor::B,
            ..base
        };
        assert!(base.same_site(same));
        assert!(!base.same_site(other_factor));
    }
}
