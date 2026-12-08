//! Evaluator-reliability readback — deterministic, advisory features over
//! registry records.
//!
//! The registry remains a registry: this module reads declarations, seals,
//! variants, and selection fossils; it never writes and never rejects an
//! experiment. The assessment is an index in `[0,1]` plus named flags and a
//! field-citing rationale — not a probability and not an automatic verdict.
//!
//! `eval_set_size` / `eval_set_unit` are verified fields for the canonical
//! `eval-set-v1` declaration (task `52a39301-a10a-4604-9afd-8d5142cb803a`):
//! the registry counts `eval_set_items` and refuses a mismatch. Any other
//! declaration is unknown; no `SmallEvalSet` flag exists until a
//! verified-size census and threshold ratification.

use crate::types::SCIENTIFIC_OUTCOME_MEASUREMENT_VOID;
use serde::{Deserialize, Serialize};

/// Validated reliability settings. `no_headroom_baseline_pass_rate` was
/// ratified at 0.75 by the operator on 2026-12-08 over the 17-seal registry
/// census; `budget_runs_per_variant` remains a provisional test fixture
/// pending a consuming procedure.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ReliabilitySettings {
    /// Baseline pass rate at or above which headroom is flagged as at risk.
    /// Must be in `[0,1)`; the seal already rejects `1.0`.
    pub no_headroom_baseline_pass_rate: f64,
    /// Minimum `max_runs` per registered variant before the budget is flagged.
    /// Must be positive.
    pub budget_runs_per_variant: u64,
}

impl Default for ReliabilitySettings {
    fn default() -> Self {
        Self {
            no_headroom_baseline_pass_rate: 0.75,
            budget_runs_per_variant: 2,
        }
    }
}

/// Reliability-settings resolution failures, classified per field so
/// callers match a variant instead of parsing a message.
#[derive(Debug, thiserror::Error)]
pub enum ReliabilitySettingsError {
    #[error("{var} must be in [0,1), got {value}")]
    NoHeadroomBaselinePassRateOutOfRange { var: &'static str, value: f64 },
    #[error("{var} must be positive, got 0")]
    BudgetRunsPerVariantZero { var: &'static str },
    #[error("{var} is not a number: {raw:?} ({source})")]
    NoHeadroomBaselinePassRateNotNumber {
        var: &'static str,
        raw: String,
        source: std::num::ParseFloatError,
    },
    #[error("{var} is not a positive integer: {raw:?} ({source})")]
    BudgetRunsPerVariantNotInteger {
        var: &'static str,
        raw: String,
        source: std::num::ParseIntError,
    },
}

impl ReliabilitySettings {
    pub const ENV_NO_HEADROOM_BASELINE_PASS_RATE: &'static str =
        "HKASK_EXPERIMENTATION_RELIABILITY_NO_HEADROOM_BASELINE_PASS_RATE";
    pub const ENV_BUDGET_RUNS_PER_VARIANT: &'static str =
        "HKASK_EXPERIMENTATION_RELIABILITY_BUDGET_RUNS_PER_VARIANT";

    pub fn validate(&self) -> Result<(), ReliabilitySettingsError> {
        if !(0.0..1.0).contains(&self.no_headroom_baseline_pass_rate) {
            return Err(
                ReliabilitySettingsError::NoHeadroomBaselinePassRateOutOfRange {
                    var: Self::ENV_NO_HEADROOM_BASELINE_PASS_RATE,
                    value: self.no_headroom_baseline_pass_rate,
                },
            );
        }
        if self.budget_runs_per_variant == 0 {
            return Err(ReliabilitySettingsError::BudgetRunsPerVariantZero {
                var: Self::ENV_BUDGET_RUNS_PER_VARIANT,
            });
        }
        Ok(())
    }

    /// Resolve settings from a lookup function. Invalid values are typed
    /// errors, never silently clamped or defaulted.
    pub fn from_lookup(
        mut get: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, ReliabilitySettingsError> {
        let mut settings = Self::default();
        if let Some(raw) = get(Self::ENV_NO_HEADROOM_BASELINE_PASS_RATE) {
            settings.no_headroom_baseline_pass_rate = raw.parse::<f64>().map_err(|source| {
                ReliabilitySettingsError::NoHeadroomBaselinePassRateNotNumber {
                    var: Self::ENV_NO_HEADROOM_BASELINE_PASS_RATE,
                    raw: raw.clone(),
                    source,
                }
            })?;
        }
        if let Some(raw) = get(Self::ENV_BUDGET_RUNS_PER_VARIANT) {
            settings.budget_runs_per_variant = raw.parse::<u64>().map_err(|source| {
                ReliabilitySettingsError::BudgetRunsPerVariantNotInteger {
                    var: Self::ENV_BUDGET_RUNS_PER_VARIANT,
                    raw: raw.clone(),
                    source,
                }
            })?;
        }
        settings.validate()?;
        Ok(settings)
    }

    pub fn from_env() -> Result<Self, ReliabilitySettingsError> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }
}

/// Features read from registry records. Every field is either typed registry
/// state or a sanctioned legacy marker; no semantic parsing of `eval_set`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReliabilityFeatures {
    pub baseline_pass_rate: Option<f64>,
    /// Verified eval-set size (canonical `eval-set-v1` only, task
    /// `52a39301`); `None` = unknown. No `SmallEvalSet` flag exists yet — the
    /// threshold is a later, census-ratified setting.
    pub eval_set_size: Option<u64>,
    pub rubric_count: usize,
    pub has_disqualifier: bool,
    pub max_runs: u64,
    pub registered_variants: u64,
    pub layer: String,
    pub prior_experiments: u64,
    pub prior_no_headroom: u64,
    pub prior_measurement_voids: u64,
}

/// Normalize a selection-fossil reason for outcome classification:
/// lowercase, and collapse every run of non-alphanumeric characters to a
/// single `-`. `no-headroom`, `NO HEADROOM`, `No_Headroom`, and the
/// em-dash form `no—headroom` all normalize to `no-headroom`.
#[must_use]
pub fn normalize_fossil(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut separator_pending = false;
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            if separator_pending && !normalized.is_empty() {
                normalized.push('-');
            }
            separator_pending = false;
            normalized.extend(ch.to_lowercase());
        } else {
            separator_pending = true;
        }
    }
    normalized
}

/// True when a reject reason carries the no-headroom marker in any
/// case/separator form.
#[must_use]
pub fn is_no_headroom_fossil(reason: &str) -> bool {
    normalize_fossil(reason).contains("no-headroom")
}

/// True when a reject reason carries the measurement-void marker in any
/// case/separator form.
#[must_use]
pub fn is_measurement_void_fossil(reason: &str) -> bool {
    normalize_fossil(reason).contains("measurement-void")
}

/// The E2 outcome instrument over one selection fossil: the typed
/// scientific outcome or a normalized reject-reason marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FossilClassification {
    pub no_headroom: bool,
    pub measurement_void: bool,
}

/// Classify one selection fossil for the combined-cycle outcome. This is
/// the single matcher for the reliability readback and the prospective
/// study's outcome instrument; the literal-substring matcher it replaces
/// missed the registry's `NO HEADROOM` case.
#[must_use]
pub fn classify_selection_fossil(
    scientific_outcome: Option<&str>,
    reject_reasons: &[String],
) -> FossilClassification {
    FossilClassification {
        no_headroom: reject_reasons
            .iter()
            .any(|reason| is_no_headroom_fossil(reason)),
        measurement_void: scientific_outcome == Some(SCIENTIFIC_OUTCOME_MEASUREMENT_VOID)
            || reject_reasons
                .iter()
                .any(|reason| is_measurement_void_fossil(reason)),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReliabilityFlag {
    NoHeadroomRisk,
    MeasurementVoidRisk,
    MissingDisqualifier,
    BudgetTooSmall,
    SparseHistory,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReliabilityAssessment {
    /// Bounded `[0,1]` index. This is not a probability.
    pub score: f64,
    pub flags: Vec<ReliabilityFlag>,
    /// One line per flag, citing the exact input fields.
    pub rationale: Vec<String>,
}

/// The deterministic rule model. One concrete implementation; no trait.
#[derive(Debug, Clone, Copy)]
pub struct RuleBasedReliabilityModel {
    settings: ReliabilitySettings,
}

impl RuleBasedReliabilityModel {
    pub fn new(settings: ReliabilitySettings) -> Self {
        Self { settings }
    }

    pub fn assess(&self, features: &ReliabilityFeatures) -> ReliabilityAssessment {
        let mut flags = Vec::new();
        let mut rationale = Vec::new();

        if let Some(rate) = features.baseline_pass_rate {
            if rate >= self.settings.no_headroom_baseline_pass_rate {
                flags.push(ReliabilityFlag::NoHeadroomRisk);
                rationale.push(format!(
                    "baseline_pass_rate={rate} >= {}",
                    self.settings.no_headroom_baseline_pass_rate
                ));
            }
        } else {
            flags.push(ReliabilityFlag::SparseHistory);
            rationale.push(
                "baseline_pass_rate is absent (design-family seal); binary headroom is unknown"
                    .to_string(),
            );
        }

        if features.prior_measurement_voids > 0 {
            flags.push(ReliabilityFlag::MeasurementVoidRisk);
            rationale.push(format!(
                "prior_measurement_voids={} in layer {}",
                features.prior_measurement_voids, features.layer
            ));
        }

        if features.layer != "scientific_hypothesis" && !features.has_disqualifier {
            flags.push(ReliabilityFlag::MissingDisqualifier);
            rationale.push(format!(
                "layer={} has no disqualifier rubric (rubric_count={})",
                features.layer, features.rubric_count
            ));
        }

        let required_runs = self
            .settings
            .budget_runs_per_variant
            .saturating_mul(features.registered_variants);
        if features.max_runs < required_runs {
            flags.push(ReliabilityFlag::BudgetTooSmall);
            rationale.push(format!(
                "max_runs={} < budget_runs_per_variant={} × registered_variants={}",
                features.max_runs,
                self.settings.budget_runs_per_variant,
                features.registered_variants
            ));
        }

        if features.prior_experiments < 3 {
            flags.push(ReliabilityFlag::SparseHistory);
            rationale.push(format!(
                "prior_experiments={} in layer {} (fewer than 3)",
                features.prior_experiments, features.layer
            ));
        }

        // A bounded index, not a probability: each distinct flag removes 0.2.
        // SparseHistory can be reached by two independent conditions; count it
        // once so the score does not double-penalize the same gap.
        let mut distinct_flags = Vec::new();
        for flag in flags {
            if !distinct_flags.contains(&flag) {
                distinct_flags.push(flag);
            }
        }
        let score = (1.0 - 0.2 * distinct_flags.len() as f64).clamp(0.0, 1.0);
        ReliabilityAssessment {
            score,
            flags: distinct_flags,
            rationale,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features() -> ReliabilityFeatures {
        ReliabilityFeatures {
            baseline_pass_rate: Some(0.5),
            eval_set_size: Some(12),
            rubric_count: 3,
            has_disqualifier: true,
            max_runs: 20,
            registered_variants: 2,
            layer: "skill".to_string(),
            prior_experiments: 5,
            prior_no_headroom: 0,
            prior_measurement_voids: 0,
        }
    }

    #[test]
    fn defaults_are_valid_and_ratified() {
        let settings = ReliabilitySettings::default();
        assert_eq!(settings.no_headroom_baseline_pass_rate, 0.75);
        assert_eq!(settings.budget_runs_per_variant, 2);
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn invalid_settings_are_typed_errors() {
        let mut settings = ReliabilitySettings {
            no_headroom_baseline_pass_rate: 1.0,
            ..ReliabilitySettings::default()
        };
        assert!(settings.validate().is_err());
        settings.no_headroom_baseline_pass_rate = 0.95;
        settings.budget_runs_per_variant = 0;
        assert!(settings.validate().is_err());
    }

    #[test]
    fn lookup_parses_overrides_and_rejects_bad_values() {
        let settings = ReliabilitySettings::from_lookup(|key| match key {
            ReliabilitySettings::ENV_NO_HEADROOM_BASELINE_PASS_RATE => Some("0.9".to_string()),
            ReliabilitySettings::ENV_BUDGET_RUNS_PER_VARIANT => Some("3".to_string()),
            _ => None,
        })
        .expect("valid overrides");
        assert_eq!(settings.no_headroom_baseline_pass_rate, 0.9);
        assert_eq!(settings.budget_runs_per_variant, 3);

        let bad = ReliabilitySettings::from_lookup(|key| match key {
            ReliabilitySettings::ENV_NO_HEADROOM_BASELINE_PASS_RATE => Some("1.0".to_string()),
            _ => None,
        });
        assert!(bad.is_err(), "1.0 is the seal's saturation boundary");
    }

    #[test]
    fn healthy_features_produce_no_flags() {
        let assessment =
            RuleBasedReliabilityModel::new(ReliabilitySettings::default()).assess(&features());
        assert!(assessment.flags.is_empty());
        assert_eq!(assessment.score, 1.0);
        assert!(assessment.rationale.is_empty());
    }

    #[test]
    fn near_saturated_baseline_is_flagged() {
        let mut input = features();
        input.baseline_pass_rate = Some(0.97);
        let assessment =
            RuleBasedReliabilityModel::new(ReliabilitySettings::default()).assess(&input);
        assert!(assessment.flags.contains(&ReliabilityFlag::NoHeadroomRisk));
        assert!(assessment.rationale[0].contains("baseline_pass_rate=0.97"));
    }

    #[test]
    fn missing_disqualifier_and_small_budget_are_flagged() {
        let mut input = features();
        input.has_disqualifier = false;
        input.max_runs = 3;
        input.registered_variants = 2;
        let assessment =
            RuleBasedReliabilityModel::new(ReliabilitySettings::default()).assess(&input);
        assert!(
            assessment
                .flags
                .contains(&ReliabilityFlag::MissingDisqualifier)
        );
        assert!(assessment.flags.contains(&ReliabilityFlag::BudgetTooSmall));
    }

    #[test]
    fn sparse_history_is_explicit_for_design_family_seals() {
        let mut input = features();
        input.baseline_pass_rate = None;
        input.prior_experiments = 0;
        let assessment =
            RuleBasedReliabilityModel::new(ReliabilitySettings::default()).assess(&input);
        assert!(assessment.flags.contains(&ReliabilityFlag::SparseHistory));
        assert_eq!(
            assessment
                .flags
                .iter()
                .filter(|flag| **flag == ReliabilityFlag::SparseHistory)
                .count(),
            1,
            "the same gap must not be double-counted"
        );
        assert!(
            assessment
                .rationale
                .iter()
                .any(|line| line.contains("design-family seal"))
        );
    }

    #[test]
    fn score_is_bounded_and_not_a_probability() {
        let mut input = features();
        input.baseline_pass_rate = Some(0.99);
        input.has_disqualifier = false;
        input.max_runs = 0;
        input.prior_measurement_voids = 2;
        input.prior_experiments = 0;
        let assessment =
            RuleBasedReliabilityModel::new(ReliabilitySettings::default()).assess(&input);
        assert!(assessment.score >= 0.0 && assessment.score <= 1.0);
        assert_eq!(assessment.flags.len(), 5);
        assert_eq!(assessment.score, 0.0);
    }

    #[test]
    fn fossil_normalization_ignores_case_and_separators() {
        for reason in [
            "no-headroom (§5 Q6): the measured baseline saturated",
            "NO HEADROOM — the predeclared eval set does not discriminate",
            "No_Headroom: baseline at ceiling",
            "no—headroom: em dash",
            "  NO   HEADROOM  ",
        ] {
            assert!(is_no_headroom_fossil(reason), "missed {reason:?}");
        }
        for reason in [
            "measurement-void for calibration purposes",
            "MEASUREMENT VOID — instrument unusable",
            "Measurement_Void",
        ] {
            assert!(is_measurement_void_fossil(reason), "missed {reason:?}");
        }
        assert!(!is_no_headroom_fossil(
            "tie within the declared 30pp noise band"
        ));
        assert!(!is_measurement_void_fossil(
            "tie within the declared 30pp noise band"
        ));
    }

    #[test]
    fn fossil_classifier_reproduces_the_registry_cycle_cases() {
        // The four combined-cycle fossils in the 2026-12-07 registry census.
        let literal = classify_selection_fossil(
            None,
            &["no-headroom (§5 Q6): the measured baseline saturated at pass rate 1.0".to_string()],
        );
        assert_eq!(
            literal,
            FossilClassification {
                no_headroom: true,
                measurement_void: false
            }
        );

        let upper_space = classify_selection_fossil(
            None,
            &["NO HEADROOM — the predeclared eval set does not discriminate".to_string()],
        );
        assert_eq!(
            upper_space, literal,
            "the case/separator variant must match"
        );

        let typed = classify_selection_fossil(Some(SCIENTIFIC_OUTCOME_MEASUREMENT_VOID), &[]);
        assert_eq!(
            typed,
            FossilClassification {
                no_headroom: false,
                measurement_void: true
            }
        );

        let worded = classify_selection_fossil(
            None,
            &["drift-twin instrument: measurement-void for calibration purposes".to_string()],
        );
        assert_eq!(worded, typed);

        // A healthy rejection is neither cycle.
        let healthy = classify_selection_fossil(
            None,
            &["tie within the declared 30pp noise band: +16.7pp".to_string()],
        );
        assert_eq!(
            healthy,
            FossilClassification {
                no_headroom: false,
                measurement_void: false
            }
        );
    }
}
