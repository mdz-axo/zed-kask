//! Curator sovereign-store adapter for `kask_bridge` — delegates SQLCipher
//! store opening, path resolution, and throttled self-healing to `hkask_memory`.

use std::sync::{Arc, Mutex};

use hkask_memory::{
    CuratorOpenConfig, CuratorOpenFailure, CuratorStoreSet, MemoryConsolidator, MemoryStore,
    SelfHealingStore, open_curator_store_set,
};
use hkask_types::event::{CyclePhase, RegulationRecord, RegulationSink, Span, SpanNamespace};
use hkask_types::{InfrastructureError, WebID};

pub(crate) use hkask_memory::{
    resolve_curator_db_path as curator_db_path,
    resolve_curator_private_db_path as curator_private_db_path,
};

/// The curator archive handle, shared with recorders wired before it opens.
pub type CuratorRegulationArchive = Arc<hkask_storage::RegulationArchive>;

/// Shared handle over the curator's sovereign store set.
///
/// Clones share one self-healing state: the memory port's store and the
/// regulation archive are the same opened store set, and a credential-
/// recovery reopen updates both at once. There is no second store-set object
/// over the same pool.
#[derive(Clone)]
pub struct CuratorStoreHandle {
    inner: Arc<CuratorStore>,
}

impl CuratorStoreHandle {
    /// Open the curator's sovereign store through the composition root's
    /// shared pool.
    #[must_use]
    pub fn open(
        passphrase: &str,
        embedding_dim: usize,
        memory_life_days: f64,
        registry: hkask_storage::DatabaseRegistry,
    ) -> Self {
        Self {
            inner: Arc::new(CuratorStore::new(
                curator_db_path(),
                passphrase,
                embedding_dim,
                memory_life_days,
                registry,
            )),
        }
    }

    /// The durable regulation archive from the same store set memory uses.
    #[must_use]
    pub fn regulation_archive(&self) -> Option<CuratorRegulationArchive> {
        self.inner.regulation_archive()
    }

    /// Reopen the shared store with a reprovisioned passphrase when it is
    /// down or the credential changed. A healthy store on the same
    /// passphrase is left alone.
    pub fn ensure_open_with_passphrase(&self, passphrase: &str) {
        self.inner.reopen_with_passphrase(passphrase);
    }

    pub(crate) fn into_inner(self) -> Arc<CuratorStore> {
        self.inner
    }
}

/// Persist one operator-feedback observation before its recording surface
/// reports success.
pub fn persist_operator_feedback(
    archive: &hkask_storage::RegulationArchive,
    skill_id: &str,
    payload: serde_json::Value,
) -> Result<(), InfrastructureError> {
    persist_skill_span(
        archive,
        skill_id,
        hkask_regulation::SkillPhase::OperatorFeedback,
        payload,
    )
}

/// Persist one skill activation outcome (`reg.skill.<id>.outcome`).
pub fn persist_skill_outcome(
    archive: &hkask_storage::RegulationArchive,
    skill_id: &str,
    payload: serde_json::Value,
) -> Result<(), InfrastructureError> {
    persist_skill_span(
        archive,
        skill_id,
        hkask_regulation::SkillPhase::Outcome,
        payload,
    )
}

/// Persist one tool failure that occurred while a skill was active
/// (`reg.skill.<id>.tool_failure`).
pub fn persist_skill_tool_failure(
    archive: &hkask_storage::RegulationArchive,
    skill_id: &str,
    payload: serde_json::Value,
) -> Result<(), InfrastructureError> {
    persist_skill_span(
        archive,
        skill_id,
        hkask_regulation::SkillPhase::ToolFailure,
        payload,
    )
}

fn persist_skill_span(
    archive: &hkask_storage::RegulationArchive,
    skill_id: &str,
    phase: hkask_regulation::SkillPhase,
    payload: serde_json::Value,
) -> Result<(), InfrastructureError> {
    if skill_id.trim().is_empty() {
        return Err(InfrastructureError::Serialization(format!(
            "skill {} skill_id must not be empty",
            phase.as_str()
        )));
    }
    let namespace = SpanNamespace::new("reg.skill").ok_or_else(|| {
        InfrastructureError::Serialization("reg.skill namespace is not registered".to_string())
    })?;
    let event = RegulationRecord::new(
        WebID::from_persona(b"curator"),
        Span::new(namespace, &format!("{skill_id}.{}", phase.as_str())),
        CyclePhase::Sense,
        payload,
        0,
    );
    archive.persist(&event)
}

/// Load the durable operator-feedback history in chronological order.
pub(crate) fn load_operator_feedback(
    archive: &hkask_storage::RegulationArchive,
) -> Result<Vec<(String, serde_json::Value)>, InfrastructureError> {
    let mut feedback = Vec::new();
    for event in archive.query_operator_feedback()? {
        let Some(skill_id) = event
            .span
            .path
            .strip_prefix("reg.skill.")
            .and_then(|path| path.strip_suffix(".operator_feedback"))
            .filter(|skill_id| !skill_id.is_empty())
        else {
            tracing::warn!(
                target: "reg.storage",
                span_path = %event.span.path,
                "Ignoring malformed durable operator-feedback span path"
            );
            continue;
        };
        feedback.push((skill_id.to_string(), event.observation));
    }
    Ok(feedback)
}

/// Rebuild the bounded RegulationLedger working view from durable feedback.
pub async fn hydrate_operator_feedback(
    archive: &hkask_storage::RegulationArchive,
    ledger: &hkask_regulation::RegulationLedger,
) -> Result<usize, InfrastructureError> {
    let mut restored = 0usize;
    for (skill_id, payload) in load_operator_feedback(archive)? {
        if hkask_regulation::OperatorFeedbackObservation::from_payload(&payload).is_none() {
            tracing::warn!(
                target: "reg.storage",
                skill_id = %skill_id,
                "Ignoring malformed durable operator-feedback payload"
            );
            continue;
        }
        ledger
            .record_skill_span(
                &skill_id,
                hkask_regulation::SkillPhase::OperatorFeedback,
                payload,
            )
            .await;
        restored += 1;
    }
    Ok(restored)
}

/// Bridge-side handle over a sovereign Curator store (`curator.db` or
/// `curator-private.db`), backed by `hkask_memory::SelfHealingStore`.
pub(crate) struct CuratorStore {
    healing: SelfHealingStore<CuratorStoreSet, String>,
    embedding_dim: usize,
    db_path: String,
    memory_life_days: f64,
    registry: hkask_storage::DatabaseRegistry,
    /// Latest credential. Credential recovery updates this slot so the
    /// self-heal closure and the explicit reopen use the same passphrase.
    passphrase: Arc<Mutex<String>>,
}

impl CuratorStore {
    pub(crate) fn new(
        db_path: String,
        passphrase: &str,
        embedding_dim: usize,
        memory_life_days: f64,
        registry: hkask_storage::DatabaseRegistry,
    ) -> Self {
        let passphrase = Arc::new(Mutex::new(passphrase.to_string()));
        let (initial, outage) = open_curator_store_with_reason(
            &db_path,
            &passphrase.lock().expect("passphrase slot"),
            embedding_dim,
            memory_life_days,
            &registry,
        );
        if initial.memory.is_none() {
            tracing::error!(
                target: "reg.memory",
                db_path = %db_path,
                "Curator memory store unavailable — the curator runs WITHOUT \
                 memory. Re-open will be retried with backoff on access; check \
                 the DB path above, SQLCipher locks, and HKASK_DB_PASSPHRASE."
            );
        }
        let reopen_path = db_path.clone();
        let reopen_passphrase = Arc::clone(&passphrase);
        let reopen_registry = registry.clone();
        let healing = SelfHealingStore::new(
            db_path.clone(),
            initial,
            outage,
            true,
            CuratorStoreSet::is_down,
            move || {
                let passphrase = reopen_passphrase
                    .lock()
                    .map(|guard| guard.clone())
                    .unwrap_or_default();
                open_curator_store_with_reason(
                    &reopen_path,
                    &passphrase,
                    embedding_dim,
                    memory_life_days,
                    &reopen_registry,
                )
            },
        );
        Self {
            healing,
            embedding_dim,
            db_path,
            memory_life_days,
            registry,
            passphrase,
        }
    }

    /// Reopen with a reprovisioned credential and update this shared state.
    ///
    /// A healthy store on the same passphrase is left alone: startup passes
    /// the same credential the handle was opened with, and must not pay a
    /// second KDF. Credential recovery passes a new one and replaces both
    /// memory and archive in the one state the memory port reads.
    fn reopen_with_passphrase(&self, passphrase: &str) {
        {
            let mut current = self
                .passphrase
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *current == passphrase && self.healing.is_available() {
                return;
            }
            *current = passphrase.to_string();
        }
        let (fresh, outage) = open_curator_store_with_reason(
            &self.db_path,
            passphrase,
            self.embedding_dim,
            self.memory_life_days,
            &self.registry,
        );
        self.healing.replace_state_and_outage(fresh, outage);
    }

    pub(crate) fn regulation_archive(&self) -> Option<CuratorRegulationArchive> {
        self.healing
            .read_state(|state| state.regulation_store.clone())
            .flatten()
    }

    #[cfg(test)]
    fn with_retry_interval(mut self, interval: std::time::Duration) -> Self {
        self.healing = self.healing.with_retry_interval(interval);
        self
    }

    pub(crate) fn embedding_dim(&self) -> usize {
        self.embedding_dim
    }

    #[cfg(test)]
    pub(crate) fn for_tests(store: Option<Arc<MemoryStore>>) -> Self {
        Self {
            healing: SelfHealingStore::disabled(
                CuratorStoreSet {
                    regulation_store: None,
                    memory: store,
                },
                CuratorStoreSet::is_down,
            ),
            embedding_dim: 1024,
            db_path: String::new(),
            memory_life_days: 0.0,
            registry: hkask_storage::DatabaseRegistry::new(),
            passphrase: Arc::new(Mutex::new(String::new())),
        }
    }

    #[cfg(test)]
    pub(crate) fn set_for_tests(&self, store: Option<Arc<MemoryStore>>) {
        let mut current = self.healing.get();
        current.memory = store;
        self.healing.replace_state(current);
    }

    pub(crate) fn availability(&self) -> bool {
        self.healing.is_available()
    }

    /// Side-effect-free readability probe for the health surface.
    ///
    /// `availability()` only proves the store handle is present. A store can
    /// open successfully and still fail every read (corruption, I/O error),
    /// so the health surface must exercise the database itself: cheap counts
    /// against both memory tables plus the confidence-filtered table scan
    /// used by the regulation sensor. The unfiltered `COUNT(*)` can be served
    /// by a covering index and miss table-page damage that the sensor's
    /// `WHERE confidence <= ?1` scan hits. Any failure reports unavailable.
    pub(crate) fn probe_readable(&self) -> bool {
        self.healing
            .read_state(|state| {
                state
                    .memory
                    .as_ref()
                    .is_some_and(|store| store.probe_readable())
            })
            .unwrap_or(false)
    }

    /// Side-effect-free writability probe for the health surface.
    ///
    /// Reads can keep working while the write path is broken (page-count
    /// mismatch, read-only file). This probe exercises a rollback-only
    /// write transaction so the status surface reflects both halves.
    pub(crate) fn probe_writable(&self) -> bool {
        self.healing
            .read_state(|state| {
                state
                    .memory
                    .as_ref()
                    .is_some_and(|store| store.probe_writable())
            })
            .unwrap_or(false)
    }

    /// Throttled/cached structural-integrity probe for the health surface.
    ///
    /// Reads can succeed, the rollback-only write can succeed, and the store
    /// can still contain damaged b-tree/ptrmap pages. This delegates to
    /// [`hkask_memory::MemoryStore::probe_structural_integrity`], which runs
    /// a read-only `PRAGMA quick_check(1)` at most once per interval.
    pub(crate) fn probe_structural_integrity(&self) -> bool {
        self.healing
            .read_state(|state| {
                state
                    .memory
                    .as_ref()
                    .is_some_and(|store| store.probe_structural_integrity())
            })
            .unwrap_or(false)
    }

    pub(crate) fn get(&self) -> Option<Arc<MemoryStore>> {
        self.healing.get().memory
    }

    pub(crate) fn outage_summary(&self) -> Option<String> {
        self.healing.outage()
    }
}

pub(crate) fn build_curator_consolidation(
    consolidation_cadence_secs: u64,
    store: &Option<Arc<MemoryStore>>,
) -> Option<Arc<MemoryConsolidator>> {
    if consolidation_cadence_secs == 0 {
        return None;
    }
    let Some(store) = store else {
        return None;
    };
    Some(Arc::new(MemoryConsolidator::new(Arc::clone(store))))
}

fn format_curator_open_failure(failure: CuratorOpenFailure) -> String {
    match failure {
        CuratorOpenFailure::MissingDbPath => "database path not resolved".to_string(),
        CuratorOpenFailure::MissingPassphrase => "HKASK_DB_PASSPHRASE not resolved".to_string(),
        CuratorOpenFailure::DatabaseOpen(err) => err.to_string(),
        CuratorOpenFailure::PartialInit(reason) => reason,
    }
}

fn open_curator_store_with_reason(
    db_path: &str,
    passphrase: &str,
    embedding_dim: usize,
    memory_life_days: f64,
    registry: &hkask_storage::DatabaseRegistry,
) -> (CuratorStoreSet, Option<String>) {
    let config = CuratorOpenConfig {
        embedding_dim,
        memory_life_days,
        allow_degraded_embeddings: false,
        journal_open_span: true,
    };
    let (stores, failure) =
        open_curator_store_set(registry, Some(db_path), Some(passphrase), config);
    if stores.memory.is_some() {
        tracing::info!(
            target: "reg.memory",
            db_path = %db_path,
            "Curator memory store opened"
        );
    }
    (stores, failure.map(format_curator_open_failure))
}

#[cfg(test)]
fn open_curator_store(
    db_path: &str,
    passphrase: &str,
    embedding_dim: usize,
    memory_life_days: f64,
) -> Option<Arc<MemoryStore>> {
    open_curator_store_with_reason(
        db_path,
        passphrase,
        embedding_dim,
        memory_life_days,
        &hkask_storage::DatabaseRegistry::new(),
    )
    .0
    .memory
}

#[cfg(test)]
mod tests {
    use super::*;

    /// expect: "The `kask.memory.memory_life_days` setting governs the bridge
    /// store's actual decay — not just the regulation sensor that reports it." [P1]
    #[test]
    fn open_curator_store_applies_configured_memory_life_days() {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("curator.db");
        let db_path = db_path.to_string_lossy().to_string();
        hkask_storage::open_database_with_registry(
            &hkask_storage::DatabaseRegistry::new(),
            &db_path,
            "test-passphrase",
        )
        .expect("create db");

        let store = open_curator_store(&db_path, "test-passphrase", 1024, 30.0).expect("store");
        assert_eq!(
            store.memory_life_days(),
            30.0,
            "the configured decay constant must reach the store that actually decays"
        );
    }

    /// The curator store opens one store set: memory and the regulation
    /// archive are both present from a single open, so the archive is not a
    /// second store-set object over the same pool.
    #[test]
    fn curator_store_holds_memory_and_archive_from_one_open() {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("curator.db");
        let db_path = db_path.to_string_lossy().to_string();

        let store = CuratorStore::new(
            db_path,
            "test-passphrase",
            1024,
            30.0,
            hkask_storage::DatabaseRegistry::new(),
        );
        assert!(store.get().is_some(), "memory half of the store set");
        assert!(
            store.regulation_archive().is_some(),
            "regulation half of the same store set"
        );
    }

    /// Credential recovery reopens the same shared handle: a store that
    /// failed to open with the old passphrase must recover both memory and
    /// the regulation archive through `ensure_open_with_passphrase`, so the
    /// memory port (holding a clone of the same handle) sees the repaired
    /// state without a second store-set object.
    #[test]
    fn credential_retry_reopens_memory_and_archive_on_the_shared_handle() {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("curator.db");
        let db_path = db_path.to_string_lossy().to_string();
        {
            let registry = hkask_storage::DatabaseRegistry::new();
            let db =
                hkask_storage::open_database_with_registry(&registry, &db_path, "test-passphrase")
                    .expect("create db");
            drop(db);
        }

        let store = CuratorStore::new(
            db_path,
            "wrong-passphrase",
            1024,
            30.0,
            hkask_storage::DatabaseRegistry::new(),
        );
        let handle = CuratorStoreHandle {
            inner: Arc::new(store),
        };
        let memory_port_clone = handle.clone();
        assert!(
            handle.regulation_archive().is_none(),
            "wrong passphrase opens neither half"
        );

        memory_port_clone.ensure_open_with_passphrase("test-passphrase");

        assert!(
            handle.regulation_archive().is_some(),
            "the archive half recovers on the shared handle"
        );
        assert!(
            handle.inner.get().is_some(),
            "the memory half recovers on the same handle the memory port holds"
        );
    }

    /// expect: "The store wired by `open_curator_store` journals
    /// `reg.memory.encode` spans through a ledger archive sharing the store's
    /// own driver — the open dedup must not silently drop the ledger." [P1, Pr1]
    #[test]
    fn store_ledger_shares_the_store_driver() -> anyhow::Result<()> {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("curator.db");
        let db_path = db_path.to_string_lossy().to_string();
        let registry = hkask_storage::DatabaseRegistry::new();
        hkask_storage::open_database_with_registry(&registry, &db_path, "test-passphrase")
            .expect("create db");

        let config = CuratorOpenConfig {
            embedding_dim: 1024,
            memory_life_days: 30.0,
            allow_degraded_embeddings: false,
            journal_open_span: true,
        };
        let (stores, failure) =
            open_curator_store_set(&registry, Some(&db_path), Some("test-passphrase"), config);
        assert!(failure.is_none(), "clean store set opens");
        let store = stores.memory.expect("memory store");
        let row = hkask_storage::HMem::new_fixture(
            "hang-audit:open-dedup",
            "finding",
            serde_json::json!("ledger pin"),
            hkask_types::WebID::from_persona(b"curator"),
        );
        store.store(row)?;

        let reader = stores
            .regulation_store
            .expect("the same store set owns the ledger archive");
        let since = chrono::Utc::now() - chrono::Duration::hours(1);
        let records = reader.query_records(since, Some("reg.memory.encode"), 10)?;
        assert!(
            !records.is_empty(),
            "the store's shared-driver ledger must journal reg.memory.encode spans"
        );

        let opens = reader.query_records(since, Some("reg.storage.open"), 10)?;
        assert!(
            opens
                .iter()
                .any(|record| record.span.path == "reg.storage.open.curator"),
            "the curator store's open cost must be journaled under reg.storage.open"
        );
        Ok(())
    }

    /// expect: `get()` re-opens the store once an initial open failure clears,
    /// while throttling immediate back-to-back retries under the default 5s backoff.
    #[test]
    fn get_heals_the_store_once_the_open_failure_clears() {
        let directory = tempfile::tempdir().expect("tempdir");
        let db_path = directory.path().join("curator.db");
        let db_path = db_path.to_string_lossy().to_string();
        std::fs::write(&db_path, b"not a database").expect("seed the corrupt db file");

        let store = CuratorStore::new(
            db_path.clone(),
            "test-passphrase",
            1024,
            30.0,
            hkask_storage::DatabaseRegistry::new(),
        )
        .with_retry_interval(std::time::Duration::ZERO);
        assert!(
            !store.availability(),
            "the corrupt file must fail the initial open"
        );
        assert!(
            store.get().is_none(),
            "the heal re-open must fail while the corrupt file occupies the path"
        );

        std::fs::remove_file(&db_path).expect("clear the corruption");
        let healed = store
            .get()
            .expect("get() must heal once the re-open can succeed");
        assert_eq!(
            healed.memory_life_days(),
            30.0,
            "the healed store carries the constructor's decay constant"
        );
        assert!(
            store.availability(),
            "availability() reflects the healed store"
        );
    }

    /// The gemba walk reads skill activation outcomes from the archive, so an
    /// outcome recorded in one session is still there after a restart.
    #[test]
    fn skill_outcome_survives_archive_restart() {
        let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
        let archive = hkask_storage::RegulationArchive::from_driver(driver.clone())
            .expect("regulation archive");
        persist_skill_outcome(
            &archive,
            "code-review",
            serde_json::json!({"success": true}),
        )
        .expect("outcome is durable");
        let restarted =
            hkask_storage::RegulationArchive::from_driver(driver).expect("reopened archive");
        let since = chrono::Utc::now() - chrono::Duration::hours(1);
        let events = restarted
            .query_records(since, Some("reg.skill.code-review.outcome"), 10)
            .expect("query skill outcome");
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].observation["success"], true);
    }

    /// Operator feedback recorded in one session is still there after a
    /// restart — the durable half of the D59 feedback history.
    #[test]
    fn operator_feedback_survives_archive_restart() {
        let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
        let archive = hkask_storage::RegulationArchive::from_driver(driver.clone())
            .expect("regulation archive");
        persist_operator_feedback(
            &archive,
            "code-review",
            serde_json::json!({"accepted": false, "note": "missed the point"}),
        )
        .expect("feedback is durable");
        let restarted =
            hkask_storage::RegulationArchive::from_driver(driver).expect("reopened archive");
        let feedback = load_operator_feedback(&restarted).expect("load operator feedback");
        assert_eq!(feedback.len(), 1);
        assert_eq!(feedback[0].0, "code-review");
        assert_eq!(feedback[0].1["accepted"], false);
        assert_eq!(feedback[0].1["note"], "missed the point");
    }
}
