//! Unified memory store — one store for all h_mems, ontology-discriminated.
//!
//! The ontology blob on each h_mem carries dual-axis anchoring
//! (PKO process axis + DC state axis). A process-anchored h_mem carries
//! PKO procedure/step; a state-anchored h_mem carries DC type/subject.
//!
//! The `perspective` field is provenance (who wrote the memory), not a
//! type classifier. The intended flow is chat stream → chunks → each
//! chunk tagged with both the best-fit state axis (Dublin Core) and the
//! best-fit process axis (PKO), so the `HMemOntology` blob is the discriminator.
//!
//! `MemoryStore` wraps `HMemStore` + `EmbeddingStore` and provides:
//! - `prepare_semantic_write()` / `prepare_semantic_revision()` — derive the
//!   canonical passage and require atomic row/vector publication
//! - `store()` — raw EAV/control writes, without a semantic-recall guarantee
//! - `query_deduped()` / `query_deduped_untouched()` — recall with decay + dedup
//! - Embedding operations (store, search, purge)
//! - Consolidation helpers (update_confidence, delete_h_mem)
//!
//! The decay model (Wozniak-Gorzelanczyk, 1995: R(t) = exp(-t/S)) is applied
//! at recall time.

use std::sync::Arc;

use hkask_storage::database::value::DbValue;
use hkask_storage::{
    EmbeddingError, EmbeddingStore, HMem, HMemError, HMemId, HMemStore, SearchOutcome,
};
use hkask_types::RegulationSink;
use hkask_types::event::{CyclePhase, RegulationRecord, Span};
use hkask_types::visibility::Confidence;
use thiserror::Error;

use crate::maintenance::TURN_STORAGE_PREFIX;

#[derive(Error, Debug)]
pub enum MemoryStoreError {
    #[error("HMem error: {0}")]
    HMem(#[from] HMemError),
    #[error("Embedding error: {0}")]
    Embedding(#[from] EmbeddingError),
    #[error("No embeddings found for centroid: {0}")]
    NoEmbeddingsForCentroid(String),
    #[error("Invalid entity key: {0}")]
    InvalidEntityKey(String),
}

/// The charset floor is storage's universal h_mem write gate
/// (`HMemStore::insert` / `insert_on`). Re-exported here so the distillation
/// writer and other curator callers keep one predicate; MemoryStore's
/// `validate_entity_key` adds the retired `skill:` prefix rule on top.
/// Existing rows are grandfathered until the normalization session
/// (card 7d17d334); the gate stops new drift, it does not migrate history.
pub use hkask_storage::is_canonical_entity_key;

fn validate_entity_key(entity: &str) -> Result<(), MemoryStoreError> {
    if is_canonical_entity_key(entity) {
        // The retired 'skill:' prefix is charset-canonical, so the charset
        // gate alone passes it — the drift class the 2026-11-14/16 therapy
        // scans measured accumulating at the writer level (algedonic card
        // 6e178f39: 22 live rows, +4 in the three days before this gate).
        // The bare-name convention is the ruling (ac85c2c8); existing rows
        // are grandfathered like every other key-form fix (ba0ac90d).
        if let Some(bare) = entity.strip_prefix("skill:") {
            return Err(MemoryStoreError::InvalidEntityKey(format!(
                "'{entity}' carries the retired 'skill:' prefix — skill knowledge uses the \
                 BARE skill name as entity key (ruling ac85c2c8, algedonic card 6e178f39): \
                 pass '{bare}', not '{entity}'. Existing rows are grandfathered; this \
                 gate stops new drift."
            )));
        }
        return Ok(());
    }
    Err(MemoryStoreError::InvalidEntityKey(format!(
        "'{entity}' is not a canonical curator entity key — keys are lowercase [a-z0-9:._-] \
         (no spaces, pipes, or uppercase). Namespaced system records use '<namespace>:…' \
         (curator:, curator:goal:, curator:thread:, skill_use_issue:, kanban:, agent:); \
         skill knowledge uses the BARE skill name (ruling ac85c2c8); lessons use bare \
         lowercase-hyphen slugs; the curator's own process records use 'curator-process'. \
         Never concatenate category and slug with ' | '. See \
         kask/docs/architecture/memory-system-specification.md §3."
    )))
}

/// Reconstruct the exact semantic passage a supported h_mem writer embeds.
///
/// Plain chunks use their string value. Distilled mutable state requires its
/// provenance-bearing `recall_text`; durable lessons use `text`. Goal projections
/// use a bounded recall view; canonical goal payloads remain in the goal store.
/// Tool observations without explicit text derive a passage without modifying the value.
pub fn semantic_passage_for_h_mem(h_mem: &HMem) -> Option<String> {
    semantic_passage_for_value(
        h_mem.entity.as_str(),
        &h_mem.attribute,
        &h_mem.value,
        h_mem.provenance,
    )
}

fn semantic_passage_for_value(
    entity: &str,
    attribute: &str,
    value: &serde_json::Value,
    provenance: hkask_storage::Provenance,
) -> Option<String> {
    let passage = explicit_semantic_passage(entity, attribute, value);
    passage.or_else(|| {
        (provenance == hkask_storage::Provenance::ToolObserved)
            .then(|| format!("{entity} {attribute}: {value}"))
    })
}

fn explicit_semantic_passage(
    entity: &str,
    attribute: &str,
    value: &serde_json::Value,
) -> Option<String> {
    if let Some(text) = value.as_str() {
        return (!text.is_empty()).then(|| text.to_string());
    }
    if value
        .get("mutable_state")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
    {
        return value
            .get("recall_text")
            .and_then(serde_json::Value::as_str)
            .filter(|text| !text.is_empty())
            .map(ToString::to_string);
    }
    if let Some(recall_text) = value
        .get("recall_text")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Some(recall_text.to_string());
    }
    if let Some(text) = value
        .get("text")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
    {
        return Some(text.to_string());
    }
    if entity.starts_with("curator:goal:") {
        return Some(format!("goal event {attribute}: {}", value));
    }
    None
}

/// A semantic write cannot publish its row without the vector for its passage.
/// Preparation derives missing recall text; inference runs outside database locks.
#[must_use = "embed passage() and publish, or no memory is written"]
pub struct SemanticWrite<'a> {
    memory: &'a MemoryStore,
    h_mem: HMem,
    passage: String,
    replacing: Option<(hkask_storage::HMemId, Option<String>)>,
}

impl SemanticWrite<'_> {
    pub fn passage(&self) -> &str {
        &self.passage
    }

    /// zed-kask: D100 Phase 2 (2026-11-06) — the write's row provenance: the
    /// publish path routes the passage embed by it (a private-marked row's
    /// passage embeds through the private leg's local model only — the
    /// model-string discipline). The write preserves the prepared row's
    /// routing provenance; callers can join a stricter route before publication.
    pub fn inference_provenance(&self) -> hkask_types::InferenceProvenance {
        self.h_mem.inference_provenance
    }

    /// Route a prepared revision using the caller's joined inference provenance.
    #[must_use]
    pub fn with_inference_provenance(
        mut self,
        provenance: hkask_types::InferenceProvenance,
    ) -> Self {
        if provenance == hkask_types::InferenceProvenance::PrivateInference {
            self.h_mem.inference_provenance = provenance;
        }
        self
    }

    /// Commit the row and vector together, preserving the prior row on failure.
    pub fn publish(
        self,
        vector: &[f32],
        model: &str,
    ) -> Result<hkask_storage::HMemId, MemoryStoreError> {
        self.publish_with_guard(vector, model, |_, _| Ok(()))
    }

    /// [`Self::publish`] with a caller guard that reads the same write
    /// transaction after the h_mem row is inserted. A guard error rolls the
    /// whole publication back.
    pub fn publish_with_guard<E: From<hkask_storage::HMemError>>(
        self,
        vector: &[f32],
        model: &str,
        guard: impl FnOnce(&hkask_storage::TxnReads<'_, '_>, &HMem) -> Result<(), E>,
    ) -> Result<HMemId, E> {
        if !self
            .memory
            .embedding
            .uses_driver(self.memory.h_mem_store.driver())
        {
            return Err(E::from(HMemError::Infra(
                hkask_types::InfrastructureError::database(
                    "semantic publication requires h_mem and embedding stores to share one database driver; use MemoryStore::open/open_existing or construct both stores from the same driver",
                ),
            )));
        }
        self.memory.embedding.publish_h_mem_with_guard(
            &self.h_mem,
            self.replacing
                .as_ref()
                .map(|(id, passage)| (id, passage.as_deref())),
            vector,
            model,
            &self.passage,
            |attribute, value, provenance| {
                semantic_passage_for_value(self.h_mem.entity.as_str(), attribute, value, provenance)
            },
            guard,
        )?;
        self.memory.emit_store_event(&self.h_mem);
        Ok(self.h_mem.id)
    }
}

/// Result of computing a style centroid over a prefix-scoped embedding set.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CentroidResult {
    pub centroid: Vec<f32>,
    pub passage_count: usize,
    pub stored: bool,
}

/// Outcome of an age-based prune operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PruneOutcome {
    /// Total h_mems that matched the age cutoff.
    pub candidates: usize,
    /// Successfully deleted.
    pub deleted_count: usize,
    /// Spared because they were recalled within the grace window.
    pub spared_count: usize,
    /// Individual delete failures (counted, not aborting the batch).
    pub failed_count: usize,
}

/// Outcome of a normalized-value dedup operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DedupOutcome {
    /// Total h_mems scanned.
    pub scanned: usize,
    /// Groups that contained 2+ near-duplicate values.
    pub groups_with_dupes: usize,
    /// Successfully deleted (forgotten — the row is removed).
    pub deleted_count: usize,
    /// Individual delete failures (counted, not aborting the batch).
    pub failed_count: usize,
    /// Non-string h_mems skipped (structural dedup is the EAV path's job).
    pub skipped_non_string: usize,
    /// Turn-storage h_mems skipped: repeated turn text is a repeated turn,
    /// not a duplicate fact.
    pub skipped_turn_storage: usize,
}

/// Default memory life in days: 90 days (a quarter).
///
/// Wozniak & Gorzelanczyk (1995), equation (3): R(t) = exp(-t/S).
pub(crate) const DEFAULT_MEMORY_LIFE_DAYS: f64 = crate::bayesian::DEFAULT_MEMORY_LIFE_DAYS;

/// Unified memory store — one store for all h_mems.
///
/// The ontology blob on each h_mem carries dual-axis anchoring. `store()`
/// accepts any h_mem; the ontology classifies it. Recall queries filter by
/// `perspective` (who wrote this) when needed — the curator's
/// perspective-scoped recall uses this shape.
///
/// Decay (Wozniak-Gorzelanczyk, 1995) is applied at recall time:
/// `R(t) = exp(-t/S)` where `t` is days since `recalled_at` and `S` is
/// `memory_life_days` (default 90). `touch_recall` resets the clock.
///
/// Text chunking (`chunk_text`, `strip_gutenberg_headers`) is exposed as
/// associated functions delegating to [`crate::text_chunking`] — they touch
/// no store state.
pub struct MemoryStore {
    event_sink: Option<Arc<dyn RegulationSink>>,
    h_mem_store: HMemStore,
    embedding: Arc<EmbeddingStore>,
    memory_life_days: f64,
}

impl MemoryStore {
    /// The default memory life in days (the decay constant S in
    /// R(t) = exp(-t/S), Wozniak-Gorzelanczyk 1995). Exposed so
    /// `RealMemoryPort::new` can fall back to it when
    /// `HKASK_MEMORY_LIFE_DAYS` is unset or malformed.
    pub fn default_memory_life_days() -> f64 {
        DEFAULT_MEMORY_LIFE_DAYS
    }

    /// Create a new `MemoryStore` from h_mem and embedding stores.
    pub fn new(h_mem_store: HMemStore, embedding_store: EmbeddingStore) -> Self {
        Self {
            h_mem_store,
            embedding: Arc::new(embedding_store),
            event_sink: None,
            memory_life_days: DEFAULT_MEMORY_LIFE_DAYS,
        }
    }

    /// Open a SQLCipher database and construct a `MemoryStore` from the
    /// composition root's shared connection pool. Canonical constructor for
    /// writable file-backed storage.
    ///
    /// The registry is owned by the process's composition root: every opener
    /// of one canonical path shares one pool, so a second store cannot create
    /// the independent pool that made the 2026-12-06 WAL corruption possible.
    pub fn open(
        registry: &hkask_storage::DatabaseRegistry,
        db_path: &str,
        passphrase: &str,
        dim: usize,
    ) -> Result<Self, hkask_storage::DatabaseError> {
        let database = hkask_storage::open_database_with_registry(registry, db_path, passphrase)?;
        Self::from_database(database, db_path, dim)
    }

    /// Open an existing SQLCipher database for read-write access without
    /// creating directories or a new database file when `db_path` is absent,
    /// sharing the composition root's pool for that canonical path.
    pub fn open_existing(
        registry: &hkask_storage::DatabaseRegistry,
        db_path: &str,
        passphrase: &str,
        dim: usize,
    ) -> Result<Self, hkask_storage::DatabaseError> {
        let database = hkask_storage::Database::open_existing(db_path, passphrase)?
            .with_registry(registry.clone());
        database.sqlite_pool()?;
        Self::from_database(database, db_path, dim)
    }

    /// Open an existing SQLCipher database for sealed, read-only retrieval.
    ///
    /// The storage handle enforces SQLite read-only flags and skips schema,
    /// migration, maintenance, and inventory writes. Mutating `MemoryStore`
    /// methods therefore fail at the database boundary rather than relying on
    /// caller discipline.
    pub fn open_read_only(
        db_path: &str,
        passphrase: &str,
        dim: usize,
    ) -> Result<Self, hkask_storage::DatabaseError> {
        let database = hkask_storage::Database::open_read_only(db_path, passphrase)?;
        Self::from_database(database, db_path, dim)
    }

    /// Open an existing database for live read-only retrieval (CORP-2).
    ///
    /// Reads a WAL-mode database correctly while a writer is active, but
    /// performs no schema, lease, inventory, or data writes. Use for
    /// read-only tools that may run against a live corpus DB.
    pub fn open_read_only_live(
        db_path: &str,
        passphrase: &str,
        dim: usize,
    ) -> Result<Self, hkask_storage::DatabaseError> {
        let database = hkask_storage::Database::open_read_only_live(db_path, passphrase)?;
        Self::from_database(database, db_path, dim)
    }

    fn from_database(
        database: hkask_storage::Database,
        db_path: &str,
        dim: usize,
    ) -> Result<Self, hkask_storage::DatabaseError> {
        use hkask_storage::database::sqlite::SqliteDriver;
        let pool = database.sqlite_pool()?;
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path));
        let h_mem_store = HMemStore::from_driver(Arc::clone(&driver));
        let embedding_store = EmbeddingStore::from_driver(driver, dim)
            .map_err(|error| hkask_storage::DatabaseError::SqlCipher(error.to_string()))?;
        Ok(Self::new(h_mem_store, embedding_store))
    }

    /// Create an `MemoryStore` with no usable embedding capability.
    ///
    /// For callers that recall by entity/EAV only and never embed (the
    /// could not be opened). Embedding calls on the returned store will
    /// fail at the storage layer rather than being silently accepted.
    ///
    /// Fallible because `EmbeddingStore::from_driver` can fail for a
    /// driver-shape reason (a `Sqlite` provider whose `sqlite_pool()` is
    /// `None`) that has nothing to do with the dimension. A caller reaching
    /// here *because* its own `from_driver` call already failed would panic
    /// on an `expect`, turning a degraded-memory path into a crash.
    pub fn try_new_without_embeddings(h_mem_store: HMemStore) -> Result<Self, MemoryStoreError> {
        let embedding_store = EmbeddingStore::from_driver(
            Arc::clone(h_mem_store.driver()),
            1, // dim=1 — never used; this store does not embed
        )?;
        Ok(Self::new(h_mem_store, embedding_store))
    }

    /// The hmems high-water rowid — the consolidation gate's change signal
    /// (hang-audit Pr4). Every insert moves it and every update is
    /// delete-plus-reinsert; see `HMemStore::max_rowid`.
    pub fn max_h_mem_rowid(&self) -> Result<i64, hkask_storage::HMemError> {
        self.h_mem_store.max_rowid()
    }

    pub fn consolidation_watermark(
        &self,
        confidence_floor: f64,
    ) -> Result<(i64, i64), hkask_storage::HMemError> {
        self.h_mem_store.consolidation_watermark(confidence_floor)
    }

    pub fn with_ledger(mut self, sink: Arc<dyn RegulationSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    pub fn with_memory_life_days(mut self, days: f64) -> Self {
        self.memory_life_days = days;
        self
    }

    pub fn memory_life_days(&self) -> f64 {
        self.memory_life_days
    }

    /// Access the underlying `EmbeddingStore` for direct operations.
    pub fn embedding_store(&self) -> &EmbeddingStore {
        &self.embedding
    }

    // ── Store ──────────────────────────────────────────────────────────────

    /// Prepare a knowledge write, deriving a passage from the supplied value
    /// when it has no supported text. Raw EAV/control writes use `store` instead.
    pub fn prepare_semantic_write(
        &self,
        h_mem: HMem,
    ) -> Result<SemanticWrite<'_>, MemoryStoreError> {
        validate_entity_key(h_mem.entity.as_str())?;
        Ok(self.semantic_write(h_mem, None))
    }

    /// Revise a memory without losing its semantic identity or metadata.
    /// Row rotation is retained; a stale handle cannot resurrect a deleted row.
    pub fn prepare_semantic_revision(
        &self,
        id: &hkask_storage::HMemId,
        value: serde_json::Value,
        confidence: Confidence,
    ) -> Result<SemanticWrite<'_>, MemoryStoreError> {
        let mut h_mem = self.h_mem_store.get_by_id(id)?.ok_or_else(|| {
            HMemError::NotFound(hkask_types::NotFound {
                entity_type: "h_mem".into(),
                id: id.to_string(),
            })
        })?;
        let old_passage = semantic_passage_for_h_mem(&h_mem);
        h_mem.id = hkask_storage::HMemId::new();
        h_mem.value = value;
        h_mem.confidence = confidence;
        h_mem.observed_at = chrono::Utc::now();
        h_mem.recalled_at = h_mem.observed_at;
        Ok(self.semantic_write(h_mem, Some((*id, old_passage))))
    }

    fn semantic_write<'a>(
        &'a self,
        mut h_mem: HMem,
        replacing: Option<(hkask_storage::HMemId, Option<String>)>,
    ) -> SemanticWrite<'a> {
        let passage = semantic_passage_for_h_mem(&h_mem).unwrap_or_else(|| {
            let passage = format!("{} {}: {}", h_mem.entity, h_mem.attribute, h_mem.value);
            if let Some(object) = h_mem.value.as_object_mut() {
                object.insert(
                    "recall_text".into(),
                    serde_json::Value::String(passage.clone()),
                );
            } else {
                h_mem.value = serde_json::json!({"value": h_mem.value, "recall_text": passage});
            }
            passage
        });
        SemanticWrite {
            memory: self,
            h_mem,
            passage,
            replacing,
        }
    }

    /// Store raw EAV/control state without a semantic-recall guarantee.
    /// Knowledge writers use `prepare_semantic_write` / `prepare_semantic_revision`.
    /// No visibility/perspective invariants — the ontology
    /// blob classifies the memory. The caller is responsible for setting the
    /// ontology (state-anchored h_mems get `HMemOntology::state()`,
    /// process-anchored h_mems get `HMemOntology::process()`).
    ///
    /// Rejects a non-canonical entity key (see `validate_entity_key`).
    ///
    /// Emits a `reg.memory.encode` span for observability.
    pub fn store(&self, h_mem: HMem) -> Result<(), MemoryStoreError> {
        validate_entity_key(h_mem.entity.as_str())?;
        self.h_mem_store.insert(&h_mem)?;
        self.emit_store_event(&h_mem);
        Ok(())
    }

    /// Publish related h_mems while atomically replacing one EAV control key.
    /// Every h_mem in the batch must carry a canonical entity key (see
    /// `validate_entity_key`); the control key identifies a row the batch
    /// replaces, so it is covered by the batch's own validation.
    pub fn store_batch_replacing_key_atomic(
        &self,
        h_mems: &[HMem],
        entity: &str,
        attribute: &str,
    ) -> Result<(), MemoryStoreError> {
        for h_mem in h_mems {
            validate_entity_key(h_mem.entity.as_str())?;
        }
        self.h_mem_store.insert_batch_replacing_key_atomic(
            h_mems,
            &hkask_storage::EntityRef::from(entity),
            attribute,
        )?;
        for h_mem in h_mems {
            self.emit_store_event(h_mem);
        }
        Ok(())
    }

    /// Publish a batch of corpus passages and their vectors in one atomic
    /// SQLite transaction, preserving canonical entity-key validation and
    /// driver-sharing invariants.
    pub fn publish_corpus_batch(
        &self,
        entries: &[hkask_storage::CorpusPassageBatchEntry<'_>],
    ) -> Result<(), MemoryStoreError> {
        if entries.is_empty() {
            return Ok(());
        }
        if !self.embedding.uses_driver(self.h_mem_store.driver()) {
            return Err(HMemError::Infra(hkask_types::InfrastructureError::database(
                "semantic publication requires h_mem and embedding stores to share one database driver; use MemoryStore::open/open_existing or construct both stores from the same driver",
            ))
            .into());
        }
        for entry in entries {
            validate_entity_key(entry.entity_ref.as_str())?;
        }
        self.embedding.publish_corpus_batch(entries)?;
        for entry in entries {
            if let Some(text_h_mem) = entry.text_h_mem {
                self.emit_store_event(text_h_mem);
            }
        }
        Ok(())
    }

    fn emit_store_event(&self, h_mem: &HMem) {
        if let Some(sink) = &self.event_sink {
            let span = Span::new(crate::MEMORY_ENCODE_SPAN.clone(), "stored");
            let event = RegulationRecord::new(
                h_mem.access.owner_webid,
                span,
                CyclePhase::Act,
                serde_json::json!({"entity": h_mem.entity, "attribute": h_mem.attribute}),
                0,
            );
            if let Err(e) = sink.persist(&event) {
                tracing::warn!(target: "hkask.memory", error = %e, "Failed to persist reg.memory span");
            }
        }
    }

    // ── Recall ─────────────────────────────────────────────────────────────

    /// Query by entity with deduplication, confidence decay, and recall-touch.
    ///
    /// Applies Wozniak-Gorzelanczyk (1995) forgetting curve decay at recall
    /// and resets the recall clock via `touch_recall`.
    pub fn query_deduped(&self, entity: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        let deduped = self.query_deduped_untouched(entity)?;
        for t in &deduped {
            if let Err(e) = self.h_mem_store.touch_recall(&t.id) {
                tracing::warn!(
                    target: "reg.memory.decay",
                    triple_id = %t.id,
                    error = %e,
                    "Failed to touch_recall h_mem — decay clock not reset"
                );
            }
        }
        Ok(deduped)
    }

    /// Query by entity with deduplication and confidence decay, **without**
    /// touching `recalled_at`. Use for recall paths that inspect many
    /// candidates but only act on a few.
    pub fn query_deduped_untouched(&self, entity: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        let h_mems = self
            .h_mem_store
            .query_by_entity(&hkask_storage::EntityRef::from(entity))?;
        let decayed: Vec<HMem> = h_mems
            .into_iter()
            .map(|mut t| {
                let days_since = crate::bayesian::days_since(t.recalled_at);
                let original_confidence = t.confidence;
                t.confidence = t.confidence.memory_decay(days_since, self.memory_life_days);
                tracing::debug!(
                    target: "reg.memory.decay",
                    entity = %t.entity,
                    attribute = %t.attribute,
                    original_confidence = %original_confidence,
                    decayed_confidence = %t.confidence,
                    days_since_recall = days_since,
                    memory_life_days = self.memory_life_days,
                    "Confidence decayed (Wozniak-Gorzelanczyk forgetting curve)"
                );
                t
            })
            .collect();
        Ok(crate::recall_dedup::dedup_h_mems(decayed))
    }

    /// The shared recall pipeline: decay each h_mem's confidence by its
    /// recall age, order newest-first, and deduplicate — the tail of every
    /// deduped query.
    fn decay_sort_dedup(&self, h_mems: Vec<HMem>) -> Vec<HMem> {
        let mut filtered: Vec<HMem> = h_mems
            .into_iter()
            .map(|mut t| {
                let days_since = crate::bayesian::days_since(t.recalled_at);
                t.confidence = t.confidence.memory_decay(days_since, self.memory_life_days);
                t
            })
            .collect();
        filtered.sort_by_key(|b| std::cmp::Reverse(b.observed_at));
        crate::recall_dedup::dedup_h_mems(filtered)
    }

    /// Query by entity prefix, perspective-free. Shared h_mems carry no
    /// perspective, so keyword recall over the shared thread
    /// prefix must not scope by one. Without touching `recalled_at`; caps
    /// rows via SQL LIMIT.
    pub fn query_deduped_untouched_by_prefix(
        &self,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        let h_mems = self.h_mem_store.query_by_entity_prefix(prefix, limit)?;
        Ok(self.decay_sort_dedup(h_mems))
    }

    /// Touch `recalled_at` on a single h_mem, resetting its decay clock.
    pub fn touch_recall(&self, id: &hkask_storage::HMemId) -> Result<(), MemoryStoreError> {
        self.h_mem_store.touch_recall(id).map_err(Into::into)
    }

    /// Fetch a single h_mem by ID, without decay and without touching
    /// `recalled_at`. Deleted h_mems are absent — forgetting removes the
    /// row from the database (there is no "expired" state) — so this is
    /// the "does this citation exist" check `memory_insert` runs on its
    /// evidence, not a recall path.
    pub fn get_by_id(&self, id: &hkask_storage::HMemId) -> Result<Option<HMem>, MemoryStoreError> {
        self.h_mem_store.get_by_id(id).map_err(Into::into)
    }

    /// Every h_mem stored under exactly `entity`, newest first, without
    /// decay, dedup or a recall touch. An index lookup, where the prefix
    /// read below scans the table: maintenance passes that know the whole
    /// key (one thread's turns, one thread's watermark, one lesson key) use
    /// this, and it cannot return a sibling whose key merely starts the same.
    pub fn h_mems_by_entity(&self, entity: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_entity(&hkask_storage::EntityRef::from(entity))
            .map_err(Into::into)
    }

    /// Query all h_mems by entity prefix, without decay or dedup.
    /// Used by the purge tool to find all h_mems (assertions, QA pairs,
    /// and any other attributes) matching a corpus prefix for deletion.
    pub fn h_mems_by_entity_prefix(&self, prefix: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_entity_prefix(prefix, 100_000)
            .map_err(Into::into)
    }

    /// Load the newest lessons attributed to one source thread, untouched by
    /// decay and bounded for prompt construction.
    pub fn h_mems_by_source_thread(
        &self,
        source_thread: &str,
        limit: usize,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_source_thread(source_thread, limit)
            .map_err(Into::into)
    }

    /// Query h_mems by entity prefix observed at or after `since`, without
    /// decay or dedup. The curator's distillation pass uses this to find
    /// threads with un-distilled turns without loading the whole store.
    pub fn h_mems_by_prefix_since(
        &self,
        prefix: &str,
        since: chrono::DateTime<chrono::Utc>,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_entity_prefix_since(prefix, &since.to_rfc3339(), 100_000)
            .map_err(Into::into)
    }

    /// Query h_mems by entity prefix in `(valid_from, id)` keyset order,
    /// without decay or dedup. Maintenance scans page with this so a page
    /// boundary inside a run of equal timestamps resumes after the last row
    /// instead of skipping the rest of the tie.
    pub fn h_mems_by_prefix_keyset(
        &self,
        prefix: &str,
        after: Option<(&str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_entity_prefix_keyset(prefix, after, limit)
            .map_err(Into::into)
    }

    pub fn h_mems_by_observed_at_keyset_desc(
        &self,
        prefix: &str,
        after: Option<(&str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        self.h_mem_store
            .query_by_observed_at_keyset_desc(prefix, after, limit)
            .map_err(Into::into)
    }

    /// Query by attribute, applying confidence decay and resetting the recall
    /// clocks. Exports and candidate scans should use the untouched variant.
    pub fn query_by_attribute(&self, attribute: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        let decayed = self.query_by_attribute_untouched(attribute)?;
        for t in &decayed {
            if let Err(e) = self.h_mem_store.touch_recall(&t.id) {
                tracing::warn!(
                    target: "reg.memory.decay",
                    triple_id = %t.id,
                    error = %e,
                    "Failed to touch_recall h_mem (query_by_attribute) — decay clock not reset"
                );
            }
        }
        Ok(decayed)
    }

    /// Query by attribute with the same confidence decay as recall, without
    /// updating `recalled_at`. Dataset assembly is an export, not a recall.
    pub fn query_by_attribute_untouched(
        &self,
        attribute: &str,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        let h_mems = self.h_mem_store.query_by_attribute(attribute)?;
        Ok(h_mems
            .into_iter()
            .map(|mut t| {
                let days_since = crate::bayesian::days_since(t.recalled_at);
                t.confidence = t.confidence.memory_decay(days_since, self.memory_life_days);
                t
            })
            .collect())
    }

    // ── Ontology recall (P5.4 dual-axis anchoring) ───────────────────────
    //
    // These are what make the ontology blob load-bearing rather than
    // decorative: an h_mem's dual-axis anchoring is a query axis, not just
    // metadata. All four apply decay without touching `recalled_at` — an
    // ontology sweep inspects many h_mems and should not reset their decay
    // clocks wholesale (the same write-storm reasoning as
    // `query_deduped_untouched`).

    /// Recall by Dublin Core type (`dc_type`) — the state-axis type query.
    pub fn query_by_dc_type(&self, dc_type: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        Ok(self.decayed(self.h_mem_store.query_by_dc_type(dc_type)?))
    }

    /// Recall by Dublin Core subject substring — the state-axis topic query.
    pub fn query_by_dc_subject(&self, subject: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        Ok(self.decayed(self.h_mem_store.query_by_dc_subject(subject)?))
    }

    /// Recall every step of a PKO procedure — the process-axis query.
    pub fn query_by_pko_procedure(&self, procedure: &str) -> Result<Vec<HMem>, MemoryStoreError> {
        Ok(self.decayed(self.h_mem_store.query_by_pko_procedure(procedure)?))
    }

    /// Recall h_mems tagged by an open-world ontology namespace (`golem`,
    /// `omc`, …) — the domain-supplement query.
    pub fn query_by_ontology_namespace(
        &self,
        namespace: &str,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        Ok(self.decayed(self.h_mem_store.query_by_ontology_namespace(namespace)?))
    }

    /// Apply the Wozniak-Gorzelanczyk forgetting curve to a recalled batch
    /// without touching `recalled_at`.
    fn decayed(&self, h_mems: Vec<HMem>) -> Vec<HMem> {
        h_mems
            .into_iter()
            .map(|mut t| {
                let days_since = crate::bayesian::days_since(t.recalled_at);
                t.confidence = t.confidence.memory_decay(days_since, self.memory_life_days);
                t
            })
            .collect()
    }

    // ── Embedding operations ────────────────────────────────────────

    pub fn store_embedding(
        &self,
        entity_ref: &str,
        vector: &[f32],
        model: &str,
        passage_text: Option<&str>,
    ) -> Result<String, MemoryStoreError> {
        Ok(self.embedding.store(
            &hkask_storage::EntityRef::from(entity_ref),
            vector,
            model,
            passage_text,
        )?)
    }

    /// Return whether one entity already has an embedding for exact passage text.
    pub fn has_embedding_for_passage(
        &self,
        entity_ref: &str,
        passage_text: &str,
    ) -> Result<bool, MemoryStoreError> {
        Ok(self
            .embedding
            .contains_entity_passage(&hkask_storage::EntityRef::from(entity_ref), passage_text)?)
    }

    /// Check exact-passage semantic eligibility for a resolved active producer.
    /// Unlike the model-agnostic existence check, this also requires the vector
    /// index row, producer model and freshly generated vector to match. An
    /// alias can retarget even when echoed as actual: stale vectors must be
    /// repaired, not re-labelled.
    pub fn has_embedding_for_passage_with_model(
        &self,
        entity_ref: &str,
        passage_text: &str,
        producer_model: &str,
        fresh_vector: &[f32],
    ) -> Result<bool, MemoryStoreError> {
        Ok(self.embedding.contains_entity_passage_with_model(
            &hkask_storage::EntityRef::from(entity_ref),
            passage_text,
            producer_model,
            fresh_vector,
        )?)
    }

    /// Delete the exact embedding row for one (entity_ref, passage) pair,
    /// preserving sibling passages under the same entity_ref — the surgical
    /// delete the model-mismatch re-embed uses to retire a stale-model row
    /// before storing its replacement. Returns how many rows were deleted.
    pub fn delete_embedding_by_entity_ref_and_passage(
        &self,
        entity_ref: &str,
        passage_text: &str,
    ) -> Result<usize, MemoryStoreError> {
        Ok(self.embedding.delete_by_entity_ref_and_passages(
            &hkask_storage::EntityRef::from(entity_ref),
            &[passage_text.to_string()],
        )?)
    }

    /// KNN search gated on model identity: rows whose recorded model matches
    /// neither the query's requested model nor its provider-confirmed actual
    /// model are excluded and counted in the outcome — an embedding-model
    /// change degrades loudly (filtered + surfaced), never silently poisons
    /// cosine rankings with cross-model distances.
    pub fn search_similar(
        &self,
        query_vector: &[f32],
        limit: usize,
        query_model: &str,
        query_actual_model: Option<&str>,
    ) -> Result<SearchOutcome, MemoryStoreError> {
        Ok(self
            .embedding
            .search(query_vector, limit, query_model, query_actual_model)?)
    }

    pub fn embedding_count(&self) -> Result<usize, MemoryStoreError> {
        Ok(self.embedding.count()?)
    }

    pub fn embeddings_by_prefix(
        &self,
        prefix: &str,
    ) -> Result<Vec<(String, Vec<f32>)>, MemoryStoreError> {
        Ok(self.embedding.get_all_by_prefix(prefix)?)
    }

    pub fn embedding_models_for_refs(
        &self,
        entity_refs: &[String],
    ) -> Result<Vec<(String, String)>, MemoryStoreError> {
        Ok(self.embedding.models_for_entity_refs(entity_refs)?)
    }

    /// Load all embeddings with passage text and model for in-memory index
    /// hydration. Returns `(entity_ref, vector, passage_text, model)` for
    /// every stored embedding — the model rides along so the corpus index's
    /// model gate can see each row's recorded identity.
    pub fn all_embeddings_with_text(
        &self,
    ) -> Result<Vec<(String, Vec<f32>, Option<String>, String)>, MemoryStoreError> {
        Ok(self.embedding.all_with_text()?)
    }

    /// Compute the centroid (mean embedding) over a prefix-scoped
    /// embedding set.
    ///
    /// Only refs under `prefix` count; `exclude_ref`, derived `:centroid`
    /// refs and `:rule:` refs are excluded so stored author/dimension
    /// centroids never feed back into the passage mean. When
    /// `store_as` is provided with a `model` name, the centroid is stored
    /// as an embedding under that ref — e.g. `style:{author}:centroid`,
    /// the entity ref `corpus_compose` reads for centroid validation.
    /// `dim` must match the store's configured dimension (the store step
    /// validates it).
    pub fn compute_centroid(
        &self,
        prefix: &str,
        exclude_ref: &str,
        dim: usize,
        store_as: Option<&str>,
        model: Option<&str>,
    ) -> Result<CentroidResult, MemoryStoreError> {
        let matching: Vec<(String, Vec<f32>)> = self
            .embedding
            .get_all_by_prefix(prefix)?
            .into_iter()
            .filter(|(entity_ref, _)| {
                entity_ref != exclude_ref && hkask_types::corpus::is_corpus_passage_ref(entity_ref)
            })
            .collect();
        self.centroid_from_embeddings(&matching, prefix, dim, store_as, model)
    }

    /// Compute a centroid from existing embeddings named by explicit entity refs.
    ///
    /// expect: "I can select passages without copying embeddings or weighting duplicate refs twice." [P3]
    /// pre: every distinct eligible ref exists; dim matches the stored vectors
    /// post: averages each eligible ref once; missing refs fail before any write
    /// Uses the same exclusions as `compute_centroid`; no prefix is imposed.
    pub fn compute_centroid_for_refs(
        &self,
        entity_refs: &[String],
        exclude_ref: &str,
        dim: usize,
        store_as: Option<&str>,
        model: Option<&str>,
    ) -> Result<CentroidResult, MemoryStoreError> {
        let mut seen = std::collections::HashSet::new();
        let mut matching = Vec::new();
        for entity_ref in entity_refs {
            if entity_ref != exclude_ref
                && hkask_types::corpus::is_corpus_passage_ref(entity_ref)
                && seen.insert(entity_ref)
            {
                let embedding = self
                    .embedding
                    .get(&hkask_storage::EntityRef::from(entity_ref))?;
                matching.push((entity_ref.clone(), embedding.vector));
            }
        }
        self.centroid_from_embeddings(&matching, "explicit entity refs", dim, store_as, model)
    }

    fn centroid_from_embeddings(
        &self,
        matching: &[(String, Vec<f32>)],
        selection: &str,
        dim: usize,
        store_as: Option<&str>,
        model: Option<&str>,
    ) -> Result<CentroidResult, MemoryStoreError> {
        if matching.is_empty() {
            return Err(MemoryStoreError::NoEmbeddingsForCentroid(
                selection.to_string(),
            ));
        }

        let mut centroid = vec![0.0f32; dim];
        for (_, vector) in matching {
            if vector.len() != dim {
                return Err(EmbeddingError::DimensionMismatch {
                    expected: dim,
                    actual: vector.len(),
                }
                .into());
            }
            for (sum, value) in centroid.iter_mut().zip(vector) {
                *sum += value;
            }
        }

        let count = matching.len();
        let n = count as f32;
        for v in centroid.iter_mut() {
            *v /= n;
        }

        let stored = if let Some(ref_to_store) = store_as {
            match model {
                Some(m) => {
                    // A centroid has one current value, unlike multi-passage entities.
                    self.embedding.replace(
                        &hkask_storage::EntityRef::from(ref_to_store),
                        &centroid,
                        m,
                        None,
                    )?;
                    true
                }
                None => false,
            }
        } else {
            false
        };

        Ok(CentroidResult {
            centroid,
            passage_count: count,
            stored,
        })
    }

    pub fn purge_by_prefix(&self, prefix: &str) -> Result<usize, MemoryStoreError> {
        let to_delete = self.embedding.query_by_prefix(prefix)?;
        let mut count = 0;
        for entity_ref in &to_delete {
            match self
                .embedding
                .delete(&hkask_storage::EntityRef::from(entity_ref))
            {
                Ok(()) => count += 1,
                Err(e) => tracing::warn!(
                    target: "hkask.memory",
                    error = %e,
                    entity_ref = %entity_ref,
                    "Failed to delete embedding during purge_by_prefix"
                ),
            }
        }
        Ok(count)
    }

    // ── Consolidation helpers ─────────────────────────────────────────────

    pub fn set_observed_confidence(
        &self,
        id: &hkask_storage::HMemId,
        previous: Confidence,
        next: Confidence,
    ) -> Result<bool, MemoryStoreError> {
        Ok(self
            .h_mem_store
            .set_observed_confidence(id, previous, next)?)
    }

    /// Replace raw EAV/control state atomically, without maintaining an embedding.
    /// Knowledge revisions use `prepare_semantic_revision` instead.
    /// Deletes the prior row rather than retaining a superseded version.
    pub fn update_confidence(
        &self,
        existing_id: &hkask_storage::HMemId,
        current_value: serde_json::Value,
        new_confidence: Confidence,
    ) -> Result<(), MemoryStoreError> {
        self.h_mem_store
            .update(existing_id, current_value, new_confidence)?;
        tracing::debug!(
            target: "reg.consolidation",
            triple_id = %existing_id.as_uuid(),
            new_confidence = %new_confidence,
            "h_mem confidence updated via Bayesian combination"
        );
        Ok(())
    }

    /// Delete every h_mem under an entity prefix, in one statement,
    /// then remove the emptied entities' embeddings. Returns the number of
    /// h_mems deleted. The forgetting pass
    /// uses this to forget a distilled thread's shared-copy turns —
    /// forgotten rows are removed from the database (operator ruling
    /// 2026-09-04: there is no "expired" state).
    pub fn delete_h_mems_by_entity_prefix(&self, prefix: &str) -> Result<usize, MemoryStoreError> {
        let (count, affected) = self
            .h_mem_store
            .delete_by_entity_prefix_with_entities(prefix)?;
        for entity in &affected {
            // Prefix deletion empties every affected entity — no single
            // deleted passage to clean; the emptied-entity branch handles
            // the full reference sweep.
            self.cleanup_orphaned_references_for_entity(entity, None);
        }
        if count > 0 {
            tracing::debug!(
                target: "hkask.memory",
                prefix,
                count,
                "h_mems deleted by entity prefix (forgotten)"
            );
        }
        Ok(count)
    }

    /// Delete every h_mem stored under exactly `entity`, in one statement,
    /// then remove the emptied entity's embeddings.
    /// Returns the number of h_mems deleted. The exact sibling of
    /// [`Self::delete_h_mems_by_entity_prefix`]: an entity whose key merely
    /// begins with `entity` is untouched, and the delete is an index lookup.
    pub fn delete_h_mems_by_entity(&self, entity: &str) -> Result<usize, MemoryStoreError> {
        let count = self
            .h_mem_store
            .driver()
            .execute(
                "DELETE FROM hmems WHERE entity = ?1",
                &[DbValue::Text(entity.to_string())],
            )
            .map_err(|e| MemoryStoreError::HMem(HMemError::from(e)))?;
        if count > 0 {
            self.cleanup_orphaned_references_for_entity(entity, None);
            tracing::debug!(
                target: "hkask.memory",
                entity,
                count,
                "h_mems deleted by exact entity (forgotten)"
            );
        }
        Ok(count)
    }

    /// Delete every embedding under an entity — vectors and metadata.
    /// The forgetting pass uses this so a forgotten thread's turn
    /// embeddings stop dominating semantic recall.
    pub fn delete_embeddings_by_entity(&self, entity_ref: &str) -> Result<usize, MemoryStoreError> {
        Ok(self
            .embedding
            .delete_all_by_entity_ref(&hkask_storage::EntityRef::from(entity_ref))?)
    }

    /// Delete the embedding rows of one entity whose passage text is in
    /// `passages`. The coverage-scoped forgetting pass uses this to remove
    /// only the embeddings of chunks a distillation watermark proves
    /// distilled, keeping newer chunks' embeddings recallable. Rows whose
    /// passage is not listed (including NULL-passage legacy rows) survive —
    /// the caller decides what is covered.
    pub fn delete_embeddings_by_entity_passages(
        &self,
        entity_ref: &str,
        passages: &[String],
    ) -> Result<usize, MemoryStoreError> {
        Ok(self.embedding.delete_by_entity_ref_and_passages(
            &hkask_storage::EntityRef::from(entity_ref),
            passages,
        )?)
    }

    /// Delete orphaned rows in both coupled stores: embeddings whose
    /// entity has no h_mem (the entity_ref join key is broken — KNN
    /// silently drops them, so they are dead weight and a false "memory
    /// exists" signal) and vector rows orphaned from their metadata rows.
    /// Deletion sites clean their own orphans (`delete_h_mem`, the prune
    /// valve, `delete_h_mems_by_entity_prefix`); this sweep is the
    /// belt-and-suspenders backstop that also catches rows predating the
    /// site-level cleanup (the 57 entity-ref orphans found by the
    /// 2026-09-09 therapy scan) and anything a failed site-level cleanup
    /// left behind. Returns the total number of rows removed.
    pub fn delete_orphaned_embeddings(&self) -> Result<usize, MemoryStoreError> {
        let driver = self.h_mem_store.driver();
        let mut deleted = driver
            .execute(
                "DELETE FROM embeddings WHERE entity_ref NOT IN (SELECT DISTINCT entity FROM hmems)",
                &[],
            )
            .map_err(|e| MemoryStoreError::HMem(HMemError::from(e)))?;
        deleted += self.embedding.delete_orphaned_vectors()?;
        Ok(deleted)
    }

    // ── Budget / cleanup ──────────────────────────────────────────────────

    pub fn h_mem_count(&self) -> Result<usize, MemoryStoreError> {
        Ok(self.h_mem_store.count()?)
    }

    /// Side-effect-free readability probe for the health surfaces. See
    /// [`HMemStore::probe_writable`] for the write half.
    ///
    /// The unfiltered `h_mem_count()` can be served by a covering index and
    /// miss table-page damage that the regulation sensor's
    /// `WHERE confidence <= ?1` scan hits, so the probe covers that exact
    /// filtered read as well as the embedding table.
    #[must_use]
    pub fn probe_readable(&self) -> bool {
        self.h_mem_count().is_ok()
            && self.embedding_count().is_ok()
            && self.low_confidence_count(1.0).is_ok()
    }

    /// Side-effect-free writability probe for the health surface. See
    /// [`HMemStore::probe_writable`]: a rollback-only write transaction that
    /// exercises page allocation without leaving data behind.
    #[must_use]
    pub fn probe_writable(&self) -> bool {
        self.h_mem_store.probe_writable()
    }

    /// Side-effect-free structural-integrity probe for the health surface.
    /// See [`HMemStore::probe_structural_integrity`]: a throttled/cached
    /// read-only `PRAGMA quick_check(1)` that catches b-tree/page damage the
    /// count and write probes can miss.
    #[must_use]
    pub fn probe_structural_integrity(&self) -> bool {
        self.h_mem_store.probe_structural_integrity()
    }

    /// Count of h_mems with a live forgetting valve: conversation-turn storage
    /// (`curator:thread:`), handled by the distillation-gated turn pass.
    /// Goal acknowledgment no longer deletes records. The knowledge layer is
    /// deliberately excluded: it is additive-by-design (distillation
    /// appends candidate lessons and nothing deletes them; recall quality is
    /// protected by confidence decay, not deletion — operator ruling on
    /// algedonic card 33b0eebb, option (A), 2026-10-18). This is the count the
    /// regulation growth sensor (`TripleCount`) senses — the ceiling monitors
    /// a valve-stall signal on the tiers that CAN shed, not store size
    /// (option (B), making the system forget true lessons unused, was
    /// declined; option (C), a recall-visibility floor, is a recall-behavior
    /// change and would not stop the size alarm without (A)).
    ///
    /// Goal projections are excluded now that acknowledgment is a retained
    /// receipt rather than a forgetting valve. Canonical goals live separately.
    pub fn sheddable_h_mem_count(&self) -> Result<usize, MemoryStoreError> {
        let turns = self
            .h_mem_store
            .count_by_entity_prefix(TURN_STORAGE_PREFIX)?;
        Ok(turns)
    }

    /// Delete an h_mem and the references it orphans. When this was the
    /// entity's last row, the entity's embeddings go
    /// (the entity_ref is the join key between embeddings and h_mems —
    /// README: "One entity_ref string links each embedding vector to its
    /// relational h_mem row"). When the entity survives, the deleted row's
    /// own passage-scoped embedding goes — unless a surviving sibling shares
    /// the passage. The operator's 2026-09-09 ruling: deletions must clean up
    /// what they orphan — no orphan piles, no compatibility states; the
    /// 2026-10-01 consolidation meals showed the live-entity case the
    /// entity-scoped sweep cannot see.
    pub fn delete_h_mem(&self, id: &hkask_storage::HMemId) -> Result<(), MemoryStoreError> {
        let deleted = self.h_mem_store.get_by_id(id)?;
        self.h_mem_store.delete_by_id(id)?;
        let Some(deleted) = deleted else {
            return Ok(());
        };
        let passage = semantic_passage_for_h_mem(&deleted);
        self.cleanup_orphaned_references_for_entity(deleted.entity.as_str(), passage.as_deref());
        Ok(())
    }

    /// Delete `id` only if it is still present, reporting whether this call
    /// consumed it. A concurrent revision that already removed the row gets
    /// `false`, so the caller can refuse a second replacement instead of
    /// silently writing a duplicate.
    pub fn delete_h_mem_if_present(
        &self,
        id: &hkask_storage::HMemId,
    ) -> Result<bool, MemoryStoreError> {
        let Some(deleted) = self.h_mem_store.get_by_id(id)? else {
            return Ok(false);
        };
        let removed = self
            .h_mem_store
            .driver()
            .execute(
                "DELETE FROM hmems WHERE id = ?1",
                &[DbValue::Text(id.to_string())],
            )
            .map_err(|error| MemoryStoreError::HMem(HMemError::from(error)))?;
        if removed == 0 {
            return Ok(false);
        }
        let passage = semantic_passage_for_h_mem(&deleted);
        self.cleanup_orphaned_references_for_entity(deleted.entity.as_str(), passage.as_deref());
        Ok(true)
    }

    /// Remove the references a deletion orphans. When the entity emptied,
    /// all of its embeddings go. When the entity
    /// survives, only the deleted row's passage-scoped embedding goes — and
    /// only when no surviving sibling shares the passage. Failures are
    /// logged, not propagated: callers have already deleted the h_mems (the
    /// primary operation succeeded), and the periodic orphan sweep in
    /// [`Self::delete_orphaned_embeddings`] is the backstop that catches
    /// anything a failed cleanup leaves behind.
    fn cleanup_orphaned_references_for_entity(&self, entity: &str, deleted_passage: Option<&str>) {
        if self.embedding.uses_driver(self.h_mem_store.driver()) {
            self.cleanup_orphaned_references_atomic(entity, deleted_passage);
        } else {
            // Split database handles cannot share one transaction; keep the
            // best-effort path for that non-production configuration.
            self.cleanup_orphaned_references_split(entity, deleted_passage);
        }
    }

    /// Atomic orphan cleanup for the production shape where h_mems and
    /// embeddings share one driver. The surviving-reference check and the
    /// embedding/vector deletes run in one BEGIN IMMEDIATE
    /// transaction, so a concurrent `publish_h_mem` (also BEGIN IMMEDIATE)
    /// cannot commit between the check and the delete and lose its vector.
    fn cleanup_orphaned_references_atomic(&self, entity: &str, deleted_passage: Option<&str>) {
        self.cleanup_orphaned_references_atomic_inner(entity, deleted_passage, || {});
    }

    /// `after_check` is a test seam: it runs after the surviving-row read
    /// and before the deletes, still inside the IMMEDIATE transaction.
    fn cleanup_orphaned_references_atomic_inner(
        &self,
        entity: &str,
        deleted_passage: Option<&str>,
        after_check: impl Fn(),
    ) {
        let entity = entity.to_string();
        let deleted_passage = deleted_passage.map(str::to_string);
        let result = self.h_mem_store.driver().transaction(&mut |tx| {
            let rows = tx.query(
                "SELECT attribute, value, provenance FROM hmems WHERE entity = ?1",
                &[DbValue::Text(entity.clone())],
            )?;
            after_check();
            if rows.is_empty() {
                tx.execute(
                    "DELETE FROM vec_embeddings WHERE rowid IN \
                     (SELECT rowid FROM embeddings WHERE entity_ref = ?1)",
                    &[DbValue::Text(entity.clone())],
                )?;
                let deleted = tx.execute(
                    "DELETE FROM embeddings WHERE entity_ref = ?1",
                    &[DbValue::Text(entity.clone())],
                )?;
                if deleted > 0 {
                    tracing::debug!(
                        target: "hkask.memory",
                        entity = %entity,
                        count = deleted,
                        "Deleted orphaned embeddings of emptied entity"
                    );
                }
                return Ok(());
            }
            let Some(passage) = deleted_passage.as_deref() else {
                return Ok(());
            };
            let mut passage_shared = false;
            for row in &rows {
                let attribute = row.get(0)?.as_text()?;
                let value_text = row.get(1)?.as_text()?;
                let value: serde_json::Value =
                    serde_json::from_str(value_text).map_err(|error| {
                        hkask_types::DbError::Database(format!(
                            "invalid h_mem value JSON during orphan cleanup: {error}"
                        ))
                    })?;
                let provenance = hkask_storage::Provenance::parse_stored(row.get(2)?.as_text()?);
                if semantic_passage_for_value(&entity, attribute, &value, provenance).as_deref()
                    == Some(passage)
                {
                    passage_shared = true;
                    break;
                }
            }
            if passage_shared {
                return Ok(());
            }
            tx.execute(
                "DELETE FROM vec_embeddings WHERE rowid IN \
                 (SELECT rowid FROM embeddings WHERE entity_ref = ?1 AND passage_text = ?2)",
                &[
                    DbValue::Text(entity.clone()),
                    DbValue::Text(passage.to_string()),
                ],
            )?;
            tx.execute(
                "DELETE FROM embeddings WHERE entity_ref = ?1 AND passage_text = ?2",
                &[
                    DbValue::Text(entity.clone()),
                    DbValue::Text(passage.to_string()),
                ],
            )?;
            Ok(())
        });
        if let Err(error) = result {
            tracing::warn!(
                target: "hkask.memory",
                %error,
                entity,
                "Failed to clean orphaned references atomically — periodic sweep will retry"
            );
        }
    }

    /// Best-effort orphan cleanup for split h_mem/embedding drivers, which
    /// cannot share a transaction. Production uses the atomic path above.
    fn cleanup_orphaned_references_split(&self, entity: &str, deleted_passage: Option<&str>) {
        let remaining = match self
            .h_mem_store
            .query_by_entity(&hkask_storage::EntityRef::from(entity))
        {
            Ok(rows) => rows,
            Err(error) => {
                tracing::warn!(
                    target: "hkask.memory",
                    %error,
                    entity,
                    "Failed to check for orphaned references after deletion — periodic sweep will retry"
                );
                return;
            }
        };
        if remaining.is_empty() {
            match self
                .embedding
                .delete_all_by_entity_ref(&hkask_storage::EntityRef::from(entity))
            {
                Ok(count) if count > 0 => tracing::debug!(
                    target: "hkask.memory",
                    entity,
                    count,
                    "Deleted orphaned embeddings of emptied entity"
                ),
                Ok(_) => {}
                Err(error) => tracing::warn!(
                    target: "hkask.memory",
                    %error,
                    entity,
                    "Failed to delete orphaned embeddings of emptied entity — periodic sweep will retry"
                ),
            }
            return;
        }
        let Some(deleted_passage) = deleted_passage else {
            return;
        };
        let passage_shared = remaining
            .iter()
            .any(|row| semantic_passage_for_h_mem(row).as_deref() == Some(deleted_passage));
        if passage_shared {
            return;
        }
        if let Err(error) = self.delete_embedding_by_entity_ref_and_passage(entity, deleted_passage)
        {
            tracing::warn!(
                target: "hkask.memory",
                %error,
                entity,
                "Failed to delete the deleted row's passage embedding — periodic sweep will retry"
            );
        }
    }

    pub fn low_confidence_count(&self, threshold: f64) -> Result<usize, MemoryStoreError> {
        Ok(self.h_mem_store.count_below_confidence(threshold)?)
    }

    pub(crate) fn low_confidence_h_mems_keyset(
        &self,
        threshold: f64,
        after: Option<(f64, &str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, MemoryStoreError> {
        Ok(self
            .h_mem_store
            .query_below_confidence_keyset(threshold, after, limit)?)
    }
}

#[cfg(test)]
mod tests;
