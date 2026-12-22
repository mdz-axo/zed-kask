//! The full published vocabularies, compiled from the pinned sources in
//! `sources/` by `build.rs` and embedded in the crate.
//!
//! Loaded today: SUMO (every ontology file of the pinned distribution),
//! schema.org (every type, enumeration member and property of the pinned
//! release), and every RDF vocabulary
//! of `published_sources::RDF_VOCABULARIES` — Dublin Core, BIBO, CiTO, PROV,
//! PKO, P-Plan, ML-Schema, SEPIO, GOLEM, CIDOC-CRM, LRMoo, OMC,
//! RDF 1.1, RDF Data Cube, DPV and CSO. Each term carries its published
//! definition and source file, so a resolution always arrives with the
//! ontology's own meaning — never a private gloss.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const INDEX: &str = include_str!(concat!(env!("OUT_DIR"), "/published_index.tsv"));
const LIST_SEP: char = '\u{1f}';

/// One published term: vocabulary and provenance, never axioms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedTerm {
    /// Publishing vocabulary (`SUMO`, `schema.org`).
    pub namespace: &'static str,
    /// Canonical concept id (`sumo:Game`, `schema:Game`).
    pub concept: &'static str,
    /// Local name as published.
    pub name: &'static str,
    /// `class`, `relation`, `instance`, `property`, `enumeration_member`, or `term`.
    pub kind: &'static str,
    /// Published English labels beyond the local name.
    pub labels: Vec<&'static str>,
    /// Direct parents as stated by the source (subclass, instance, subrelation,
    /// subTypeOf, subPropertyOf, enumeration type). Not a transitive closure.
    pub parents: Vec<&'static str>,
    /// Published inverse properties.
    pub inverse_of: Vec<&'static str>,
    /// The source's own definition text; empty when the source publishes none.
    pub definition: &'static str,
    /// Publisher-stated deprecation or supersession; never definition text.
    pub status: &'static str,
    /// Source file and pinned version.
    pub source: &'static str,
}

/// How a term matched a published sense. Recorded on every resolution so the
/// caller can judge match provenance — a concept-ID match is stronger evidence
/// than a label match after normalisation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MatchType {
    /// Input matched the full concept URI (e.g. `sumo:Game`).
    ExactConceptId,
    /// Input matched the local name after `normalize()`.
    ExactName,
    /// Input matched a published label after `normalize()`.
    ExactLabel,
    /// Input matched a derived-concept alias after `normalize()`.
    ExactAlias,
    /// Input matched a local name only after an additional normalisation
    /// strategy (word-order reversal) was applied.
    NormalizedName,
    /// Input matched a published label only after an additional normalisation
    /// strategy was applied.
    NormalizedLabel,
    /// Input matched a derived-concept alias only after an additional
    /// normalisation strategy was applied.
    NormalizedAlias,
    /// No published sense matched; terminated on SUMO's coarse upper fallback.
    UpperFallback,
    /// Not a term match; used for tool-level error outputs.
    NotApplicable,
}

impl MatchType {
    pub fn as_str(&self) -> &'static str {
        match self {
            MatchType::ExactConceptId => "exact_concept_id",
            MatchType::ExactName => "exact_name",
            MatchType::ExactLabel => "exact_label",
            MatchType::ExactAlias => "exact_alias",
            MatchType::NormalizedName => "normalized_name",
            MatchType::NormalizedLabel => "normalized_label",
            MatchType::NormalizedAlias => "normalized_alias",
            MatchType::UpperFallback => "upper_fallback",
            MatchType::NotApplicable => "not_applicable",
        }
    }

    /// Map an exact match type to its normalized-ladder equivalent.
    /// Concept-ID and upper-fallback matches pass through unchanged.
    pub(crate) fn to_normalized(&self) -> MatchType {
        match self {
            MatchType::ExactName => MatchType::NormalizedName,
            MatchType::ExactLabel => MatchType::NormalizedLabel,
            MatchType::ExactAlias => MatchType::NormalizedAlias,
            other => *other,
        }
    }
}

struct Index {
    terms: Vec<PublishedTerm>,
    by_concept: HashMap<&'static str, usize>,
    by_key: HashMap<String, Vec<(usize, MatchType)>>,
}

/// The lookup key shared with the resolver: lowercase Unicode alphanumerics.
pub fn normalize(term: &str) -> String {
    term.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(|character| character.to_lowercase())
        .collect()
}

fn split_list(field: &'static str) -> Vec<&'static str> {
    field
        .split(LIST_SEP)
        .filter(|item| !item.is_empty())
        .collect()
}

fn index() -> &'static Index {
    static INDEX_CELL: OnceLock<Index> = OnceLock::new();
    INDEX_CELL.get_or_init(|| {
        let mut terms = Vec::new();
        for line in INDEX.lines() {
            let fields: Vec<&'static str> = line.split('\t').collect();
            // build.rs writes exactly ten fields per line; a malformed line
            // is a build bug, and skipping it would silently drop a term.
            let [
                namespace,
                concept,
                name,
                kind,
                labels,
                parents,
                inverse,
                definition,
                status,
                source,
            ] = fields.as_slice()
            else {
                panic!(
                    "published index line has {} fields, expected 10: {line}",
                    fields.len()
                );
            };
            terms.push(PublishedTerm {
                namespace,
                concept,
                name,
                kind,
                labels: split_list(labels),
                parents: split_list(parents),
                inverse_of: split_list(inverse),
                definition,
                status,
                source,
            });
        }
        let mut by_concept = HashMap::with_capacity(terms.len());
        let mut by_key: HashMap<String, Vec<(usize, MatchType)>> = HashMap::new();
        for (position, term) in terms.iter().enumerate() {
            by_concept.insert(term.concept, position);
            // Name takes precedence over labels when they normalize to the
            // same key — dedup keeps the first (name) occurrence.
            let mut keys: Vec<(String, MatchType)> =
                vec![(normalize(term.name), MatchType::ExactName)];
            keys.extend(
                term.labels
                    .iter()
                    .map(|label| (normalize(label), MatchType::ExactLabel)),
            );
            let mut seen_keys = HashSet::new();
            for (key, match_type) in keys.into_iter().filter(|(key, _)| !key.is_empty()) {
                if seen_keys.insert(key.clone()) {
                    by_key.entry(key).or_default().push((position, match_type));
                }
            }
        }
        Index {
            terms,
            by_concept,
            by_key,
        }
    })
}

/// Every published term, in source order.
pub fn terms() -> &'static [PublishedTerm] {
    &index().terms
}

/// The published term with this exact concept id.
pub fn get(concept: &str) -> Option<&'static PublishedTerm> {
    let index = index();
    index
        .by_concept
        .get(concept)
        .map(|&position| &index.terms[position])
}

/// Whether a concept id is published in a loaded vocabulary.
pub fn contains(concept: &str) -> bool {
    get(concept).is_some()
}

/// Every published sense of a term in `namespace`, paired with how each
/// matched. An exact concept id, or a local name / published label equal under
/// [`normalize`]. Exact matching only — a false specific anchor is worse than
/// none.
pub fn lookup_with_match_type(
    namespace: &str,
    term: &str,
) -> Vec<(&'static PublishedTerm, MatchType)> {
    let index = index();
    if let Some(found) = get(term.trim()).filter(|found| found.namespace == namespace) {
        return vec![(found, MatchType::ExactConceptId)];
    }
    index
        .by_key
        .get(&normalize(term))
        .into_iter()
        .flatten()
        .map(|&(position, match_type)| (&index.terms[position], match_type))
        .filter(|(found, _)| found.namespace == namespace)
        .collect()
}

/// Every published sense of a term in `namespace`: an exact concept id, or a
/// local name / published label equal under [`normalize`]. Exact matching
/// only — a false specific anchor is worse than none.
///
/// Backward-compatible wrapper over [`lookup_with_match_type`] that discards
/// match provenance.
pub fn lookup(namespace: &str, term: &str) -> Vec<&'static PublishedTerm> {
    lookup_with_match_type(namespace, term)
        .into_iter()
        .map(|(term, _)| term)
        .collect()
}

/// Reverse an inverted phrase: "margin, net" → "net margin".
/// Returns `None` when the input has no comma (nothing to reverse) or more
/// than one comma (ambiguous). Only reorders existing words — never strips
/// characters, folds case, or modifies word-internal structure.
pub(crate) fn reverse_word_order(term: &str) -> Option<String> {
    let parts: Vec<&str> = term.split(',').map(str::trim).collect();
    if parts.len() != 2 || parts.iter().any(|p| p.is_empty()) {
        return None;
    }
    Some(format!("{} {}", parts[1], parts[0]))
}

/// Look up a term trying normalisation strategies in order when the baseline
/// `normalize()` match fails. The ladder is bounded and deterministic:
///
/// 1. Baseline `normalize()` (via [`lookup_with_match_type`])
/// 2. Word-order reversal: "margin, net" → "net margin"
///
/// When the reversal strategy fires, match types are remapped to their
/// `Normalized*` variants so the caller can see the match required
/// transformation. Concept-ID inputs (containing a colon) skip the ladder —
/// transforming a URI would be meaningless.
///
/// Singularisation was considered and rejected: stripping trailing "s" from
/// words like "consequences" or "rules" overrides deliberate curation
/// decisions that keep those terms coarse (observed 2026-12-20: both resolved
/// above the upper fallback via singularisation, breaking the constituent
/// triage contract). A false specific anchor is worse than the real but coarse
/// SUMO upper fallback.
///
/// The ladder never applies fuzzy or statistical matching.
pub fn lookup_with_ladder(namespace: &str, term: &str) -> Vec<(&'static PublishedTerm, MatchType)> {
    // Baseline: exact concept ID or normalized key match.
    let baseline = lookup_with_match_type(namespace, term);
    if !baseline.is_empty() {
        return baseline;
    }

    // Concept-ID inputs skip the ladder — transforming a URI is meaningless.
    if term.contains(':') {
        return baseline;
    }

    // Strategy 2: word-order reversal.
    if let Some(reversed) = reverse_word_order(term) {
        let reversed_results = lookup_with_match_type(namespace, &reversed);
        if !reversed_results.is_empty() {
            return reversed_results
                .into_iter()
                .map(|(t, mt)| (t, mt.to_normalized()))
                .collect();
        }
    }

    baseline
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: [P8.3] The full SUMO distribution is loaded — terms far beyond
    /// the former 13-term seed list resolve with their Merge.kif definitions.
    #[test]
    fn full_sumo_is_loaded_with_published_definitions() {
        for (name, parent) in [
            ("Game", "sumo:Contest"),
            ("DeductiveArgument", "sumo:Argument"),
            ("ComputerProgram", "sumo:Procedure"),
            ("RegulatoryProcess", "sumo:Guiding"),
        ] {
            let found = lookup("SUMO", name);
            let term = found.first().unwrap_or_else(|| panic!("{name} missing"));
            assert_eq!(term.concept, format!("sumo:{name}"));
            assert!(term.parents.contains(&parent), "{name}: {:?}", term.parents);
            assert!(!term.definition.is_empty(), "{name} has a definition");
            assert!(
                term.source.starts_with("Merge.kif"),
                "{name}: {}",
                term.source
            );
        }
        let probability = get("sumo:ProbabilityFn").expect("ProbabilityFn");
        assert_eq!(probability.kind, "relation");
        let game = get("sumo:Game").expect("Game");
        assert!(game.definition.contains("Contest"), "{}", game.definition);
        assert!(!game.definition.contains("&%"), "markup stripped");
        // Domain files are loaded too, not only Merge.kif.
        assert!(terms().iter().any(|term| term.namespace == "SUMO"
            && !term.source.starts_with("Merge.kif")
            && !term.source.starts_with("Mid-level-ontology.kif")));
        assert!(
            terms()
                .iter()
                .filter(|term| term.namespace == "SUMO")
                .count()
                > 10_000,
            "the full distribution, not a seed list"
        );
    }

    /// expect: The full schema.org release is loaded: types, enumeration
    /// members and properties, each with its published comment.
    #[test]
    fn full_schema_org_is_loaded_with_published_comments() {
        let game = get("schema:Game").expect("schema:Game");
        assert_eq!(game.kind, "class");
        assert!(game.parents.contains(&"schema:CreativeWork"));
        assert!(!game.definition.is_empty());
        assert!(
            !game.definition.contains('<'),
            "HTML stripped: {}",
            game.definition
        );
        assert_eq!(
            get("schema:Monday").map(|term| term.kind),
            Some("enumeration_member")
        );
        let has_part = get("schema:hasPart").expect("hasPart");
        assert_eq!(has_part.kind, "property");
        assert_eq!(has_part.inverse_of, ["schema:isPartOf"]);
        let count = terms()
            .iter()
            .filter(|term| term.namespace == "schema.org")
            .count();
        assert!(count > 2_000, "the full release, not a seed list: {count}");
    }

    /// expect: Case and separator variants are one lookup key, and a key that
    /// names several published terms returns every one of them.
    #[test]
    fn lookup_returns_every_sense_for_a_key() {
        assert_eq!(
            lookup("SUMO", "deductive argument")[0].concept,
            "sumo:DeductiveArgument"
        );
        assert_eq!(
            lookup("schema.org", "schema:Game")[0].concept,
            "schema:Game"
        );
        assert!(lookup("SUMO", "zephyr coefficient").is_empty());
        let senses = lookup("schema.org", "haspart");
        assert!(senses.iter().any(|term| term.concept == "schema:hasPart"));
    }

    /// expect: Unicode labels are lookup keys too. The former ASCII-only
    /// normalizer dropped every non-ASCII character, so these published
    /// labels were present in the index but unreachable by their own text.
    #[test]
    fn unicode_labels_are_lookup_keys() {
        for (label, concept) in [
            ("互相", "sumo:ReciprocalFn"),
            ("カレンダー", "sumo:CalendaringProgram"),
            ("公", "sumo:MaleConnector"),
        ] {
            let senses = lookup("SUMO", label);
            assert!(
                senses.iter().any(|term| term.concept == concept),
                "{label} must resolve to {concept}: {senses:?}"
            );
        }
        assert_eq!(normalize("互相"), "互相");
        assert_eq!(normalize("カレンダー"), "カレンダー");
        assert_eq!(normalize("公"), "公");
    }

    /// expect: lookup_with_match_type distinguishes concept-ID, name, and
    /// label matches, and the backward-compatible lookup wrapper returns
    /// the same terms.
    #[test]
    fn lookup_with_match_type_distinguishes_match_sources() {
        // Exact concept ID
        let results = lookup_with_match_type("SUMO", "sumo:Game");
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].0.concept, "sumo:Game");
        assert_eq!(results[0].1, MatchType::ExactConceptId);

        // Exact name (normalized)
        let results = lookup_with_match_type("SUMO", "Game");
        assert!(!results.is_empty());
        assert!(
            results
                .iter()
                .any(|(t, mt)| t.concept == "sumo:Game" && *mt == MatchType::ExactName),
            "Game should match sumo:Game as ExactName: {results:?}"
        );

        // Backward-compatible wrapper returns the same terms
        let with_mt: Vec<_> = lookup_with_match_type("SUMO", "Game")
            .into_iter()
            .map(|(t, _)| t.concept)
            .collect();
        let without_mt: Vec<_> = lookup("SUMO", "Game")
            .into_iter()
            .map(|t| t.concept)
            .collect();
        assert_eq!(with_mt, without_mt);
    }

    /// expect: When a term's name and label normalize to the same key, the
    /// name match takes precedence (ExactName over ExactLabel).
    #[test]
    fn name_takes_precedence_over_label_for_same_key() {
        // sumo:Game has name "Game" — looking up "game" should match as
        // ExactName, not ExactLabel, even if "game" also appears as a label.
        let results = lookup_with_match_type("SUMO", "game");
        let game_match = results.iter().find(|(t, _)| t.concept == "sumo:Game");
        if let Some((_, mt)) = game_match {
            assert_eq!(
                *mt,
                MatchType::ExactName,
                "name should take precedence over label for the same normalized key"
            );
        }
    }

    /// expect: The word-order reversal strategy transforms "X, Y" into
    /// "Y X" and returns None for inputs without exactly one comma.
    #[test]
    fn reverse_word_order_transforms_inverted_phrases() {
        assert_eq!(
            reverse_word_order("margin, net"),
            Some("net margin".to_string())
        );
        assert_eq!(
            reverse_word_order("ventricle, left"),
            Some("left ventricle".to_string())
        );
        // No comma → None
        assert_eq!(reverse_word_order("net margin"), None);
        // Multiple commas → None (ambiguous)
        assert_eq!(reverse_word_order("a, b, c"), None);
        // Empty part → None
        assert_eq!(reverse_word_order("margin,"), None);
        assert_eq!(reverse_word_order(", net"), None);
    }

    /// expect: lookup_with_ladder tries baseline first, then word-order
    /// reversal. When reversal fires, match types are remapped to Normalized*.
    #[test]
    fn lookup_with_ladder_tries_reversal_after_baseline_fails() {
        // Baseline match: no ladder needed
        let results = lookup_with_ladder("SUMO", "Game");
        assert!(!results.is_empty());
        assert!(
            results.iter().any(|(_, mt)| *mt == MatchType::ExactName),
            "baseline should match without ladder: {results:?}"
        );

        // Concept-ID input skips the ladder
        let results = lookup_with_ladder("SUMO", "sumo:Nonexistent");
        assert!(results.is_empty());

        // An inverted phrase that would match after reversal.
        // "argument, deductive" → "deductive argument" → sumo:DeductiveArgument
        let results = lookup_with_ladder("SUMO", "argument, deductive");
        assert!(
            results
                .iter()
                .any(|(t, mt)| t.concept == "sumo:DeductiveArgument"
                    && *mt == MatchType::NormalizedName),
            "reversal should match with NormalizedName: {results:?}"
        );
    }

    /// expect: The ladder does not apply singularisation — terms like
    /// "consequences" and "rules" that are deliberately coarse must not
    /// resolve above core via trailing-s stripping.
    #[test]
    fn ladder_does_not_singularise() {
        // These terms are deliberately coarse (constituent triage). If
        // singularisation were active, "consequences" → "consequence" and
        // "rules" → "rule" would match published terms and resolve above core.
        // The ladder must NOT do this.
        let results = lookup_with_ladder("SUMO", "consequences");
        // Either no match, or if there is a match it must be an exact match
        // (not a normalized one from singularisation).
        for (_, mt) in &results {
            assert!(
                !matches!(mt, MatchType::NormalizedName | MatchType::NormalizedLabel),
                "consequences should not match via singularisation: {results:?}"
            );
        }
    }
}
