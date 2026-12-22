//! SUMO (Suggested Upper Merged Ontology) vocabulary bridge.
//!
//! SUMO is the upper ontology — the general-purpose fallback for domains
//! that don't map to a specific supplement (SEPIO, GOLEM, ML-Schema).
//! It provides the foundational categories (Entity, Process, Object, Agent,
//! Relation) that all domain supplements ultimately specialize. Where Dublin
//! Core is the universal state axis and PKO is the universal process axis,
//! SUMO is the universal *upper* ontology that gives those axes a formal
//! grounding when no domain supplement applies.
//!
//! SUMO is the universal fallback for `select_ontology_anchor` and for term
//! resolution when no published or derived sense matches. Unknown and empty
//! domain hints route to SUMO for formal categorization; the no-match result is
//! explicitly marked `upper_fallback` so callers can distinguish it from an
//! exact SUMO resolution.
//!
//! Reference: <https://github.com/ontologyportal/sumo>
//! Pease, A. (2010). Ontology: A Practical Guide. Articulate Software Press.
//! SUMO is actively maintained by Adam Pease and the Ontology Portal project.
//!
//! The full SUMO distribution is loaded from the pinned sources in
//! `sources/sumo/` and resolved through `published` (every term, with its
//! Merge.kif or domain-file documentation). This module only names the
//! concepts hKask code emits directly; `named_concepts_are_published` fails
//! the build if one is not in the loaded distribution.

/// A SUMO concept URI — the canonical identifier for an upper-ontology concept.
pub type SumoConcept = &'static str;

// ── Foundational categories (SUMO top-level) ────────────────────────────────

/// The root of the SUMO hierarchy — anything that exists.
/// SUMO: `sumo:Entity` (subclass of nothing; the root).
pub const ENTITY: SumoConcept = "sumo:Entity";

/// A physical or abstract object — something with identity that persists.
/// SUMO: `sumo:Object` (subclass of Entity).
pub const OBJECT: SumoConcept = "sumo:Object";

/// A process — a temporally extended event or action.
/// SUMO: `sumo:Process` (subclass of Entity; the dynamic counterpart to Object).
pub const PROCESS: SumoConcept = "sumo:Process";

/// An agent — something that can act intentionally.
/// SUMO: `sumo:AutonomousAgent` (subclass of Object; the capacity for
/// intentional action). Note: SUMO has no `Agent` class — `agent` is a
/// CaseRole relation; the class is `AutonomousAgent`.
pub const AUTONOMOUS_AGENT: SumoConcept = "sumo:AutonomousAgent";

/// A relation between entities — the formal grounding for KG triples.
/// SUMO: `sumo:Relation` (subclass of Entity; the meta-level for predicates).
pub const RELATION: SumoConcept = "sumo:Relation";

// ── Cognitive / informational categories ────────────────────────────────────

/// A proposition — a declarative content that can be true or false.
/// SUMO: `sumo:Proposition` (subclass of Entity; the carrier of truth values).
pub const PROPOSITION: SumoConcept = "sumo:Proposition";

/// A text — a linguistic representation.
/// SUMO: `sumo:Text` (subclass of ContentBearingObject; a document/passage).
/// Note: SUMO models "representation" as the relation `represents`, not a
/// class — there is no `sumo:Representation` class.
pub const TEXT: SumoConcept = "sumo:Text";

/// A quantity — a measurable amount.
/// SUMO: `sumo:Quantity` (subclass of Entity; the carrier of measurements).
pub const QUANTITY: SumoConcept = "sumo:Quantity";

/// A time measure — a temporal quantity or interval.
/// SUMO: `sumo:TimeMeasure` (subclass of Quantity; temporal ordering/duration).
pub const TIME_MEASURE: SumoConcept = "sumo:TimeMeasure";

/// A corporation — a business organization with a legal identity distinct
/// from its owners.
/// SUMO: `sumo:Corporation` (subclass of `Business`).
/// Re-homed here when the FIBO rung was removed: FIBO's
/// `fibo-be-le-cb:Corporation` was the domain-supplement anchor for
/// corporation terms, and SUMO publishes a class for the same concept.
/// Resolved by `onto_anchor("corporation")` at the `upper` tier.
pub const CORPORATION: SumoConcept = "sumo:Corporation";

// ── Relations (for KG triples) ──────────────────────────────────────────────

/// A subsumption / sub-class relation — A is-a B.
/// SUMO: `sumo:subclass` (the formal is-a relation).
pub const SUBCLASS: SumoConcept = "sumo:subclass";

/// A part-of relation — A is part of B.
/// SUMO: `sumo:part` (mereological containment).
pub const PART: SumoConcept = "sumo:part";

/// An attribute relation — A has-attribute B.
/// SUMO: `sumo:attribute` (property ascription).
pub const ATTRIBUTE: SumoConcept = "sumo:attribute";

/// A cause relation — A causes B.
/// SUMO: `sumo:causes` (causal dependency; the "why" grounding).
pub const CAUSES: SumoConcept = "sumo:causes";

#[cfg(test)]
mod tests {
    use super::*;

    /// Fabrication guard: every concept named here is published in the
    /// loaded SUMO distribution.
    #[test]
    fn named_concepts_are_published() {
        for term in [
            ENTITY,
            OBJECT,
            PROCESS,
            AUTONOMOUS_AGENT,
            RELATION,
            PROPOSITION,
            TEXT,
            QUANTITY,
            TIME_MEASURE,
            CORPORATION,
            SUBCLASS,
            PART,
            ATTRIBUTE,
            CAUSES,
        ] {
            let published = crate::published::get(term)
                .unwrap_or_else(|| panic!("{term} is not in the loaded SUMO distribution"));
            assert_eq!(published.namespace, "SUMO", "{term}");
        }
    }
}
