//! Context-sensitive disambiguation over the exact term index.
//!
//! Indexing and disambiguation are separate relations. The index answers
//! "which senses does this surface form denote?" exactly; this module answers
//! "which of those senses fits this context?" without changing the index.
//!
//! The framing is the elementary category of sets and relations: denotation
//! is a span `Term <- Denotation -> Sense`, context compatibility is a span
//! `Sense <- Compatibility -> Context`, and disambiguation is their join
//! through the shared sense. In the vocabulary of Fong & Spivak's
//! *An Invitation to Applied Category Theory* (2019,
//! doi:10.1017/9781108668804; zk-ref-open entity
//! `corpus:zk-ref-open::fine:utf8-6c6f6769632d7265666572656e63652d6d6f64656c732e6d64:51`),
//! the useful structure is composition of relations. The categorical content
//! is deliberately modest: it makes the separation and the join explicit.
//! It does not supply the lexicon, the context cues, or a selection policy;
//! those remain domain knowledge and operator judgment.
//!
//! The selection policy is conservative. A unique positive top score
//! resolves; a tie, no positive score, or no context leaves the candidates
//! ambiguous; no candidates is unresolved. A bare term is never silently
//! assigned a sense merely because the index lists it first.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::derived;
use crate::published::{self, normalize};
use crate::term_resolution::{TermResolution, resolve_term};

/// A curated context cue for one sense of an ambiguous surface term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextualSense {
    pub concept: &'static str,
    pub cues: &'static [&'static str],
}

/// The disambiguation lexicon: surface terms whose senses need context.
///
/// This is deliberately separate from the exact index. Adding a cue here
/// never changes what `resolve_term` returns.
pub const DISAMBIGUATION_LEXICON: &[(&str, &[ContextualSense])] = &[(
    "rust",
    &[
        ContextualSense {
            concept: "rust_programming_language",
            cues: &[
                "programming",
                "programming language",
                "software",
                "compiler",
                "cargo",
                "rustc",
                "rust-lang",
                "systems programming",
            ],
        },
        ContextualSense {
            concept: "sumo:Rust",
            cues: &[
                "iron oxide",
                "corrosion",
                "chemistry",
                "materials",
                "oxidation",
                "rusting",
            ],
        },
    ],
)];

/// One candidate sense with its context score and the reasons that produced it.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct SenseCandidate {
    pub resolution: TermResolution,
    pub score: u32,
    pub reasons: Vec<String>,
}

/// The outcome of disambiguating one surface term in one context.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Disambiguation {
    /// A unique positive top score selected one sense.
    Resolved {
        term: String,
        context: Vec<String>,
        selected: TermResolution,
        candidates: Vec<SenseCandidate>,
    },
    /// Candidates exist, but context did not select exactly one.
    Ambiguous {
        term: String,
        context: Vec<String>,
        candidates: Vec<SenseCandidate>,
    },
    /// No candidate sense exists.
    Unresolved { term: String, context: Vec<String> },
}

fn lexicon_entries(term: &str) -> Vec<&'static ContextualSense> {
    let normalized = normalize(term);
    DISAMBIGUATION_LEXICON
        .iter()
        .filter(|(surface, _)| normalize(surface) == normalized)
        .flat_map(|(_, senses)| senses.iter())
        .collect()
}

fn push_concept(concepts: &mut Vec<String>, concept: &str) {
    if !concepts.iter().any(|existing| existing == concept) {
        concepts.push(concept.to_string());
    }
}

/// Candidate generation: exact senses, lexicon senses, and context-qualified
/// forms. This is the denotation relation; it does not choose a winner.
fn candidate_concepts(term: &str, context: &[String]) -> Vec<String> {
    let mut concepts = Vec::new();

    if let Some(exact) = resolve_term(term) {
        push_concept(&mut concepts, &exact.concept);
        for alternative in &exact.alternatives {
            push_concept(&mut concepts, &alternative.concept);
        }
    }

    for entry in lexicon_entries(term) {
        push_concept(&mut concepts, entry.concept);
    }

    for context_term in context {
        for qualified in [
            format!("{term} {context_term}"),
            format!("{context_term} {term}"),
            format!("{term} ({context_term})"),
        ] {
            if let Some(resolved) = resolve_term(&qualified) {
                push_concept(&mut concepts, &resolved.concept);
                for alternative in &resolved.alternatives {
                    push_concept(&mut concepts, &alternative.concept);
                }
            }
        }
    }

    concepts
}

fn context_concepts(context: &[String]) -> Vec<String> {
    let mut concepts = Vec::new();
    for context_term in context {
        if let Some(resolved) = resolve_term(context_term) {
            push_concept(&mut concepts, &resolved.concept);
            for alternative in &resolved.alternatives {
                push_concept(&mut concepts, &alternative.concept);
            }
        }
    }
    concepts
}

fn metadata_contains(text: Option<&str>, normalized_context: &str) -> bool {
    text.is_some_and(|text| normalize(text).contains(normalized_context))
}

/// Score one candidate against the context. The score is a selection aid,
/// never an index mutation: every reason is surfaced for inspection.
fn score_candidate(term: &str, context: &[String], concept: &str) -> Option<SenseCandidate> {
    let resolution = resolve_term(concept)?;
    let mut score = 0;
    let mut reasons = Vec::new();

    for context_term in context {
        let normalized_context = normalize(context_term);
        if normalized_context.is_empty() {
            continue;
        }
        // Resolve this context term's concepts once per term. The former
        // whole-context set was tested inside this loop, so one matching
        // term awarded the same points for every unrelated term.
        let term_concepts = context_concepts(std::slice::from_ref(context_term));

        for entry in lexicon_entries(term) {
            if entry.concept == concept
                && entry
                    .cues
                    .iter()
                    .any(|cue| normalize(cue) == normalized_context)
            {
                score += 3;
                reasons.push(format!("lexicon cue: {context_term}"));
            }
        }

        for qualified in [
            format!("{term} {context_term}"),
            format!("{context_term} {term}"),
            format!("{term} ({context_term})"),
        ] {
            if resolve_term(&qualified).is_some_and(|resolved| resolved.concept == concept) {
                score += 2;
                reasons.push(format!("qualified form: {qualified}"));
            }
        }

        if term_concepts.iter().any(|candidate| candidate == concept) {
            score += 2;
            reasons.push(format!("context concept: {context_term}"));
        }

        if let Some(published_term) = published::get(concept) {
            if published_term
                .parents
                .iter()
                .any(|parent| term_concepts.iter().any(|candidate| candidate == parent))
            {
                score += 1;
                reasons.push(format!("parent concept: {context_term}"));
            }
        }

        if let Some(derived_concept) = derived::resolve_derived(concept) {
            let constituent_matches = derived_concept.constituents.iter().any(|constituent| {
                resolve_term(constituent).is_some_and(|resolved| {
                    term_concepts
                        .iter()
                        .any(|candidate| candidate == &resolved.concept)
                })
            });
            if constituent_matches {
                score += 1;
                reasons.push(format!("constituent concept: {context_term}"));
            }
        }

        if metadata_contains(resolution.definition.as_deref(), &normalized_context)
            || metadata_contains(resolution.identity.as_deref(), &normalized_context)
        {
            score += 1;
            reasons.push(format!("definition/identity: {context_term}"));
        }

        if normalize(&resolution.namespace) == normalized_context
            || metadata_contains(resolution.source.as_deref(), &normalized_context)
        {
            score += 1;
            reasons.push(format!("namespace/source: {context_term}"));
        }
    }

    Some(SenseCandidate {
        resolution,
        score,
        reasons,
    })
}

/// Disambiguate `term` in `context` without mutating or overriding the exact
/// index. The returned candidates always include their scores and reasons so
/// a caller can inspect why a selection was or was not made.
pub fn disambiguate(term: &str, context: &[&str]) -> Disambiguation {
    let term = term.trim();
    let context: Vec<String> = context
        .iter()
        .map(|context_term| context_term.trim().to_string())
        .filter(|context_term| !context_term.is_empty())
        .collect();

    let concepts = candidate_concepts(term, &context);
    if concepts.is_empty() {
        return Disambiguation::Unresolved {
            term: term.to_string(),
            context,
        };
    }

    let mut candidates: Vec<SenseCandidate> = concepts
        .iter()
        .filter_map(|concept| score_candidate(term, &context, concept))
        .collect();

    candidates.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| left.resolution.concept.cmp(&right.resolution.concept))
    });

    let Some((top_score, top_resolution)) = candidates
        .first()
        .map(|candidate| (candidate.score, candidate.resolution.clone()))
    else {
        return Disambiguation::Unresolved {
            term: term.to_string(),
            context,
        };
    };

    if context.is_empty() {
        return if candidates.len() == 1 {
            Disambiguation::Resolved {
                term: term.to_string(),
                context,
                selected: top_resolution,
                candidates,
            }
        } else {
            Disambiguation::Ambiguous {
                term: term.to_string(),
                context,
                candidates,
            }
        };
    }

    let top_count = candidates
        .iter()
        .filter(|candidate| candidate.score == top_score)
        .count();

    if top_score > 0 && top_count == 1 {
        Disambiguation::Resolved {
            term: term.to_string(),
            context,
            selected: top_resolution,
            candidates,
        }
    } else {
        Disambiguation::Ambiguous {
            term: term.to_string(),
            context,
            candidates,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn selected_concept(result: &Disambiguation) -> Option<&str> {
        match result {
            Disambiguation::Resolved { selected, .. } => Some(selected.concept.as_str()),
            _ => None,
        }
    }

    #[test]
    fn programming_context_selects_rust_language() {
        let result = disambiguate("Rust", &["programming language"]);
        assert_eq!(
            selected_concept(&result),
            Some("rust_programming_language"),
            "{result:?}"
        );
    }

    #[test]
    fn chemistry_context_selects_iron_oxide() {
        let result = disambiguate("Rust", &["iron oxide"]);
        assert_eq!(selected_concept(&result), Some("sumo:Rust"), "{result:?}");
    }

    #[test]
    fn corrosion_context_selects_iron_oxide() {
        let result = disambiguate("Rust", &["corrosion"]);
        assert_eq!(selected_concept(&result), Some("sumo:Rust"), "{result:?}");
    }

    #[test]
    fn bare_rust_is_ambiguous_between_language_and_material() {
        let result = disambiguate("Rust", &[]);
        match result {
            Disambiguation::Ambiguous { candidates, .. } => {
                let concepts: BTreeSet<&str> = candidates
                    .iter()
                    .map(|candidate| candidate.resolution.concept.as_str())
                    .collect();
                assert!(concepts.contains("rust_programming_language"));
                assert!(concepts.contains("sumo:Rust"));
            }
            other => panic!("bare Rust must be ambiguous: {other:?}"),
        }
    }

    #[test]
    fn unknown_term_is_unresolved() {
        assert!(matches!(
            disambiguate("zephyr coefficient", &["programming language"]),
            Disambiguation::Unresolved { .. }
        ));
    }

    #[test]
    fn unrelated_context_terms_add_no_score() {
        let baseline = score_candidate("Rust", &["iron oxide".to_string()], "sumo:Rust");
        let with_noise = score_candidate(
            "Rust",
            &["iron oxide".to_string(), "zzzz-not-a-concept".to_string()],
            "sumo:Rust",
        );
        assert_eq!(
            baseline.as_ref().map(|candidate| candidate.score),
            with_noise.as_ref().map(|candidate| candidate.score),
            "an unrelated context term must not award points: {with_noise:?}"
        );
        assert_eq!(
            baseline.as_ref().map(|candidate| &candidate.reasons),
            with_noise.as_ref().map(|candidate| &candidate.reasons)
        );
    }

    #[test]
    fn unresolved_candidate_is_skipped() {
        assert_eq!(score_candidate("Rust", &[], "zzz:not-published"), None);
    }

    #[test]
    fn exact_index_is_not_mutated_by_disambiguation() {
        let before = resolve_term("Rust");
        let _ = disambiguate("Rust", &["programming language"]);
        let after = resolve_term("Rust");
        assert_eq!(before, after);
        assert_eq!(
            after.as_ref().map(|resolved| resolved.concept.as_str()),
            Some("sumo:Rust")
        );
    }

    #[test]
    fn namespace_context_can_select_a_published_sense() {
        let result = disambiguate("computer language", &["schema.org"]);
        assert_eq!(
            selected_concept(&result),
            Some("schema:ComputerLanguage"),
            "{result:?}"
        );
    }
}
