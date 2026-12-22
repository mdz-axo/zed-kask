//! Exact term resolution over the published ontology registries.
//!
//! Models may propose descriptive candidate terms, but they never choose an
//! ontology namespace or canonical URI. This module is the single authority
//! that resolves those terms and derives the grouped annotation fields used by
//! corpus chunks and h_mems.

use std::collections::{HashMap, HashSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::published::MatchType;
#[cfg(test)]
use crate::sepio;
use crate::{derived, published, sumo};

/// Protocol stamped on records classified through the published term resolver.
/// v3 (2026-12-21): unmatched terms use SUMO's published upper fallback, so v2
/// records no longer reconcile and are re-tagged.
pub const TERM_RESOLUTION_PROTOCOL: &str = "published-term-resolution-v3";

/// One published or recorded sense of a term.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct TermSense {
    /// Ladder rung of this sense.
    pub tier: String,
    /// Vocabulary that publishes the concept.
    pub namespace: String,
    /// Published concept URI or derived term.
    pub concept: String,
    /// How this sense matched the input term.
    pub match_type: MatchType,
    /// The vocabulary's own definition, when it publishes one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
    /// Publisher-stated lifecycle status, separate from definition text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Source file and pinned version of a published sense.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// The result of walking the published-ontology fallback ladder for one term.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct TermResolution {
    /// Ladder rung: domain_supplement, derived, upper, general_vocabulary,
    /// or state_axis. Tool-level failures use `error`.
    pub tier: String,
    /// Candidate term supplied by the caller, trimmed but otherwise preserved.
    pub term: String,
    /// Vocabulary that publishes the canonical concept.
    pub namespace: String,
    /// Published concept URI or derived term.
    pub concept: String,
    /// How the primary sense matched the input term.
    pub match_type: MatchType,
    /// Recorded identity for a derived concept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// Recorded authority for a derived concept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authority: Option<String>,
    /// Constituents of the resolved derived concept, exactly as recorded in the
    /// pinned registry (`hkask-bridge-ontology/src/derived.rs`). Present only
    /// for derived rung resolutions; published senses leave this absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constituents: Option<Vec<String>>,
    /// Ruling path when resolution reaches the coarse upper fallback.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The chosen vocabulary's own definition of the concept (for a derived
    /// concept, the recorded ruling's definition).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
    /// Publisher-stated lifecycle status, separate from definition text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Source file and pinned version of a published concept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Every other sense the ladder found, in ladder order. The same word
    /// often names different concepts in different vocabularies (schema.org's
    /// `Game` is a creative work; SUMO's is a contest); all are shown so the
    /// choice stays visible.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<TermSense>,
}

impl TermResolution {
    /// The coarse published upper fallback, with the ruling path.
    pub fn upper_fallback(term: &str, note: String) -> Self {
        Self {
            tier: "upper".to_string(),
            term: term.to_string(),
            namespace: "SUMO".to_string(),
            concept: sumo::ENTITY.to_string(),
            match_type: MatchType::UpperFallback,
            identity: None,
            authority: None,
            constituents: None,
            note: Some(note),
            definition: None,
            status: None,
            source: None,
            alternatives: Vec::new(),
        }
    }

    /// A tool-level failure, explicitly outside term resolution.
    pub fn error(note: String) -> Self {
        Self {
            tier: "error".to_string(),
            term: String::new(),
            namespace: "error".to_string(),
            concept: "error".to_string(),
            match_type: MatchType::NotApplicable,
            identity: None,
            authority: None,
            constituents: None,
            note: Some(note),
            definition: None,
            status: None,
            source: None,
            alternatives: Vec::new(),
        }
    }
}

/// Canonical annotation derived from raw candidate terms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CanonicalTerms {
    /// Trimmed, deduplicated descriptive terms. Coarse resolution never erases them.
    pub candidate_terms: Vec<String>,
    /// Canonical concepts grouped only under resolver-selected namespaces.
    pub ontology_tags: HashMap<String, Vec<String>>,
    /// First-seen union of canonical concepts for salience and retrieval.
    pub concepts: Vec<String>,
}

/// Core formal domain vocabularies in stable resolution order. RDF Data Cube
/// precedes OMC; OMC precedes PKO for media terms. These curated formal
/// domain ontologies run ahead of `derived`.
const PUBLISHED_DOMAIN: &[&str] = &[
    "RDF Data Cube",
    "OMC",
    "PKO",
    "P-Plan",
    "PROV",
    "SEPIO",
    "GOLEM",
    "CIDOC-CRM",
    "LRMoo",
    "ML-Schema",
    "RDF",
    "RDFS",
];

/// Broad domain supplements consulted immediately after `derived` on
/// `tier = "domain_supplement"`: explicit `dpv:*` / `cso:*` URIs and unruled
/// domain terms resolve here ahead of SUMO / schema.org / state-axis rungs,
/// while homonymous labels never shadow an operator-ruled `DERIVED_CONCEPTS`
/// entry (staying visible in `alternatives`).
const PUBLISHED_DOMAIN_SUPPLEMENTS: &[&str] = &["DPV", "CSO"];

/// Full published vocabularies consulted after the domain and derived rungs,
/// in ladder order: SUMO (formal upper ontology) first, then schema.org (a
/// general web vocabulary), then the state axis (Dublin Core, BIBO, CiTO) —
/// artifact-typing vocabularies whose senses stay visible as alternatives but
/// never outrank a formal category (operator rulings 2026-09-10, 2026-09-27).
const PUBLISHED_RUNGS: &[(&str, &str)] = &[
    ("SUMO", "upper"),
    ("schema.org", "general_vocabulary"),
    ("Dublin Core", "state_axis"),
    ("BIBO", "state_axis"),
    ("CiTO", "state_axis"),
];

struct Sense {
    sense: TermSense,
    identity: Option<String>,
    authority: Option<String>,
    constituents: Option<Vec<String>>,
}

fn sense(tier: &str, namespace: &str, concept: &str, match_type: MatchType) -> Sense {
    Sense {
        sense: TermSense {
            tier: tier.to_string(),
            namespace: namespace.to_string(),
            concept: concept.to_string(),
            match_type,
            definition: None,
            status: None,
            source: None,
        },
        identity: None,
        authority: None,
        constituents: None,
    }
}

use published::normalize;

fn published_senses(tier: &str, namespace: &str, term: &str) -> Vec<Sense> {
    published::lookup_with_ladder(namespace, term)
        .into_iter()
        .map(|(published_term, match_type)| {
            let mut found = sense(tier, namespace, published_term.concept, match_type);
            found.sense.definition = Some(published_term.definition)
                .filter(|text| !text.is_empty())
                .map(str::to_string);
            found.sense.status = Some(published_term.status)
                .filter(|status| !status.is_empty())
                .map(str::to_string);
            found.sense.source = Some(published_term.source.to_string());
            found
        })
        .collect()
}

/// Walk the fallback ladder. A false specific anchor is worse than the
/// real but coarse SUMO upper fallback, so matching is exact plus one bounded
/// deterministic normalisation (word-order reversal) — never fuzzy or
/// statistical. The first sense in ladder order is the resolution; every
/// other sense found is listed in `alternatives`.
pub fn resolve_term(term: &str) -> TermResolution {
    let trimmed = term.trim();
    let mut senses: Vec<Sense> = Vec::new();

    for namespace in PUBLISHED_DOMAIN {
        senses.extend(published_senses("domain_supplement", namespace, trimmed));
    }

    if let Some((concept, match_type)) = derived::resolve_derived_with_ladder(trimmed) {
        let mut found = sense("derived", "derived", concept.term, match_type);
        found.sense.definition = Some(concept.definition.to_string());
        found.identity = Some(concept.identity.to_string());
        found.authority = Some(concept.authority.to_string());
        found.constituents = Some(concept.constituents.iter().map(|c| c.to_string()).collect());
        senses.push(found);
    }

    for namespace in PUBLISHED_DOMAIN_SUPPLEMENTS {
        senses.extend(published_senses("domain_supplement", namespace, trimmed));
    }

    for (namespace, tier) in PUBLISHED_RUNGS {
        senses.extend(published_senses(tier, namespace, trimmed));
    }

    let mut seen = HashSet::new();
    senses.retain(|found| seen.insert(found.sense.concept.clone()));
    let mut senses = senses.into_iter();
    let Some(primary) = senses.next() else {
        return TermResolution::upper_fallback(
            trimmed,
            "No published or derived concept matched. Anchored on SUMO Entity as a \
             coarse upper-ontology fallback. Request a ruling from the operator to \
             improve it: the ruling is recorded in the derived registry \
             (hkask-bridge-ontology/src/derived.rs) with its identity and authority, \
             and the term resolves there ever after. Never assign the term a private \
             definition in the meantime."
                .to_string(),
        );
    };
    TermResolution {
        tier: primary.sense.tier,
        term: trimmed.to_string(),
        namespace: primary.sense.namespace,
        concept: primary.sense.concept,
        match_type: primary.sense.match_type,
        identity: primary.identity,
        authority: primary.authority,
        constituents: primary.constituents,
        note: None,
        definition: primary.sense.definition,
        status: primary.sense.status,
        source: primary.sense.source,
        alternatives: senses.map(|found| found.sense).collect(),
    }
}

/// Preserve raw terms and derive every canonical annotation through the same
/// resolver. Namespace keys are normalized only after the resolver chooses them.
pub fn canonicalize_terms<I, S>(terms: I) -> CanonicalTerms
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut canonical = CanonicalTerms::default();
    let mut seen_terms = HashSet::new();
    let mut seen_concepts = HashSet::new();

    for term in terms {
        let trimmed = term.as_ref().trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = normalize(trimmed);
        let dedup_key = if normalized.is_empty() {
            trimmed.to_lowercase()
        } else {
            normalized
        };
        if !seen_terms.insert(dedup_key) {
            continue;
        }

        canonical.candidate_terms.push(trimmed.to_string());
        let resolved = resolve_term(trimmed);
        let namespace = resolved.namespace.to_ascii_lowercase();
        let concepts = canonical.ontology_tags.entry(namespace).or_default();
        if !concepts.contains(&resolved.concept) {
            concepts.push(resolved.concept.clone());
        }
        if seen_concepts.insert(resolved.concept.clone()) {
            canonical.concepts.push(resolved.concept);
        }
    }

    canonical
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_each_ladder_rung_and_uses_the_upper_fallback() {
        for (term, tier, namespace, concept) in [
            ("corporation", "upper", "SUMO", sumo::CORPORATION),
            ("assertion", "domain_supplement", "SEPIO", sepio::ASSERTION),
            ("Provenance", "domain_supplement", "OMC", "omc:Provenance"),
            ("State", "domain_supplement", "OMC", "omc:State"),
            ("net margin", "derived", "derived", "net_margin"),
            // The derived rung accepts its own namespace-qualified form;
            // the prefix must not fall through to the coarse upper fallback.
            ("derived:net_margin", "derived", "derived", "net_margin"),
            (
                "derived:cybernetic_feedback_loop",
                "derived",
                "derived",
                "cybernetic_feedback_loop",
            ),
            (
                "security vulnerability",
                "derived",
                "derived",
                "security_vulnerability",
            ),
            (
                "software modularity",
                "derived",
                "derived",
                "software_modularity",
            ),
            ("quantity", "upper", "SUMO", "sumo:Quantity"),
            ("zephyr coefficient", "upper", "SUMO", sumo::ENTITY),
            (
                "instruction-tuned embedding",
                "derived",
                "derived",
                "instruction_tuned_embedding",
            ),
            // Accepted alias loss (stopgap retired 2026-09-20): the derived
            // aliases died with the entry; upper fallback, never a false pin.
            ("cmp term structure", "upper", "SUMO", sumo::ENTITY),
        ] {
            let resolved = resolve_term(term);
            assert_eq!(resolved.tier, tier, "{term}: {resolved:?}");
            assert_eq!(resolved.namespace, namespace, "{term}: {resolved:?}");
            assert_eq!(resolved.concept, concept, "{term}: {resolved:?}");
        }
    }

    /// expect: a term outside the named constants resolves through the
    /// published ladder with the source's definition and its real, pinned
    /// source identity — here SUMO's FinancialOntology extension.
    #[test]
    fn published_upper_resolves_beyond_named_constants() {
        let result = resolve_term("sumo:ConsumerPriceIndex");
        assert_eq!(result.tier, "upper");
        assert_eq!(result.namespace, "SUMO");
        assert_eq!(result.concept, "sumo:ConsumerPriceIndex");
        assert!(
            result
                .definition
                .as_deref()
                .is_some_and(|text| text.contains("inflationary indicator"))
        );
        assert!(
            result
                .source
                .as_deref()
                .is_some_and(|source| source.contains("FinancialOntology.kif"))
        );
    }

    /// expect: publisher lifecycle metadata remains distinct from the
    /// definition, even when the publisher supplies no definition text.
    #[test]
    fn publisher_status_does_not_masquerade_as_definition() {
        let superseded = resolve_term("schema:Code");
        assert_eq!(
            superseded.status.as_deref(),
            Some("superseded_by:schema:SoftwareSourceCode")
        );
        assert_eq!(
            superseded.definition.as_deref(),
            Some(
                "Computer programming source code. Example: Full (compile ready) solutions, code snippet samples, scripts, templates."
            )
        );
    }

    /// expect: non-ASCII published labels resolve on their rungs. The
    /// former ASCII-only normalizer made these labels unreachable.
    #[test]
    fn unicode_labels_resolve_on_their_rungs() {
        for (label, concept) in [
            ("互相", "sumo:ReciprocalFn"),
            ("カレンダー", "sumo:CalendaringProgram"),
            ("公", "sumo:MaleConnector"),
        ] {
            let resolved = resolve_term(label);
            assert_eq!(resolved.tier, "upper", "{label}: {resolved:?}");
            assert_eq!(resolved.concept, concept, "{label}: {resolved:?}");
        }
    }

    /// expect: terms the fragment lists missed now resolve on the full
    /// published vocabularies, carrying the source's own definition.
    #[test]
    fn full_vocabularies_resolve_with_published_definitions() {
        for (term, tier, concept) in [
            ("deductive argument", "upper", "sumo:DeductiveArgument"),
            ("ProbabilityFn", "upper", "sumo:ProbabilityFn"),
            ("regulatory process", "upper", "sumo:RegulatoryProcess"),
            ("Recipe", "general_vocabulary", "schema:Recipe"),
        ] {
            let resolved = resolve_term(term);
            assert_eq!(
                (resolved.tier.as_str(), resolved.concept.as_str()),
                (tier, concept),
                "{resolved:?}"
            );
            assert!(
                resolved
                    .definition
                    .as_deref()
                    .is_some_and(|text| !text.is_empty()),
                "{resolved:?}"
            );
            assert!(resolved.source.is_some(), "{resolved:?}");
        }
    }

    /// expect: the rung-1 pins resolve their rulings — DPV publishes the
    /// data-retention anchor (StorageDuration, DPV 2.0 §17.1.666 lineage)
    /// and CSO publishes the inference research topic — while the distinct
    /// finance sense of "retention" keeps its derived primary (no
    /// collision). The rung-2 CSO 3.5 pin publishes the fine-tuning
    /// learning topic and the derived ruling resolves the bare term.
    #[test]
    fn rung1_pins_resolve_dpv_and_cso_rulings() {
        let duration = resolve_term("dpv:StorageDuration");
        assert_eq!(
            (
                duration.tier.as_str(),
                duration.namespace.as_str(),
                duration.concept.as_str()
            ),
            ("domain_supplement", "DPV", "dpv:StorageDuration"),
            "{duration:?}"
        );
        assert!(
            duration
                .definition
                .as_deref()
                .is_some_and(|text| text.contains("storage")),
            "{duration:?}"
        );
        let by_label = resolve_term("storage duration");
        assert_eq!(by_label.concept, "dpv:StorageDuration", "{by_label:?}");

        let inference = resolve_term("inference");
        assert_eq!(
            (
                inference.tier.as_str(),
                inference.namespace.as_str(),
                inference.concept.as_str()
            ),
            ("domain_supplement", "CSO", "cso:inference"),
            "{inference:?}"
        );

        let retention = resolve_term("retention");
        assert_eq!(
            (retention.tier.as_str(), retention.concept.as_str()),
            ("derived", "retention"),
            "{retention:?}"
        );

        let fine_tuning = resolve_term("fine-tuning");
        assert_eq!(
            (fine_tuning.tier.as_str(), fine_tuning.concept.as_str()),
            ("derived", "fine_tuning"),
            "{fine_tuning:?}"
        );

        let topic = resolve_term("fine-tuning learning");
        assert_eq!(
            (
                topic.tier.as_str(),
                topic.namespace.as_str(),
                topic.concept.as_str()
            ),
            ("domain_supplement", "CSO", "cso:fine-tuning_learning"),
            "{topic:?}"
        );
        assert!(
            topic
                .source
                .as_deref()
                .is_some_and(|source| source.contains("CSO.3.5.owl")),
            "{topic:?}"
        );
    }

    /// expect: the rung-2 audit and service-level-agreement rulings resolve
    /// published through DPV — dpv:Audit, dpv:ServiceLevelAgreement — with
    /// the CSO service-level-agreement research topic listed as an
    /// alternative. The ISO definitions (ISO 19011:2018 §3.1; ISO/IEC
    /// 20000-10:2018 §3.2.20) are verified supporting authority, cite-only:
    /// ISO bytes are copyrighted and never vendored.
    #[test]
    fn rung2_audit_and_sla_rulings_resolve_published() {
        let audit = resolve_term("audit");
        assert_eq!(
            (audit.tier.as_str(), audit.concept.as_str()),
            ("domain_supplement", "dpv:Audit"),
            "{audit:?}"
        );
        assert!(
            audit
                .definition
                .as_deref()
                .is_some_and(|text| text.contains("systematic")),
            "{audit:?}"
        );

        let sla = resolve_term("service level agreement");
        assert_eq!(
            (
                sla.tier.as_str(),
                sla.namespace.as_str(),
                sla.concept.as_str()
            ),
            ("domain_supplement", "DPV", "dpv:ServiceLevelAgreement"),
            "{sla:?}"
        );
        assert!(
            sla.alternatives
                .iter()
                .any(|sense| sense.concept == "cso:service_level_agreement"),
            "{sla:?}"
        );
    }

    /// expect: the 2026-10-13 open-loops rulings resolve derived — skill
    /// (the vendored Skillware paper), training (ISO/IEC 22989:2022 3.3.15,
    /// cite-only), narrative (the vendored GOLEM v1.1) — each citing its
    /// authority, with every constituent resolving above the coarse core
    /// (a derived entry never fabricates a constituent anchor).
    #[test]
    fn open_loop_rulings_resolve_derived_with_resolved_constituents() {
        for (term, marker) in [
            ("skill", "arXiv:2607.18970v3"),
            ("training", "ISO/IEC 22989:2022"),
            ("narrative", "GOLEM"),
        ] {
            let resolved = resolve_term(term);
            assert_eq!(
                (resolved.tier.as_str(), resolved.namespace.as_str()),
                ("derived", "derived"),
                "{resolved:?}"
            );
            assert!(
                resolved
                    .authority
                    .as_deref()
                    .is_some_and(|authority| authority.contains(marker)),
                "{resolved:?}"
            );
        }
        for constituent in [
            "task",
            "agent",
            "machine learning",
            "model",
            "character",
            "work",
        ] {
            let resolved = resolve_term(constituent);
            assert_ne!(
                resolved.match_type,
                MatchType::UpperFallback,
                "{constituent} (constituent of a 2026-10-13 ruling): {resolved:?}"
            );
        }
    }

    /// The 2026-12-09 feedback/closure consolidation rulings resolve derived:
    /// the forgetting curve's published decay model and the local
    /// confidence-floor maintenance operation.
    #[test]
    fn memory_consolidation_rulings_resolve_derived() {
        for term in ["forgetting curve", "memory consolidation"] {
            let resolved = resolve_term(term);
            assert_eq!(
                (resolved.tier.as_str(), resolved.namespace.as_str()),
                ("derived", "derived"),
                "{resolved:?}"
            );
        }
    }

    /// expect: one word, several published senses — the formal upper sense
    /// is chosen and the web-vocabulary sense is listed, never dropped.
    #[test]
    fn every_sense_of_an_ambiguous_word_is_listed() {
        let game = resolve_term("Game");
        assert_eq!(game.concept, "sumo:Game", "{game:?}");
        assert!(
            game.definition
                .as_deref()
                .is_some_and(|text| text.contains("Contest"))
        );
        let web = game
            .alternatives
            .iter()
            .find(|sense| sense.concept == "schema:Game")
            .expect("schema.org sense listed");
        assert_eq!(web.tier, "general_vocabulary");
        assert!(web.definition.is_some() && web.source.is_some());
        let concepts: Vec<_> = std::iter::once(&game.concept)
            .chain(game.alternatives.iter().map(|sense| &sense.concept))
            .collect();
        let unique: HashSet<_> = concepts.iter().collect();
        assert_eq!(unique.len(), concepts.len(), "senses are deduplicated");
    }

    /// expect: the process-axis family (PKO, P-Plan, PROV-O) resolves on the
    /// domain rung from full sources; state-axis vocabularies resolve only
    /// where nothing formal publishes the word, and otherwise stay visible
    /// as alternatives.
    #[test]
    fn full_axis_vocabularies_resolve_on_their_rungs() {
        // The PROV source publishes no definition text for wasGeneratedBy
        // (its meaning is in the PROV-DM prose): none is invented.
        let generated = resolve_term("wasGeneratedBy");
        assert_eq!(
            (generated.tier.as_str(), generated.concept.as_str()),
            ("domain_supplement", "prov:wasGeneratedBy")
        );
        assert_eq!(generated.definition, None);
        for (term, tier, concept) in [
            ("Delegation", "domain_supplement", "prov:Delegation"),
            ("MultiStep", "domain_supplement", "pplan:MultiStep"),
            (
                "procedure execution",
                "domain_supplement",
                "pko:ProcedureExecution",
            ),
            ("academic article", "state_axis", "bibo:AcademicArticle"),
            ("cites as evidence", "state_axis", "cito:citesAsEvidence"),
        ] {
            let resolved = resolve_term(term);
            assert_eq!(
                (resolved.tier.as_str(), resolved.concept.as_str()),
                (tier, concept),
                "{resolved:?}"
            );
            assert!(resolved.definition.is_some(), "{resolved:?}");
        }
        let title = resolve_term("title");
        assert_ne!(
            title.tier, "state_axis",
            "a formal sense outranks DC: {title:?}"
        );
        assert!(
            title
                .alternatives
                .iter()
                .any(|sense| sense.concept == "dcterms:title" && sense.tier == "state_axis"),
            "{title:?}"
        );
    }

    /// expect: a derived concept carries its recorded definition alongside
    /// its identity and authority.
    #[test]
    fn derived_resolution_carries_its_recorded_definition() {
        let resolved = resolve_term("net margin");
        assert_eq!(resolved.tier, "derived");
        assert!(
            resolved
                .definition
                .as_deref()
                .is_some_and(|text| text.contains("post-interest"))
        );
    }

    #[test]
    fn omc_precedes_pko_within_domain_supplement_resolution() {
        let omc = PUBLISHED_DOMAIN
            .iter()
            .position(|namespace| *namespace == "OMC");
        let pko = PUBLISHED_DOMAIN
            .iter()
            .position(|namespace| *namespace == "PKO");
        assert!(omc.is_some() && pko.is_some() && omc < pko);
    }

    #[test]
    fn canonicalization_preserves_raw_terms_but_never_model_namespaces() {
        let canonical = canonicalize_terms([
            "Corporation",
            "corporation",
            "quantity",
            "zephyr coefficient",
            "another unknown term",
        ]);

        assert_eq!(
            canonical.candidate_terms,
            [
                "Corporation",
                "quantity",
                "zephyr coefficient",
                "another unknown term"
            ]
        );
        assert_eq!(
            canonical.ontology_tags["sumo"],
            ["sumo:Corporation", "sumo:Quantity", sumo::ENTITY]
        );
        assert_eq!(
            canonical.concepts,
            ["sumo:Corporation", "sumo:Quantity", sumo::ENTITY]
        );
    }

    #[test]
    fn derived_resolution_carries_constituents_verbatim() {
        let resolved = resolve_term("superforecasting");
        assert_eq!(
            resolved.constituents,
            Some(vec![
                "base rate".to_string(),
                "fermi decomposition".to_string(),
                "bayesian updating".to_string(),
                "brier score".to_string(),
            ])
        );
        let coarse = resolve_term("zephyr coefficient");
        assert_eq!(coarse.constituents, None);
    }

    #[test]
    fn derived_resolution_carries_identity_and_authority() {
        let resolved = resolve_term("net margin");
        assert_eq!(resolved.identity.as_deref(), Some("net income / revenue"));
        assert!(
            resolved
                .authority
                .is_some_and(|value| value.contains("2026-09-10"))
        );
    }

    /// P8.4 (entropy-matched computation): the five routing rulings resolve
    /// on the derived rung through the full ladder — the path onto_anchor
    /// walks — never falling through to the coarse core ground.
    #[test]
    fn p84_routing_terms_resolve_on_the_derived_rung() {
        for term in [
            "entropy",
            "deterministic computation",
            "probabilistic computation",
            "verification oracle",
            "calibrated forecast",
        ] {
            let resolved = resolve_term(term);
            assert_eq!(resolved.tier, "derived", "{term}: {resolved:?}");
            assert_eq!(resolved.namespace, "derived", "{term}: {resolved:?}");
            assert!(
                resolved.identity.is_some() && resolved.authority.is_some(),
                "{term}: derived rung carries identity and authority"
            );
        }
        let entropy = resolve_term("entropy");
        assert!(
            entropy
                .authority
                .as_deref()
                .is_some_and(|value| value.contains("Jaynes (1957)"))
        );
    }

    #[test]
    fn model_training_alias_remains_research_only_after_capability_removal() {
        let resolved = resolve_term("model training");
        assert_eq!(
            (resolved.tier.as_str(), resolved.namespace.as_str()),
            ("derived", "derived"),
            "{resolved:?}"
        );
        assert_eq!(resolved.concept, "training");
        assert!(
            resolved.definition.as_deref().is_some_and(
                |definition| definition.contains("the tree performs no model training")
            ),
            "the retained ontology term must describe research content, not revive the removed executor: {resolved:?}"
        );
    }

    /// expect: [P5] The 2026-11-16 relay-server ruling: the bare word
    /// "relay" — the Nostr protocol role in this tree — resolves on the
    /// derived rung over software constituents, and the electro-mechanical
    /// switch (sumo:Relay) the ladder previously terminated on stays an
    /// alternative, never the anchor.
    #[test]
    fn relay_resolves_to_the_software_sense_not_the_switch() {
        for term in ["relay", "relays", "relay server", "nostr relay"] {
            let resolved = resolve_term(term);
            assert_eq!(
                (
                    resolved.tier.as_str(),
                    resolved.namespace.as_str(),
                    resolved.concept.as_str()
                ),
                ("derived", "derived", "relay_server"),
                "{term}: {resolved:?}"
            );
            assert!(
                resolved
                    .authority
                    .as_deref()
                    .is_some_and(|authority| authority.contains("2026-11-16")),
                "{term} cites the 2026-11-16 ruling: {resolved:?}"
            );
        }
        let bare = resolve_term("relay");
        assert!(
            bare.definition
                .as_deref()
                .is_some_and(|definition| definition.contains("NIP-01")),
            "the definition carries the protocol sense: {bare:?}"
        );
        assert!(
            bare.alternatives
                .iter()
                .any(|sense| sense.concept == "sumo:Relay"),
            "the electro-mechanical switch stays visible as an alternative, never the anchor: {bare:?}"
        );
    }

    /// expect: [P8.3, S188-F01] Operator-ruled DERIVED_CONCEPTS entries run
    /// ahead of broad DPV/CSO domain supplements so homonymous labels in DPV
    /// or CSO never shadow an explicit ruling, while preserving the DPV/CSO
    /// sense in `alternatives` and resolving explicit prefixed URIs directly.
    #[test]
    fn operator_ruled_derived_concepts_precede_dpv_and_cso_supplements() {
        for (term, expected_concept, expected_alt) in [
            ("seal", "sealed_eval_contract", "dpv:Seal"),
            ("reduct", "transcript_linked_media", "cso:reduct"),
            ("vsm", "viable_system_model", "cso:vsm"),
            ("tdd", "test_driven_development", "cso:tdd"),
            ("ann", "approximate_nearest_neighbor_search", "cso:ann"),
        ] {
            let resolved = resolve_term(term);
            assert_eq!(
                (
                    resolved.tier.as_str(),
                    resolved.namespace.as_str(),
                    resolved.concept.as_str()
                ),
                ("derived", "derived", expected_concept),
                "{term} must resolve to its operator-ruled derived concept: {resolved:?}"
            );
            assert!(
                resolved
                    .alternatives
                    .iter()
                    .any(|sense| sense.concept == expected_alt
                        && sense.tier == "domain_supplement"),
                "{term} must retain {expected_alt} in alternatives: {resolved:?}"
            );
        }

        let explicit_dpv = resolve_term("dpv:Seal");
        assert_eq!(
            (
                explicit_dpv.tier.as_str(),
                explicit_dpv.namespace.as_str(),
                explicit_dpv.concept.as_str()
            ),
            ("domain_supplement", "DPV", "dpv:Seal"),
            "explicit prefixed dpv:Seal must still resolve directly: {explicit_dpv:?}"
        );

        let explicit_cso = resolve_term("cso:vsm");
        assert_eq!(
            (
                explicit_cso.tier.as_str(),
                explicit_cso.namespace.as_str(),
                explicit_cso.concept.as_str()
            ),
            ("domain_supplement", "CSO", "cso:vsm"),
            "explicit prefixed cso:vsm must still resolve directly: {explicit_cso:?}"
        );

        for concept in derived::DERIVED_CONCEPTS {
            for candidate in std::iter::once(&concept.term).chain(concept.aliases.iter()) {
                let resolved = resolve_term(candidate);
                assert!(
                    resolved.namespace != "DPV" && resolved.namespace != "CSO",
                    "derived term/alias {candidate:?} ({}) shadowed by {}: {resolved:?}",
                    concept.term,
                    resolved.concept
                );
            }
        }
    }

    /// expect: Every resolution carries a match_type from the closed vocabulary,
    /// and the match_type accurately reflects how the match was found.
    #[test]
    fn match_type_records_how_each_sense_matched() {
        // Exact concept ID match
        let resolved = resolve_term("sumo:Game");
        assert_eq!(resolved.match_type, MatchType::ExactConceptId);
        assert_eq!(resolved.concept, "sumo:Game");

        // Exact name match (normalized)
        let resolved = resolve_term("Game");
        assert_eq!(resolved.match_type, MatchType::ExactName);
        assert_eq!(resolved.concept, "sumo:Game");

        // Derived concept — exact name match
        let resolved = resolve_term("net margin");
        assert_eq!(resolved.tier, "derived");
        assert_eq!(resolved.match_type, MatchType::ExactName);

        // Derived concept — alias match
        let resolved = resolve_term("npm");
        assert_eq!(resolved.tier, "derived");
        assert_eq!(resolved.match_type, MatchType::ExactAlias);
        assert_eq!(resolved.concept, "net_margin");

        // Coarse upper fallback
        let resolved = resolve_term("zephyr coefficient");
        assert_eq!(resolved.tier, "upper");
        assert_eq!(resolved.match_type, MatchType::UpperFallback);
    }

    /// expect: Alternatives also carry their match_type, so the caller can
    /// judge why each alternative sense was listed.
    #[test]
    fn alternatives_carry_match_type() {
        // "corporation" resolves to SUMO with schema.org as an alternative.
        // Both should carry their match_type. Since MatchType is an enum,
        // every alternative trivially carries a valid value — the test
        // verifies alternatives are present and carry their concept.
        let resolved = resolve_term("corporation");
        assert!(!resolved.alternatives.is_empty());
        for alt in &resolved.alternatives {
            assert!(!alt.concept.is_empty(), "alternative has empty concept");
        }
    }

    /// expect: The match_type vocabulary is closed — only the defined values
    /// ever appear.
    #[test]
    fn match_type_uses_closed_vocabulary() {
        const VALID: &[&str] = &[
            "exact_concept_id",
            "exact_name",
            "exact_label",
            "exact_alias",
            "normalized_name",
            "normalized_label",
            "normalized_alias",
            "upper_fallback",
            "not_applicable",
        ];
        for term in [
            "sumo:Game",
            "Game",
            "net margin",
            "npm",
            "margin, net",
            "corporation",
            "zephyr coefficient",
            "Provenance",
            "hasPart",
        ] {
            let resolved = resolve_term(term);
            assert!(
                VALID.contains(&resolved.match_type.as_str()),
                "{term}: unexpected match_type {:?}",
                resolved.match_type
            );
            for alt in &resolved.alternatives {
                assert!(
                    VALID.contains(&alt.match_type.as_str()),
                    "{term} alt {}: unexpected match_type {:?}",
                    alt.concept,
                    alt.match_type
                );
            }
        }
    }

    /// expect: match_type survives JSON serialization round-trip, so the
    /// onto_anchor tool output carries it to the caller.
    #[test]
    fn match_type_survives_json_round_trip() {
        for term in ["sumo:Game", "net margin", "npm", "zephyr coefficient"] {
            let resolved = resolve_term(term);
            let json = serde_json::to_value(&resolved).expect("serialize");
            assert!(
                json.get("match_type").is_some(),
                "{term}: match_type missing from JSON output"
            );
            let restored: TermResolution = serde_json::from_value(json).expect("deserialize");
            assert_eq!(restored.match_type, resolved.match_type, "{term}");
            assert_eq!(restored.concept, resolved.concept, "{term}");
        }
    }

    /// expect: The word-order reversal ladder resolves inverted phrases to
    /// the same concept as the canonical form, with Normalized* match_type.
    #[test]
    fn word_order_reversal_resolves_inverted_phrases() {
        // Derived concept: "margin, net" → "net margin"
        let normal = resolve_term("net margin");
        let inverted = resolve_term("margin, net");
        assert_eq!(normal.concept, inverted.concept);
        assert_eq!(normal.tier, "derived");
        assert_eq!(inverted.tier, "derived");
        assert_eq!(normal.match_type, MatchType::ExactName);
        assert_eq!(
            inverted.match_type,
            MatchType::NormalizedName,
            "inverted phrase should carry normalized_name match_type"
        );

        // Published concept: "argument, deductive" → "deductive argument"
        let normal = resolve_term("deductive argument");
        let inverted = resolve_term("argument, deductive");
        assert_eq!(normal.concept, inverted.concept);
        assert_eq!(
            inverted.match_type,
            MatchType::NormalizedName,
            "inverted published term should carry normalized_name"
        );
    }

    /// expect: The ladder does not singularise — deliberately coarse terms
    /// stay on the upper fallback. "consequences" and "rules" must not gain
    /// a more specific anchor.
    #[test]
    fn ladder_preserves_deliberately_coarse_terms() {
        for term in ["consequences", "rules"] {
            let resolved = resolve_term(term);
            assert_eq!(
                resolved.match_type,
                MatchType::UpperFallback,
                "{term} must stay coarse — singularisation must not fire: {resolved:?}"
            );
        }
    }
}
