//! Memory consolidator — confidence-based cleanup.
//!
//! Deletes h_mems at or below the supplied confidence floor.
//!
//! All h_mems are unified — the ontology blob carries dual-axis anchoring
//! (PKO process + DC state) but there is no type distinction.

use std::sync::Arc;

use crate::is_auto_prunable_entity;
use crate::memory_store::MemoryStore;
use hkask_types::{ConsolidationOutcome, WebID};

/// One page of the below-floor keyset scan. A sweep never loads the whole
/// candidate set.
const CONSOLIDATION_PAGE: usize = 500;

/// Memory consolidator — confidence-based cleanup.
///
/// Deletes auto-prunable h_mems at or below the supplied confidence floor.
/// Knowledge-layer rows are counted in `protected_count` and left for
/// operator-approved resolution: a model caller can lower their confidence,
/// so deleting them here would bypass the prune valve's boundary.
pub struct MemoryConsolidator {
    store: Arc<MemoryStore>,
    /// The (hmems high-water rowid, low-confidence count, confidence_floor bits)
    /// of the last fully successful sweep — the skip signal. `None` until the
    /// first successful pass (cold start always sweeps). Keying on the floor
    /// matters: a higher floor with no intervening writes is a different sweep
    /// and must not be skipped. The gate advances only after a sweep whose
    /// candidate query succeeded and whose deletes all succeeded; a failed
    /// sweep leaves it unarmed so the next tick retries. Cross-instance and
    /// cross-process sound by construction: the rowid lives in the DB file,
    /// so any writer's inserts move it — including the curator MCP child's,
    /// which an in-process counter would miss.
    last_sweep: std::sync::Mutex<Option<(i64, i64, u64)>>,
}

impl MemoryConsolidator {
    pub fn new(store: Arc<MemoryStore>) -> Self {
        Self {
            store,
            last_sweep: std::sync::Mutex::new(None),
        }
    }

    /// Delete h_mems at or below the confidence floor, counting failed
    /// deletions — skipped when nothing can have changed since the last
    /// pass (hang-audit Pr4 over F5: the observed passes deleted 0 rows on
    /// every tick, ~2s a sweep).
    pub fn consolidate(&self, perspective: &WebID, confidence_floor: f64) -> ConsolidationOutcome {
        // Gate on (hmems high-water rowid, low-confidence count, confidence_floor):
        // every insert moves the rowid and in-place confidence lowering moves
        // low_count, so an unchanged triple means no new deletion candidates
        // since the last successful pass — skip. A gate-read failure runs the
        // pass (fail-open). The gate is NOT armed here: it advances only after
        // a fully successful sweep, so a failed delete or candidate-read
        // error cannot leave the gate armed and skip the retry.
        let gate_key = match self.store.consolidation_watermark(confidence_floor) {
            Ok((max_rowid, low_count)) => {
                let key = (max_rowid, low_count, confidence_floor.to_bits());
                let skip = {
                    let last = self
                        .last_sweep
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    *last == Some(key)
                };
                if skip {
                    tracing::debug!(
                        target: "reg.consolidation",
                        confidence_floor,
                        "Consolidation skipped — no h_mem writes or floor change since the last successful pass"
                    );
                    return ConsolidationOutcome {
                        deleted_count: 0,
                        failed_count: 0,
                        skipped: true,
                        protected_count: 0,
                    };
                }
                Some(key)
            }
            Err(error) => {
                tracing::warn!(
                    target: "reg.consolidation",
                    %error,
                    "High-water rowid read failed — running the pass ungated"
                );
                None
            }
        };
        tracing::info!(
            target: "reg.consolidation",
            perspective = %perspective,
            confidence_floor,
            "Consolidation starting"
        );

        let mut deleted_count = 0usize;
        let mut failed_count = 0usize;
        let mut protected_count = 0usize;
        let mut sweep_complete = true;

        let mut cursor: Option<(f64, String, String)> = None;
        let mut pages = 0usize;
        loop {
            let candidates = match self.store.low_confidence_h_mems_keyset(
                confidence_floor,
                cursor.as_ref().map(|(confidence, valid_from, id)| {
                    (*confidence, valid_from.as_str(), id.as_str())
                }),
                CONSOLIDATION_PAGE,
            ) {
                Ok(candidates) => candidates,
                Err(error) => {
                    sweep_complete = false;
                    tracing::warn!(
                        target: "reg.consolidation",
                        %error,
                        "low_confidence_h_mems: signal stale, skipping cleanup"
                    );
                    break;
                }
            };
            if candidates.is_empty() {
                break;
            }
            pages += 1;
            let page_len = candidates.len();
            for h_mem in &candidates {
                // The prune valve's fail-closed boundary applies to the
                // automatic sweep too: a model caller can lower a
                // knowledge-layer row's confidence, so deleting it here
                // would bypass the operator-approval boundary.
                if !is_auto_prunable_entity(&h_mem.entity) {
                    protected_count += 1;
                    continue;
                }
                match self.store.delete_h_mem(&h_mem.id) {
                    Ok(()) => deleted_count += 1,
                    Err(e) => {
                        failed_count += 1;
                        sweep_complete = false;
                        tracing::warn!(
                            target: "reg.consolidation",
                            error = %e,
                            h_mem_id = ?h_mem.id,
                            "Failed to delete low-confidence h_mem during consolidation cleanup"
                        );
                    }
                }
            }
            if page_len < CONSOLIDATION_PAGE {
                break;
            }
            let last = candidates.last().expect("non-empty page");
            cursor = Some((
                last.confidence.value(),
                last.observed_at.to_rfc3339(),
                last.id.to_string(),
            ));
        }

        // Advance the gate only after a fully successful sweep. A failed
        // delete or candidate-read error leaves it unarmed so the next
        // tick retries instead of skipping until another write.
        {
            let mut last = self
                .last_sweep
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if !sweep_complete {
                *last = None;
            } else if let Some(key) = gate_key {
                *last = Some(key);
            }
        }

        tracing::info!(
            target: "reg.consolidation",
            deleted = deleted_count,
            failed = failed_count,
            protected = protected_count,
            pages,
            "Consolidation complete"
        );

        ConsolidationOutcome {
            deleted_count,
            failed_count,
            skipped: false,
            protected_count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_storage::{EmbeddingStore, HMem, HMemStore, SqliteDriver};
    use hkask_types::Confidence;

    /// Hang-audit Pr4 (F5): the no-op pass is skipped. Nothing written
    /// between passes is skipped — after the documented fail-open re-run
    /// that follows a pass which deleted the max row (the high-water rowid
    /// drops, so the gate re-arms once) — and a fresh below-floor write
    /// re-arms the next pass.
    #[test]
    fn consolidate_skips_when_nothing_landed_since_the_last_pass() {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim()).unwrap(),
        ));
        let perspective = WebID::from_persona(b"curator");
        let below_floor = HMem::new_fixture(
            "curator:thread:gate-skip-1",
            "finding",
            serde_json::json!("v"),
            perspective,
        )
        .with_confidence(Confidence::new(0.2));
        store.store(below_floor).unwrap();

        let consolidator = MemoryConsolidator::new(Arc::clone(&store));
        let first = consolidator.consolidate(&perspective, 0.5);
        assert_eq!(first.deleted_count, 1, "cold start always sweeps");
        assert!(!first.skipped);

        // The first pass deleted the max row, so the high-water rowid
        // DROPPED — the gate fails open and re-runs once (documented:
        // over-run, never under-run). It finds nothing and re-arms.
        let second = consolidator.consolidate(&perspective, 0.5);
        assert!(
            !second.skipped,
            "a lowered rowid re-runs the pass (fail-open)"
        );
        assert_eq!(second.deleted_count, 0);

        // Nothing has landed since: now the pass is skipped.
        let third = consolidator.consolidate(&perspective, 0.5);
        assert!(
            third.skipped,
            "no writes between passes — the pass is skipped"
        );
        assert_eq!(third.deleted_count, 0);

        let below_floor = HMem::new_fixture(
            "curator:thread:gate-skip-2",
            "finding",
            serde_json::json!("v"),
            perspective,
        )
        .with_confidence(Confidence::new(0.2));
        store.store(below_floor).unwrap();
        let fourth = consolidator.consolidate(&perspective, 0.5);
        assert!(!fourth.skipped, "a fresh write re-arms the pass");
        assert_eq!(fourth.deleted_count, 1);
    }

    /// The gate is cross-instance (and so cross-process) sound: the signal
    /// lives in the DB file, so a write landing through ANOTHER store over
    /// the same driver — the curator MCP child's shape — re-arms this
    /// consolidator's pass. The in-process-counter alternative was blind
    /// to exactly this.
    #[test]
    fn the_gate_sees_writes_through_another_store_over_the_same_db() {
        let driver = SqliteDriver::in_memory_driver();
        let store_a = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(Arc::clone(&driver), hkask_storage::embedding_dim())
                .unwrap(),
        ));
        let store_b = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim()).unwrap(),
        ));
        let perspective = WebID::from_persona(b"curator");
        let consolidator = MemoryConsolidator::new(store_b);

        // Cold sweep through B (empty store): runs, arms the gate.
        let first = consolidator.consolidate(&perspective, 0.5);
        assert!(!first.skipped);

        // A below-floor write lands through STORE A — another instance over
        // the same DB.
        let row = HMem::new_fixture(
            "curator:thread:gate-cross-1",
            "finding",
            serde_json::json!("v"),
            perspective,
        )
        .with_confidence(Confidence::new(0.2));
        store_a.store(row).unwrap();

        // B's next pass must NOT skip — the rowid moved under it, and B's
        // sweep deletes A's row.
        let second = consolidator.consolidate(&perspective, 0.5);
        assert!(!second.skipped, "another store's write re-arms the gate");
        assert_eq!(second.deleted_count, 1);
    }

    #[test]
    fn confidence_floor_is_inclusive_and_preserves_higher_confidence_rows() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        let mut deleted_ids = Vec::new();
        let mut survivor_ids = Vec::new();
        for (index, confidence) in [0.0, 0.25, 0.5, 0.500001, 0.9, 1.0].into_iter().enumerate() {
            let row = HMem::new_fixture(
                &format!("curator:thread:consolidation-boundary-{index}"),
                "finding",
                serde_json::json!("boundary finding"),
                perspective,
            )
            .with_confidence(Confidence::new(confidence));
            if confidence <= 0.5 {
                deleted_ids.push(row.id);
            } else {
                survivor_ids.push(row.id);
            }
            store.store(row)?;
        }
        let consolidator = MemoryConsolidator::new(Arc::clone(&store));
        let outcome = consolidator.consolidate(&perspective, 0.5);
        assert_eq!(outcome.deleted_count, 3);
        assert_eq!(outcome.failed_count, 0);
        for id in deleted_ids {
            assert!(store.get_by_id(&id)?.is_none());
        }
        for id in survivor_ids {
            assert!(store.get_by_id(&id)?.is_some());
        }
        assert_eq!(store.h_mem_count()?, 3);

        let repeated = consolidator.consolidate(&perspective, 0.5);
        assert_eq!(repeated.deleted_count, 0);
        assert_eq!(repeated.failed_count, 0);
        assert_eq!(store.h_mem_count()?, 3);
        Ok(())
    }

    #[test]
    fn knowledge_layer_rows_are_not_deleted_by_the_confidence_sweep() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        // A model caller can lower a knowledge-layer row's confidence through
        // memory_update / memory_resolve_contradiction. The automatic sweep
        // must not turn that into a deletion path around the operator-only
        // prune boundary.
        let protected = HMem::new_fixture(
            "curator-process:lesson",
            "finding",
            serde_json::json!("durable lesson"),
            perspective,
        )
        .with_confidence(Confidence::new(0.0));
        let protected_id = protected.id;
        let episodic = HMem::new_fixture(
            "curator:thread:episodic",
            "finding",
            serde_json::json!("episodic turn"),
            perspective,
        )
        .with_confidence(Confidence::new(0.0));
        let episodic_id = episodic.id;
        store.store(protected)?;
        store.store(episodic)?;

        let outcome = MemoryConsolidator::new(Arc::clone(&store)).consolidate(&perspective, 0.3);
        assert_eq!(
            outcome.deleted_count, 1,
            "only the episodic row is prunable"
        );
        assert!(store.get_by_id(&protected_id)?.is_some());
        assert!(store.get_by_id(&episodic_id)?.is_none());
        Ok(())
    }

    #[test]
    fn confidence_cleanup_removes_orphaned_references_and_preserves_live_ones() -> anyhow::Result<()>
    {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        let vector = vec![0.1; hkask_storage::embedding_dim()];
        let mut deleted_ids = Vec::new();
        let mut survivor_ids = Vec::new();
        for (entity, passage, confidence) in [
            (
                "curator:thread:consolidation-empty",
                "empty entity finding",
                0.25,
            ),
            (
                "curator:thread:consolidation-live",
                "low-confidence sibling",
                0.5,
            ),
            (
                "curator:thread:consolidation-live",
                "surviving sibling",
                0.9,
            ),
            ("curator:thread:consolidation-peer", "peer finding", 1.0),
        ] {
            let row = HMem::new_fixture(entity, passage, serde_json::json!(passage), perspective)
                .with_confidence(Confidence::new(confidence));
            if confidence <= 0.5 {
                deleted_ids.push(row.id);
            } else {
                survivor_ids.push(row.id);
            }
            store
                .prepare_semantic_write(row)?
                .publish(&vector, "test-model")?;
            assert!(store.has_embedding_for_passage(entity, passage)?);
        }
        assert_eq!(store.embedding_count()?, 4);

        let outcome = MemoryConsolidator::new(Arc::clone(&store)).consolidate(&perspective, 0.5);
        assert_eq!(outcome.deleted_count, 2);
        assert_eq!(outcome.failed_count, 0);
        for id in deleted_ids {
            assert!(store.get_by_id(&id)?.is_none());
        }
        for id in survivor_ids {
            assert!(store.get_by_id(&id)?.is_some());
        }
        assert_eq!(store.h_mem_count()?, 2);
        assert_eq!(store.embedding_count()?, 2);
        assert!(!store.has_embedding_for_passage(
            "curator:thread:consolidation-empty",
            "empty entity finding"
        )?);
        assert!(!store.has_embedding_for_passage(
            "curator:thread:consolidation-live",
            "low-confidence sibling"
        )?);
        assert!(
            store.has_embedding_for_passage(
                "curator:thread:consolidation-live",
                "surviving sibling"
            )?
        );
        assert!(
            store.has_embedding_for_passage("curator:thread:consolidation-peer", "peer finding")?
        );
        Ok(())
    }

    #[test]
    fn deletion_failure_is_counted_and_does_not_stop_confidence_cleanup() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(Arc::clone(&driver), hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        let mut deleted_ids = Vec::new();
        let mut retained_ids = Vec::new();
        for (entity, confidence) in [
            ("curator:thread:consolidation-before", 0.1),
            ("curator:thread:consolidation-blocked", 0.2),
            ("curator:thread:consolidation-after", 0.3),
            ("curator:thread:consolidation-survivor", 0.9),
        ] {
            let row = HMem::new_fixture(entity, "finding", serde_json::json!(entity), perspective)
                .with_confidence(Confidence::new(confidence));
            if entity == "curator:thread:consolidation-blocked" || confidence > 0.5 {
                retained_ids.push(row.id);
            } else {
                deleted_ids.push(row.id);
            }
            store.store(row)?;
        }
        driver
            .sqlite_pool()
            .expect("SQLite fixture pool")
            .get()?
            .execute_batch(
                "CREATE TRIGGER fail_consolidation_delete BEFORE DELETE ON hmems
             WHEN OLD.entity = 'curator:thread:consolidation-blocked'
             BEGIN SELECT RAISE(FAIL, 'forced consolidation deletion failure'); END;",
            )?;

        let outcome = MemoryConsolidator::new(Arc::clone(&store)).consolidate(&perspective, 0.5);
        assert_eq!(outcome.deleted_count, 2);
        assert_eq!(outcome.failed_count, 1);
        for id in deleted_ids {
            assert!(store.get_by_id(&id)?.is_none());
        }
        for id in retained_ids {
            assert!(store.get_by_id(&id)?.is_some());
        }
        assert_eq!(store.h_mem_count()?, 2);
        assert_eq!(store.low_confidence_count(0.5)?, 1);
        Ok(())
    }

    /// F045: a sweep with a failed delete must leave the gate unarmed, so
    /// the next tick retries the same candidates instead of skipping until
    /// another write lands.
    #[test]
    fn failed_sweep_leaves_gate_unarmed_and_retries() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(Arc::clone(&driver), hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        for (entity, confidence) in [
            ("curator:thread:consolidation-blocked", 0.2),
            ("curator:thread:consolidation-survivor", 0.9),
        ] {
            store.store(
                HMem::new_fixture(entity, "finding", serde_json::json!(entity), perspective)
                    .with_confidence(Confidence::new(confidence)),
            )?;
        }
        driver
            .sqlite_pool()
            .expect("SQLite fixture pool")
            .get()?
            .execute_batch(
                "CREATE TRIGGER fail_consolidation_delete BEFORE DELETE ON hmems
             WHEN OLD.entity = 'curator:thread:consolidation-blocked'
             BEGIN SELECT RAISE(FAIL, 'forced consolidation deletion failure'); END;",
            )?;

        let consolidator = MemoryConsolidator::new(Arc::clone(&store));
        let first = consolidator.consolidate(&perspective, 0.5);
        assert_eq!(first.failed_count, 1);
        assert!(!first.skipped);

        // No h_mem write occurs, so the high-water rowid is unchanged. The
        // failed sweep must not have armed the gate.
        driver
            .sqlite_pool()
            .expect("SQLite fixture pool")
            .get()?
            .execute_batch("DROP TRIGGER fail_consolidation_delete;")?;
        let second = consolidator.consolidate(&perspective, 0.5);
        assert!(
            !second.skipped,
            "a failed sweep must leave the gate unarmed so the retry runs"
        );
        assert_eq!(second.deleted_count, 1);
        assert_eq!(second.failed_count, 0);
        assert_eq!(store.low_confidence_count(0.5)?, 0);
        Ok(())
    }

    /// F045: the gate is keyed on the confidence floor too — a higher floor
    /// with no intervening writes is a different sweep and must not skip.
    #[test]
    fn changed_confidence_floor_re_runs_sweep() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        // Insert the lower-confidence row first so the surviving 0.8 row
        // holds the max rowid: the first sweep does not lower it, which
        // isolates the floor key as the reason the second pass must run.
        for (entity, confidence) in [
            ("curator:thread:consolidation-floor-low", 0.2),
            ("curator:thread:consolidation-floor-high", 0.8),
        ] {
            store.store(
                HMem::new_fixture(entity, "finding", serde_json::json!(entity), perspective)
                    .with_confidence(Confidence::new(confidence)),
            )?;
        }
        let consolidator = MemoryConsolidator::new(Arc::clone(&store));
        let first = consolidator.consolidate(&perspective, 0.5);
        assert_eq!(first.deleted_count, 1);
        assert!(!first.skipped);

        let second = consolidator.consolidate(&perspective, 0.9);
        assert!(
            !second.skipped,
            "a changed confidence floor must re-run the sweep"
        );
        assert_eq!(second.deleted_count, 1);
        assert_eq!(store.h_mem_count()?, 0);
        Ok(())
    }

    /// expect: the sweep pages through more than one keyset page, including
    /// a page boundary inside a run of equal `observed_at` values, without
    /// skipping or repeating rows.
    #[test]
    fn consolidate_pages_through_timestamp_ties() -> anyhow::Result<()> {
        let driver = SqliteDriver::in_memory_driver();
        let store = Arc::new(MemoryStore::new(
            HMemStore::from_driver(Arc::clone(&driver)),
            EmbeddingStore::from_driver(driver, hkask_storage::embedding_dim())?,
        ));
        let perspective = WebID::from_persona(b"curator");
        let observed_at = chrono::Utc::now();
        let count = CONSOLIDATION_PAGE * 2 + 7;
        for index in 0..count {
            let mut row = HMem::new_fixture(
                format!("curator:thread:consolidation-page:{index}"),
                "finding",
                serde_json::json!(index),
                perspective,
            )
            .with_confidence(Confidence::new(0.1));
            row.observed_at = observed_at;
            store.store(row)?;
        }

        let consolidator = MemoryConsolidator::new(Arc::clone(&store));
        let outcome = consolidator.consolidate(&perspective, 0.5);

        assert_eq!(outcome.deleted_count, count);
        assert_eq!(outcome.failed_count, 0);
        assert_eq!(store.h_mem_count()?, 0);
        Ok(())
    }
}
