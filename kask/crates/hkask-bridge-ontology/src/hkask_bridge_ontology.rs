#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! Ontology bridge — the single source of truth for ontology vocabulary and
//! the dual-axis domain-selection logic in hKask.
//!
//! Full, pinned published vocabularies are compiled into `published` by
//! `build.rs`; the modules below offer named constants, not term inventories.
//!
//! Two universal axes (P5.4), available for artifact annotation:
//! - **State axis** — Dublin Core + BIBO + CiTO (`dc_bibo`): the "what is this"
//!   noun dimension.
//! - **Process axis** — PKO (`pko`): the "how did this come to be" verb dimension.
//!
//! Upper ontology:
//! - **SUMO** (`sumo`): the Suggested Upper Merged Ontology, providing published
//!   foundational categories (Entity, Process, Object, Agent, Relation) when an
//!   actual term or explicit domain mapping selects them.
//!
//! Domain supplements (P8.1) — layered on top where the universal axes aren't
//! specific enough for a domain:
//! - **SEPIO** (`sepio`): scientific evidence and provenance — evidence,
//!   support, dispute, contradiction, confidence.
//! - **GOLEM** (`golem`): literature, narrative, persona; includes pinned
//!   CIDOC-CRM and LRMoo reuse. Unlicensed DLP terms are not emitted.
//! - **ML-Schema** (`mlschema`): machine-learning experiments.
//! - **RDF Data Cube** (`data_cube`): published `qb:` terms for cube-shaped
//!   statistics. The former local `sdmx:` identifiers were removed.
//! - **MovieLabs OMC** (`omc`): media production workflows (capture → post → distribution).
//!
//! Pipeline vocabularies (assertion extraction):
//! - **schema.org** (`schema_org`): named predicates from its complete
//!   published release for corpus assertion extraction.
//! - **RDF 1.1** (`rdf`): the pipeline uses `rdf:type`; complete RDF/RDFS
//!   namespace documents are pinned in `sources/rdf-11/`.
//!
//! The domain-selection logic (`axis`) maps explicit domain hints to an axis
//! or domain supplement. Unknown and empty hints return `None`.
//!
//! ## Term resolution (P8.3)
//!
//! Term resolution consults actual published and derived senses in stable order:
//!
//! 1. **Domain supplement** — the domain's specific published vocabulary.
//! 2. **Derived concepts** — recorded compositions (`derived`), each carrying
//!    its identity and authority citation. Artifact anchoring does not use this
//!    rung.
//! 3. **Upper ontology** — the full SUMO distribution (tier `upper`).
//! 4. **General vocabulary** — schema.org, after SUMO.
//! 5. **State-axis senses** — published Dublin Core, BIBO and CiTO terms.
//!
//! Only an actual published or derived match produces a `TermResolution`;
//! blank and unmatched terms return `None`. Published resolutions carry the
//! source's own definition when supplied; an absent definition is never filled
//! with a private gloss.
//!
//! Architectural invariant (user directive 2026-08-05): ontologies are domain
//! maps; MCP servers are functional-area maps; these are orthogonal. No
//! ontology vocabulary lives inside an MCP server. Every server that does
//! tagging depends on this crate.
//!
//! References:
//! - Dublin Core: <https://www.dublincore.org/specifications/dublin-core/dcmi-terms/>
//! - BIBO: <https://www.dublincore.org/specifications/bibo/>
//! - CiTO: <https://sparontologies.github.io/cito/current/cito.html>
//! - PKO: Carriero et al. (2025, arXiv:2503.20634)
//! - SUMO: <https://github.com/ontologyportal/sumo> — Pease, A. (2010).
//!   Ontology: A Practical Guide. Articulate Software Press.
//! - SEPIO: https://github.com/monarch-initiative/SEPIO-ontology
//! - GOLEM: Pianzola et al. (GOLEM Lab, 2024). <https://ontology.golemlab.eu/>
//! - ML-Schema: <https://www.w3.org/community/ml-schema/>
//! - RDF Data Cube: <https://www.w3.org/TR/vocab-data-cube/>

pub mod axis;
#[cfg(test)]
mod constituent_triage;
pub mod data_cube;
pub mod dc_bibo;
pub mod derived;
pub mod disambiguation;
pub mod golem;
pub mod ml_schema;
pub mod omc;
pub mod ontology_graph;
pub mod pko;
pub mod published;
#[cfg(test)]
mod published_sources;
pub mod rdf;
pub mod schema_org;

pub mod sepio;
pub mod sumo;
pub mod term_resolution;
pub mod validation;

// Re-export the universal-axis type aliases at the crate root for ergonomic
// access (`hkask_bridge_ontology::DcConcept`, `::PkoConcept`).
pub use dc_bibo::DcConcept;
pub use pko::PkoConcept;
