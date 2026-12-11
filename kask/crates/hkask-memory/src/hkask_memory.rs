#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! hKask Memory — one unified memory store, ontology-discriminated.
//!
//! The ontology blob on each h_mem carries dual-axis anchoring
//! (PKO process axis + DC state axis). A process-anchored h_mem
//! (e.g., a chat turn) carries PKO procedure/step; a state-anchored h_mem
//! (e.g., a fact) carries DC type/subject. All h_mems are stored,
//! recalled, and queried through the single [`MemoryStore`].
//!
//! **Flow:** chat stream → chunks → each chunk tagged with both the best-fit
//! state axis (Dublin Core) and the best-fit process axis (PKO). The
//! `HMemOntology` blob is the discriminator; the `perspective` field is
//! provenance (who wrote the memory), not a type classifier.
//!
//! **Recall deduplication** runs at recall time in `recall_dedup` (BLAKE3 hash
//! over canonical entity-attribute-value content, first-seen-wins). There is
//! no shared UI rendering layer: each consuming surface serializes recalled
//! memories in its own shape. Writers, backfill, and recall do share one
//! semantic-passage identity function so an embedding always joins the same
//! h_mem representation. See ADR-060 for the rendering decision and rationale.
//!
//! **Reference models:** temporal/bitemporal semantics (Jensen & Snodgrass,
//! Allen, SQL:2011, Fowler, Tarjan) are held as operator-owned own-words
//! commentary in `zk-ref-open` `temporal-bitemporal-and-tbox-reference-models.md`;
//! the dual-axis ontology is PKO (process) + Dublin Core (state).

pub(crate) mod bayesian; // Confidence combination via log-odds pooling
pub mod consolidation_service; // Memory consolidator (confidence-floor cleanup)
pub mod curator_store; // Sovereign Curator SQLCipher store opening and self-healing
pub mod federated_recall; // Identity-bound read-only external passage retrieval
pub mod lexical; // Rare-term inverted index — the lexical leg of hybrid retrieval
pub mod maintenance; // Admission-aware age prune and normalized-value dedup
pub mod memory_store; // Unified store (ontology-discriminated)
pub mod ranking; // Deterministic recall ordering policy
pub mod recall_dedup;
pub mod salience;
pub mod temporal_conflicts; // Pure-Rust temporal interval overlap & sweep-line clash grouper
#[cfg(feature = "test-fixture")]
pub mod test_support;
pub mod text_chunking; // Pure chunking helpers (no store access)

pub use bayesian::{ConfidenceUpdate, apply_confidence_update, combine_confidences};
pub use consolidation_service::MemoryConsolidator;
pub use curator_store::{
    CuratorOpenConfig, CuratorOpenFailure, CuratorStoreSet, DEFAULT_HEAL_RETRY_INTERVAL,
    SelfHealingStore, ensure_db_parent_dir, journal_storage_open, open_curator_store_set,
    parse_memory_life_days_value, resolve_curator_db_path, resolve_curator_private_db_path,
};
pub use federated_recall::{
    AdmittedSourceSet, BundleAsset, BundleManifest, ExternalPassageBatch, ExternalPassageHit,
    FEDERATED_SOURCES_MANIFEST_FILENAME, FederatedAdmissionError, FederatedHit,
    FederatedRecallError, FederatedSourceCache, FederatedSourceKind, FederatedSourceSpec,
    FederatedSourceState, FederatedSourceStatus, FederatedSourcesManifest, MaterializationReceipt,
    MaterializedProvenance, RankedSourceBatch, ReadOnlyPassageSource, classify_federated_error,
    default_federated_manifest_path, federated_manifest_path_under, interleave_ranked_batches,
};

pub use hkask_types::similarity::cosine_distance;
pub use maintenance::{
    DedupReport, MaintenanceScope, PruneReport, RowAdmission, scan_hmems_by_prefix_uncapped,
};
pub use memory_store::{
    MemoryStore, MemoryStoreError, is_canonical_entity_key, semantic_passage_for_h_mem,
};
pub use ranking::{HeuristicRanker, RankCandidate, RankedCandidate, RecallRanker};

/// Minimum poll cadence for memory maintenance loops.
///
/// Consolidation and distillation are time-based, distillation-gated passes;
/// a cadence configured below one minute would poll faster than the passes
/// can do useful work. Both the editor bridge and the curator server clamp to
/// this floor so the two schedulers cannot drift (magic-number audit X-08).
pub const MIN_MAINTENANCE_CADENCE_SECS: u64 = 60;

/// Entity prefixes whose rows automatic maintenance may hard-delete.
///
/// The operator's `curator_memory_prune` valve is fail-closed to episodic
/// prefixes. Automatic confidence-floor consolidation must honor the same
/// boundary: a model caller can lower a knowledge-layer row's confidence
/// through `memory_update` / `memory_resolve_contradiction`, so deleting every
/// low-confidence row would bypass the operator-approval boundary the prune
/// valve exists to enforce.
pub const AUTO_PRUNABLE_ENTITY_PREFIXES: &[&str] = &["curator:thread:", "skill_use_issue:"];

/// Whether automatic maintenance may hard-delete rows for `entity`.
#[must_use]
pub fn is_auto_prunable_entity(entity: &str) -> bool {
    AUTO_PRUNABLE_ENTITY_PREFIXES
        .iter()
        .any(|prefix| entity.starts_with(prefix))
}

pub use temporal_conflicts::{
    ConflictGroup, TimedFact, ValiditySpan, canonical_json_hash, detect_temporal_clashes,
};
pub use text_chunking::strip_gutenberg_headers;

// ── Canonical span namespace (hoisted from 5 per-call .expect() sites) ──
//
// `SpanNamespace::try_from` is not `const fn` (it validates against the
// runtime canonical-namespace registry). This `LazyLock` computes the
// canonical `reg.memory.encode` namespace once and caches it. All memory
// modules reuse `MEMORY_ENCODE_SPAN` instead of `.expect()`-ing at each
// call site. The `.expect` here is the single legitimate site — it pins
// the invariant that `reg.memory.encode` is registered.

use std::sync::LazyLock;

pub(crate) static MEMORY_ENCODE_SPAN: LazyLock<hkask_types::event::SpanNamespace> =
    LazyLock::new(|| {
        hkask_types::event::SpanNamespace::try_from(
            hkask_types::regulation::RegulationSpan::MemoryEncode,
        )
        .expect("reg.memory.encode is in CANONICAL_NAMESPACES")
    });

#[cfg(test)]
mod tests {
    use super::*;

    /// The maintenance-cadence floor is shared by the editor consolidation
    /// timer and the curator distillation timer; a configured cadence below
    /// one minute clamps to it, and a longer cadence is preserved.
    #[test]
    fn maintenance_cadence_floor_clamps_fast_cadences_only() {
        assert_eq!(MIN_MAINTENANCE_CADENCE_SECS, 60);
        for (configured, expected) in [(0, 60), (5, 60), (120, 120)] {
            let cadence = configured;
            assert_eq!(cadence.max(MIN_MAINTENANCE_CADENCE_SECS), expected);
        }
    }
}
