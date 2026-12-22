//! Dual-axis domain-selection logic (P5.4 / P8.1).
//!
//! The two universal axes — state (Dublin Core) and process (PKO) — are
//! always available. Domain supplements (SEPIO, GOLEM, ML-Schema, RDF
//! Data Cube, OMC — the `OntologyNamespace` variants) layer on top where the
//! universal axes aren't specific enough for a domain.
//!
//! The domain ontology replaces the *process* axis when the domain has a
//! richer process vocabulary; the state axis stays Dublin Core so the artifact
//! remains identifiable and retrievable. Domain selection is explicit: an
//! unknown or empty hint returns `None` rather than inventing an anchor.

use crate::data_cube;
use crate::dc_bibo;
use crate::golem;
use crate::omc;
use crate::pko;
use crate::sumo;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A Dublin Core concept URI (re-exported here for axis consumers).
pub type DcConcept = dc_bibo::DcConcept;
/// A PKO concept URI (re-exported here for axis consumers).
pub type PkoConcept = pko::PkoConcept;

/// Which axis of the dual-axis ontological framework (P5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OntologyAxis {
    /// Process (flow) axis — PKO: how did this come to be?
    Pko,
    /// State (entity) axis — Dublin Core + BIBO: what is this?
    DcBibo,
}

/// Domain supplement namespace — which domain-specific ontology (P8.1).
///
/// The process axis is *replaced* (not augmented) by the domain ontology
/// when the domain has a richer process vocabulary. The state axis stays
/// Dublin Core so the artifact remains identifiable regardless of domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OntologyNamespace {
    /// SEPIO — scientific evidence and provenance: evidence, support,
    /// dispute, contradiction, confidence.
    Sepio,
    /// GOLEM narrative ontology — literature, narrative, persona.
    Golem,
    /// ML-Schema — machine-learning experiments.
    MlSchema,
    /// W3C RDF Data Cube — statistical data represented as RDF cubes.
    DataCube,
    /// MovieLabs OMC (Ontology for Media Creation) — media production
    /// workflows: creative works, scenes, shots, assets, captures.
    Omc,
    /// SUMO (Suggested Upper Merged Ontology) — the published upper ontology.
    /// Provides foundational categories (Entity, Process, Object, Agent).
    Sumo,
}

impl std::str::FromStr for OntologyNamespace {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "sepio" => Ok(OntologyNamespace::Sepio),
            "golem" => Ok(OntologyNamespace::Golem),
            "mlschema" | "ml_schema" | "ml-schema" => Ok(OntologyNamespace::MlSchema),
            "data_cube" | "data-cube" => Ok(OntologyNamespace::DataCube),
            "omc" => Ok(OntologyNamespace::Omc),
            "sumo" => Ok(OntologyNamespace::Sumo),
            _ => Err(format!("Unknown ontology namespace: {s}")),
        }
    }
}

impl std::fmt::Display for OntologyNamespace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OntologyNamespace::Sepio => write!(f, "sepio"),
            OntologyNamespace::Golem => write!(f, "golem"),
            OntologyNamespace::MlSchema => write!(f, "mlschema"),
            OntologyNamespace::DataCube => write!(f, "data_cube"),
            OntologyNamespace::Omc => write!(f, "omc"),
            OntologyNamespace::Sumo => write!(f, "sumo"),
        }
    }
}

/// Domain ontology tier for content produced by an MCP tool.
///
/// Every piece of content in hKask exists within the 3-tier ontology
/// weighting — different ontologies carry different confidence baselines
/// and information density expectations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OntologyAnchor {
    /// Process axis (PKO) or state axis (DC+BIBO) — dual-axis framework (P5.4).
    /// `concept` is the canonical concept URI, e.g. "pko:StepExecution" or "bibo:Article".
    DualAxis { axis: OntologyAxis, concept: String },
    /// Domain supplement — SEPIO, GOLEM, ML-Schema, RDF Data Cube, OMC, or
    /// SUMO (P8.1), layered on top of the dual-axis core for domain precision.
    DomainSupplement {
        namespace: OntologyNamespace,
        concept: String,
    },
}

impl OntologyAnchor {
    /// Return the information density expectation for this ontology tier.
    /// hKask tuning choices (not values derived from any published
    /// source): ML-Schema/Data Cube-tagged statistical passages carry denser
    /// extractable content than the baseline. Pinned by
    /// `ontology_anchor_density_factors` in the condenser; adjust only with
    /// condenser-quality evidence.
    pub fn density_factor(&self) -> f64 {
        match self {
            OntologyAnchor::DualAxis { axis, .. } => match axis {
                OntologyAxis::Pko => 1.0,
                OntologyAxis::DcBibo => 1.0,
            },
            OntologyAnchor::DomainSupplement { namespace, .. } => match namespace {
                OntologyNamespace::Sepio => 1.0,
                OntologyNamespace::Golem => 1.0,
                OntologyNamespace::MlSchema => 1.1,
                OntologyNamespace::DataCube => 1.1,
                OntologyNamespace::Omc => 1.0,
                OntologyNamespace::Sumo => 1.0,
            },
        }
    }

    /// Which axis of the dual-axis framework this anchor belongs to (P5.4).
    pub fn axis(&self) -> Option<OntologyAxis> {
        match self {
            OntologyAnchor::DualAxis { axis, .. } => Some(*axis),
            OntologyAnchor::DomainSupplement { .. } => None,
        }
    }

    /// Human-readable label for the ontology tier.
    pub fn tier_label(&self) -> &str {
        match self {
            OntologyAnchor::DualAxis { .. } => "dual_axis",
            OntologyAnchor::DomainSupplement { .. } => "domain_supplement",
        }
    }
}

/// Select an ontology anchor only for an explicit domain mapping.
///
/// `domain` is a domain hint supplied by the calling server or overridden per
/// request. Bare domains and tool-style names use the same token matching.
/// Unknown and empty hints return `None`. A statistical source name alone does
/// not establish an RDF Data Cube mapping; only the explicit cube hints do.
/// Term resolution is separate and has its own derived-concept registry.
pub fn select_ontology_anchor(domain: &str) -> Option<OntologyAnchor> {
    let lower = domain.trim().to_lowercase();
    // Helper: does the hint start with the keyword, or contain it as a
    // token (preceded by `_` or space)? This matches both "finance" (exact)
    // and "company_profile" / "stock_screener" (tool-style) without
    // substring false positives ("logistics" does not match "log").
    let matches_kw = |kw: &str| -> bool {
        lower == kw
            || lower.starts_with(kw)
            || lower.contains(&format!("_{kw}"))
            || lower.contains(&format!(" {kw}"))
    };
    if matches_kw("sumo") {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::Sumo,
            concept: sumo::ENTITY.to_string(),
        });
    }
    // A domain hint does not prove that a FRED series or World Bank
    // indicator is an RDF cube. Only explicitly cube-shaped output takes
    // this specialized anchor; other statistical hints return `None`.
    if ["data_cube", "data-cube", "statistical_cube"]
        .iter()
        .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::DataCube,
            concept: data_cube::DATA_SET.to_string(),
        });
    }
    // Scientific reasoning → SEPIO.
    if [
        "science",
        "scientific",
        "research",
        "hypothesis",
        "evidence",
    ]
    .iter()
    .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::Sepio,
            concept: dc_bibo::TEXT.to_string(),
        });
    }
    // Narrative / literature → GOLEM.
    if [
        "narrative",
        "literature",
        "persona",
        "author",
        "corpus",
        // "replica" removed — persona/replica system deleted
    ]
    .iter()
    .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::Golem,
            concept: golem::WORK.to_string(),
        });
    }
    // ML training → ML-Schema.
    if ["training", "ml", "adapter", "sweep", "lora"]
        .iter()
        .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::MlSchema,
            concept: dc_bibo::DATASET.to_string(),
        });
    }
    // Media creation → OMC. The media server anchors its own artifacts via
    // `omc::tool_to_omc` directly, but the condenser derives anchors from
    // tool names for EVERY tool result. Keywords are the media-server
    // tool-name tokens; deliberately generic tokens ("model", "job",
    // "workflow", "prompt") are excluded — they are not media-specific
    // and would misroute other domains' tools.
    if [
        "media",
        "image",
        "video",
        "audio",
        "gallery",
        "face",
        "speech",
        "voice",
        "transcribe",
        "meme",
        "collage",
        "album",
        "gif",
        "upscale",
    ]
    .iter()
    .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DomainSupplement {
            namespace: OntologyNamespace::Omc,
            concept: omc::CREATIVE_WORK.to_string(),
        });
    }
    // Process workflows → PKO dual-axis. Forecasting and scenario-building
    // are processes (operator decision 2026-08-29) — a forecast is a
    // procedure producing a projection, not a financial instrument.
    if [
        "kanban",
        "board",
        "task",
        "spec",
        "skill",
        "docproc",
        "curator",
        "kata",
        "condenser",
        "forecast",
        "scenario",
    ]
    .iter()
    .any(|kw| matches_kw(kw))
    {
        return Some(OntologyAnchor::DualAxis {
            axis: OntologyAxis::Pko,
            concept: pko::PROCEDURE.to_string(),
        });
    }

    // Entity metadata → DC+BIBO dual-axis.
    if ["file", "web", "registry"].iter().any(|kw| matches_kw(kw)) {
        return Some(OntologyAnchor::DualAxis {
            axis: OntologyAxis::DcBibo,
            concept: dc_bibo::TEXT.to_string(),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pin the operator decision (2026-08-29): forecasting and
    /// scenario-building are processes → PKO.
    #[test]
    fn dispatch_routes_concepts_to_ontologies_that_have_them() {
        for domain in ["forecast", "scenario", "scenario_build"] {
            assert_eq!(
                select_ontology_anchor(domain),
                Some(OntologyAnchor::DualAxis {
                    axis: OntologyAxis::Pko,
                    concept: pko::PROCEDURE.to_string(),
                }),
                "domain '{domain}' must anchor on the PKO process axis"
            );
        }

        assert_eq!(
            select_ontology_anchor("data_cube"),
            Some(OntologyAnchor::DomainSupplement {
                namespace: OntologyNamespace::DataCube,
                concept: data_cube::DATA_SET.to_string(),
            })
        );
        for domain in ["fred", "dbnomics", "worldbank", "sdmx:SeriesKey"] {
            assert_eq!(
                select_ontology_anchor(domain),
                None,
                "a statistical hint alone does not establish a cube: {domain}"
            );
        }
        for domain in [
            "generate_image",
            "gallery_search",
            "video_clip",
            "face_register",
            "generate_speech",
            "transcribe",
            "image_create_collage",
            "video_to_gif",
        ] {
            assert_eq!(
                select_ontology_anchor(domain),
                Some(OntologyAnchor::DomainSupplement {
                    namespace: OntologyNamespace::Omc,
                    concept: omc::CREATIVE_WORK.to_string(),
                }),
                "media tool '{domain}' must anchor on the OMC supplement"
            );
        }
    }

    #[test]
    fn explicit_sumo_domain_uses_the_published_namespace() {
        assert_eq!(
            select_ontology_anchor("sumo"),
            Some(OntologyAnchor::DomainSupplement {
                namespace: OntologyNamespace::Sumo,
                concept: sumo::ENTITY.to_string(),
            })
        );
    }

    #[test]
    fn legacy_core_anchor_is_rejected() {
        let error = serde_json::from_value::<OntologyAnchor>(serde_json::json!("core"))
            .expect_err("the removed core variant must not deserialize");
        assert!(
            error.to_string().contains("unknown variant"),
            "named legacy-variant rejection: {error}"
        );
    }

    #[test]
    fn unknown_and_empty_domains_return_none() {
        for domain in ["quantum", "logistics", "somewhere_new", "", "   "] {
            assert_eq!(
                select_ontology_anchor(domain),
                None,
                "domain {domain:?} has no explicit mapping"
            );
        }
    }
}
