//! Validation mode for `onto_anchor` — check an existing concept claim
//! against the pinned registries. Inspired by K-Dense-AI's
//! `ontology-term-resolution` validation statuses, adapted for our
//! pinned-source architecture (no live API calls, no network).
//!
//! Validation is purely deterministic: it reads the pinned index and derived
//! registry, checks fields against expectations, and returns a status from a
//! closed vocabulary. `NotFound` means "not in loaded vocabularies," not
//! "doesn't exist globally."

use crate::derived;
use crate::published;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The result of validating a concept claim.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct ValidationResult {
    /// The concept that was validated.
    pub concept: String,
    /// Validation status from the closed set.
    pub status: ValidationStatus,
    /// Human-readable detail explaining the status.
    pub detail: String,
    /// The actual primary label, when the concept exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_label: Option<String>,
    /// Replacement concept, when status is `Superseded`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
}

/// Closed vocabulary of validation outcomes. Warnings (`MatchedSynonym`,
/// `NotAClass`, `ObsoleteLabelPrefix`) indicate the concept exists but
/// something is slightly off; failures indicate the claim should not be
/// trusted.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ValidationStatus {
    /// Exists, current, consistent with all assertions.
    Ok,
    /// Claimed label is a synonym; primary label differs. (warn)
    MatchedSynonym,
    /// No such concept in any loaded vocabulary. (fail)
    NotFound,
    /// Publisher marked the concept deprecated. (fail)
    Deprecated,
    /// Publisher marked the concept superseded; `replacement` gives the
    /// successor. (fail)
    Superseded,
    /// Claimed label matches neither the primary name nor any published
    /// label. (fail)
    LabelMismatch,
    /// Concept exists but in a different namespace than expected. (fail)
    WrongNamespace,
    /// Concept is a property/relation/instance, not a class. (warn)
    NotAClass,
    /// The term's name or a label carries an `obsolete_` prefix — a
    /// heuristic smell that the term may be obsolete even when the
    /// publisher has not explicitly marked it deprecated. (warn)
    ObsoleteLabelPrefix,
}

impl ValidationStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ValidationStatus::Ok => "ok",
            ValidationStatus::MatchedSynonym => "matched_synonym",
            ValidationStatus::NotFound => "not_found",
            ValidationStatus::Deprecated => "deprecated",
            ValidationStatus::Superseded => "superseded",
            ValidationStatus::LabelMismatch => "label_mismatch",
            ValidationStatus::WrongNamespace => "wrong_namespace",
            ValidationStatus::NotAClass => "not_a_class",
            ValidationStatus::ObsoleteLabelPrefix => "obsolete_label_prefix",
        }
    }

    /// Whether this status is a warning (concept exists but something is off)
    /// rather than a failure (claim should not be trusted).
    pub fn is_warning(&self) -> bool {
        matches!(
            self,
            ValidationStatus::MatchedSynonym
                | ValidationStatus::NotAClass
                | ValidationStatus::ObsoleteLabelPrefix
        )
    }
}

/// Expectations for validation. All fields are optional; omitted fields are
/// not checked.
pub struct ValidateQuery<'a> {
    /// The concept URI to validate (e.g. "sumo:Game", "schema:Game").
    pub concept: &'a str,
    /// Expected namespace (e.g. "SUMO", "schema.org").
    pub expect_namespace: Option<&'a str>,
    /// Expected label — checked against the primary name and published labels.
    pub expect_label: Option<&'a str>,
}

/// Validate a concept claim against the pinned registries.
///
/// Checks, in order:
/// 1. Concept exists in published vocabularies or derived registry
/// 2. Publisher status (deprecated / superseded)
/// 3. Namespace matches expectation (if provided)
/// 4. Label matches name or published labels (if provided)
/// 5. Kind is "class" (warning if not)
pub fn validate_concept(query: &ValidateQuery) -> ValidationResult {
    let concept = query.concept.trim();

    // Check published vocabularies first.
    if let Some(term) = published::get(concept) {
        return validate_published(term, query);
    }

    // Check derived registry.
    if let Some(derived_concept) = derived::resolve_derived(concept) {
        return validate_derived(derived_concept, query);
    }

    // Not found anywhere.
    ValidationResult {
        concept: concept.to_string(),
        status: ValidationStatus::NotFound,
        detail: format!(
            "No concept '{concept}' in any loaded vocabulary or the derived registry. \
             NotFound means absent from our pinned sources, not proof of global nonexistence."
        ),
        actual_label: None,
        replacement: None,
    }
}

fn validate_published(term: &published::PublishedTerm, query: &ValidateQuery) -> ValidationResult {
    let concept = term.concept;
    let actual_label = term.name.to_string();

    // Check publisher status.
    if term.status == "deprecated" {
        let detail = format!(
            "'{concept}' is marked deprecated by the publisher ({}).",
            term.namespace
        );
        return ValidationResult {
            concept: concept.to_string(),
            status: ValidationStatus::Deprecated,
            detail,
            actual_label: Some(actual_label),
            replacement: None,
        };
    }

    if let Some(replacement) = term.status.strip_prefix("superseded_by:") {
        let detail = format!(
            "'{concept}' is superseded by '{replacement}' per the publisher ({}).",
            term.namespace
        );
        return ValidationResult {
            concept: concept.to_string(),
            status: ValidationStatus::Superseded,
            detail,
            actual_label: Some(actual_label),
            replacement: Some(replacement.to_string()),
        };
    }

    // Check namespace expectation.
    if let Some(expected) = query.expect_namespace {
        if term.namespace != expected {
            let detail = format!(
                "'{concept}' is in namespace '{}', expected '{}'.",
                term.namespace, expected
            );
            return ValidationResult {
                concept: concept.to_string(),
                status: ValidationStatus::WrongNamespace,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        }
    }

    // Check label expectation.
    if let Some(expected_label) = query.expect_label {
        let normalized_expected = published::normalize(expected_label);
        let normalized_name = published::normalize(term.name);

        if normalized_expected == normalized_name {
            // Label matches primary name — continue to kind check.
        } else if term
            .labels
            .iter()
            .any(|label| published::normalize(label) == normalized_expected)
        {
            let detail = format!(
                "'{expected_label}' is a published label (synonym) of '{concept}'; \
                 primary label is '{}'.",
                term.name
            );
            return ValidationResult {
                concept: concept.to_string(),
                status: ValidationStatus::MatchedSynonym,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        } else {
            let detail = format!(
                "'{expected_label}' matches neither the primary label '{}' nor any \
                 published label of '{concept}'.",
                term.name
            );
            return ValidationResult {
                concept: concept.to_string(),
                status: ValidationStatus::LabelMismatch,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        }
    }

    // Check kind — warn if not a class.
    if term.kind != "class" {
        let detail = format!("'{concept}' has kind '{}', not 'class'.", term.kind);
        return ValidationResult {
            concept: concept.to_string(),
            status: ValidationStatus::NotAClass,
            detail,
            actual_label: Some(actual_label),
            replacement: None,
        };
    }

    // Heuristic: detect `obsolete_` prefix in the name or any label.
    // From K-Dense curation rules: "Obsoletion is not deletion — the ID
    // keeps resolving, and its label is usually prefixed `obsolete_`.
    // That prefix is a useful smell in any metadata file." This catches
    // terms the publisher has not explicitly marked deprecated.
    let name_has_prefix = term.name.to_lowercase().starts_with("obsolete_");
    let label_has_prefix = term
        .labels
        .iter()
        .any(|label| label.to_lowercase().starts_with("obsolete_"));
    if name_has_prefix || label_has_prefix {
        let detail = format!(
            "'{concept}' carries an `obsolete_` prefix in its name or labels — \
             a heuristic smell that the term may be obsolete even though the \
             publisher has not explicitly marked it deprecated. Verify against \
             the publisher's current release before relying on this term."
        );
        return ValidationResult {
            concept: concept.to_string(),
            status: ValidationStatus::ObsoleteLabelPrefix,
            detail,
            actual_label: Some(actual_label),
            replacement: None,
        };
    }

    let detail = format!(
        "'{concept}' exists in {}, is current, and is consistent with all assertions.",
        term.namespace
    );
    ValidationResult {
        concept: concept.to_string(),
        status: ValidationStatus::Ok,
        detail,
        actual_label: Some(actual_label),
        replacement: None,
    }
}

fn validate_derived(concept: &derived::DerivedConcept, query: &ValidateQuery) -> ValidationResult {
    let concept_id = format!("derived:{}", concept.term);
    let actual_label = concept.term.replace('_', " ");

    // Check namespace expectation.
    if let Some(expected) = query.expect_namespace {
        if expected != "derived" {
            let detail = format!(
                "'{}' is in the derived registry, expected namespace '{}'.",
                concept.term, expected
            );
            return ValidationResult {
                concept: concept_id,
                status: ValidationStatus::WrongNamespace,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        }
    }

    // Check label expectation against term name and aliases.
    if let Some(expected_label) = query.expect_label {
        let normalized_expected = published::normalize(expected_label);
        let normalized_term = published::normalize(concept.term);

        if normalized_expected == normalized_term {
            // Matches primary term name — OK.
        } else if concept
            .aliases
            .iter()
            .any(|alias| published::normalize(alias) == normalized_expected)
        {
            let detail = format!(
                "'{expected_label}' is an alias of '{}'; primary term is '{}'.",
                concept.term, concept.term
            );
            return ValidationResult {
                concept: concept_id,
                status: ValidationStatus::MatchedSynonym,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        } else {
            let detail = format!(
                "'{expected_label}' matches neither the term '{}' nor any alias.",
                concept.term
            );
            return ValidationResult {
                concept: concept_id,
                status: ValidationStatus::LabelMismatch,
                detail,
                actual_label: Some(actual_label),
                replacement: None,
            };
        }
    }

    // Derived concepts are always "classes" in our model — no kind check needed.
    let detail = format!(
        "'{}' exists in the derived registry with authority: {}.",
        concept.term, concept.authority
    );
    ValidationResult {
        concept: concept_id,
        status: ValidationStatus::Ok,
        detail,
        actual_label: Some(actual_label),
        replacement: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_class_concept_passes() {
        let result = validate_concept(&ValidateQuery {
            concept: "sumo:Game",
            expect_namespace: Some("SUMO"),
            expect_label: Some("Game"),
        });
        assert_eq!(result.status, ValidationStatus::Ok);
        assert_eq!(result.actual_label.as_deref(), Some("Game"));
    }

    #[test]
    fn nonexistent_concept_fails_not_found() {
        let result = validate_concept(&ValidateQuery {
            concept: "sumo:NonexistentConcept",
            expect_namespace: None,
            expect_label: None,
        });
        assert_eq!(result.status, ValidationStatus::NotFound);
        assert!(result.detail.contains("NotFound"));
    }

    #[test]
    fn wrong_namespace_fails() {
        let result = validate_concept(&ValidateQuery {
            concept: "sumo:Game",
            expect_namespace: Some("schema.org"),
            expect_label: None,
        });
        assert_eq!(result.status, ValidationStatus::WrongNamespace);
        assert!(result.detail.contains("SUMO"));
        assert!(result.detail.contains("schema.org"));
    }

    #[test]
    fn label_mismatch_fails() {
        let result = validate_concept(&ValidateQuery {
            concept: "sumo:Game",
            expect_namespace: None,
            expect_label: Some("CompletelyWrongLabel"),
        });
        assert_eq!(result.status, ValidationStatus::LabelMismatch);
        assert!(result.detail.contains("CompletelyWrongLabel"));
    }

    #[test]
    fn non_class_kind_warns() {
        // sumo:ProbabilityFn is a relation, not a class.
        let result = validate_concept(&ValidateQuery {
            concept: "sumo:ProbabilityFn",
            expect_namespace: None,
            expect_label: None,
        });
        assert_eq!(result.status, ValidationStatus::NotAClass);
        assert!(result.status.is_warning());
    }

    #[test]
    fn derived_concept_validates() {
        let result = validate_concept(&ValidateQuery {
            concept: "net margin",
            expect_namespace: Some("derived"),
            expect_label: Some("net margin"),
        });
        assert_eq!(result.status, ValidationStatus::Ok);
        assert!(result.detail.contains("derived registry"));
    }

    #[test]
    fn derived_alias_matches_as_synonym() {
        let result = validate_concept(&ValidateQuery {
            concept: "net margin",
            expect_namespace: None,
            expect_label: Some("npm"),
        });
        assert_eq!(result.status, ValidationStatus::MatchedSynonym);
        assert!(result.status.is_warning());
    }

    #[test]
    fn derived_wrong_namespace_fails() {
        let result = validate_concept(&ValidateQuery {
            concept: "net margin",
            expect_namespace: Some("SUMO"),
            expect_label: None,
        });
        assert_eq!(result.status, ValidationStatus::WrongNamespace);
    }

    #[test]
    fn status_as_str_covers_all_variants() {
        assert_eq!(ValidationStatus::Ok.as_str(), "ok");
        assert_eq!(ValidationStatus::MatchedSynonym.as_str(), "matched_synonym");
        assert_eq!(ValidationStatus::NotFound.as_str(), "not_found");
        assert_eq!(ValidationStatus::Deprecated.as_str(), "deprecated");
        assert_eq!(ValidationStatus::Superseded.as_str(), "superseded");
        assert_eq!(ValidationStatus::LabelMismatch.as_str(), "label_mismatch");
        assert_eq!(ValidationStatus::WrongNamespace.as_str(), "wrong_namespace");
        assert_eq!(ValidationStatus::NotAClass.as_str(), "not_a_class");
        assert_eq!(
            ValidationStatus::ObsoleteLabelPrefix.as_str(),
            "obsolete_label_prefix"
        );
    }

    #[test]
    fn warnings_are_distinguished_from_failures() {
        assert!(ValidationStatus::MatchedSynonym.is_warning());
        assert!(ValidationStatus::NotAClass.is_warning());
        assert!(ValidationStatus::ObsoleteLabelPrefix.is_warning());
        assert!(!ValidationStatus::Ok.is_warning());
        assert!(!ValidationStatus::NotFound.is_warning());
        assert!(!ValidationStatus::Deprecated.is_warning());
        assert!(!ValidationStatus::Superseded.is_warning());
        assert!(!ValidationStatus::LabelMismatch.is_warning());
        assert!(!ValidationStatus::WrongNamespace.is_warning());
    }

    #[test]
    fn validation_result_serializes_to_snake_case() {
        let result = ValidationResult {
            concept: "sumo:Game".to_string(),
            status: ValidationStatus::Ok,
            detail: "test".to_string(),
            actual_label: Some("Game".to_string()),
            replacement: None,
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["status"], "ok");

        let result = ValidationResult {
            concept: "sumo:Game".to_string(),
            status: ValidationStatus::LabelMismatch,
            detail: "test".to_string(),
            actual_label: None,
            replacement: None,
        };
        let json = serde_json::to_value(&result).expect("serialize");
        assert_eq!(json["status"], "label_mismatch");
    }
}
