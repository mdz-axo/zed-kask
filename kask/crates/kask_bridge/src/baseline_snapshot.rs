//! E4 baseline observation-window store (snapshots only).
//!
//! Durable SQLCipher sink for the inference snapshots the cybernetics loop
//! taps each sense cycle. This is the disjoint pre-shadow history the E4
//! seal packet's climatology Brier reference is computed from. It records
//! snapshots only: it does not enable the forecast sensor, score forecasts,
//! or set `ForecastBasis::calibrated`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Utc};
use hkask_regulation::{
    BaselineClimatology, BaselineSnapshotError, BaselineSnapshotSink, BaselineWindowSummary,
    DEFAULT_HORIZON_SECS, InferenceCircuitState, InferenceSnapshot,
};
use hkask_storage::database::driver::DatabaseDriver;
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_storage::database::value::DbValue;

/// Env override for the baseline snapshot DB, resolved like the other
/// managed DBs: absolute as-is, relative under the hKask data dir.
pub const BASELINE_SNAPSHOT_DB_ENV: &str = "HKASK_BASELINE_SNAPSHOT_DB";

/// Retention bound. At the ~10 s cybernetics cadence this is roughly 115
/// days; the summary reports the actual stored window, so eviction is never
/// silent. The seal packet records the window it used.
pub const DEFAULT_BASELINE_SNAPSHOT_ROWS: u64 = 1_000_000;

/// Resolve the baseline snapshot DB path: `HKASK_BASELINE_SNAPSHOT_DB` when
/// set non-blank, else `agents/curator/baseline-snapshots.db` under the
/// hKask data dir (databases are infrastructure and stay in the internal
/// data dir, not the user-facing artifacts dir).
#[must_use]
pub fn baseline_snapshot_db_path() -> PathBuf {
    let configured = std::env::var(BASELINE_SNAPSHOT_DB_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty());
    match configured {
        Some(raw) => {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                hkask_types::agent_paths::resolve_under_data_dir(&path)
            }
        }
        None => hkask_types::agent_paths::resolve_under_data_dir(
            &hkask_types::agent_paths::agent_dir("curator").join("baseline-snapshots.db"),
        ),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClimatologyCacheKey {
    horizon_secs: u64,
    snapshot_count: u64,
    min_id: Option<i64>,
    max_id: Option<i64>,
}

#[derive(Debug, Clone)]
struct CachedBaselineClimatology {
    key: ClimatologyCacheKey,
    climatology: BaselineClimatology,
}

/// SQLCipher-backed baseline snapshot store.
pub struct BaselineSnapshotStore {
    driver: Arc<dyn DatabaseDriver>,
    max_rows: u64,
    /// Exact memoization of the last computed climatology, keyed on
    /// `(horizon_secs, snapshot_count, min_id, max_id)` over the monotonic
    /// `AUTOINCREMENT` primary key and invalidated on `append`. Avoids
    /// full-table SQLCipher scans on repeated `curator_status` calls when no
    /// row has been inserted or evicted, with zero staleness.
    climatology_cache: RwLock<Option<CachedBaselineClimatology>>,
}

impl BaselineSnapshotStore {
    /// Open the managed baseline DB with the shared DB passphrase.
    pub fn open(
        registry: &hkask_storage::DatabaseRegistry,
        passphrase: &str,
    ) -> Result<Self, String> {
        Self::open_at(registry, &baseline_snapshot_db_path(), passphrase)
    }

    pub fn open_at(
        registry: &hkask_storage::DatabaseRegistry,
        path: &Path,
        passphrase: &str,
    ) -> Result<Self, String> {
        if path != Path::new(":memory:") {
            if let Some(parent) = path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
            {
                std::fs::create_dir_all(parent).map_err(|error| {
                    format!("baseline snapshot dir {}: {error}", parent.display())
                })?;
            }
        }
        let path_string = path.to_string_lossy().to_string();
        let db = hkask_storage::open_database_with_registry(registry, &path_string, passphrase)
            .map_err(|error| format!("baseline snapshot DB {path_string}: {error}"))?;
        let pool = db
            .sqlite_pool()
            .map_err(|error| format!("sqlite pool: {error}"))?;
        let driver: Arc<dyn DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, path_string.as_str()));
        let store = Self {
            driver,
            max_rows: DEFAULT_BASELINE_SNAPSHOT_ROWS,
            climatology_cache: RwLock::new(None),
        };
        store.initialize()?;
        Ok(store)
    }

    #[cfg(test)]
    pub(crate) fn with_driver(driver: Arc<dyn DatabaseDriver>, max_rows: u64) -> Self {
        let store = Self {
            driver,
            max_rows,
            climatology_cache: RwLock::new(None),
        };
        store.initialize().expect("baseline schema");
        store
    }

    fn initialize(&self) -> Result<(), String> {
        self.driver
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS baseline_snapshots (\
                     id INTEGER PRIMARY KEY AUTOINCREMENT,\
                     observed_at TEXT NOT NULL,\
                     in_flight INTEGER NOT NULL,\
                     max_concurrency INTEGER NOT NULL,\
                     recent_timeout_count INTEGER NOT NULL,\
                     circuit_state TEXT NOT NULL,\
                     recorded_at TEXT NOT NULL\
                 );\
                 CREATE INDEX IF NOT EXISTS idx_baseline_snapshots_observed_at \
                     ON baseline_snapshots(observed_at);",
            )
            .map_err(|error| format!("baseline snapshot schema: {error}"))
    }

    fn circuit_state_text(state: InferenceCircuitState) -> &'static str {
        match state {
            InferenceCircuitState::Closed => "closed",
            InferenceCircuitState::Open => "open",
            InferenceCircuitState::HalfOpen => "half_open",
        }
    }

    fn parse_circuit_state(text: &str) -> Result<InferenceCircuitState, BaselineSnapshotError> {
        match text {
            "closed" => Ok(InferenceCircuitState::Closed),
            "open" => Ok(InferenceCircuitState::Open),
            "half_open" => Ok(InferenceCircuitState::HalfOpen),
            other => Err(BaselineSnapshotError(format!(
                "unknown circuit_state {other:?}"
            ))),
        }
    }

    fn parse_time(text: &str) -> Result<DateTime<Utc>, BaselineSnapshotError> {
        DateTime::parse_from_rfc3339(text)
            .map(|parsed| parsed.with_timezone(&Utc))
            .map_err(|error| BaselineSnapshotError(format!("observed_at {text:?}: {error}")))
    }

    fn db_int(value: u64) -> Result<DbValue, BaselineSnapshotError> {
        i64::try_from(value)
            .map(DbValue::Integer)
            .map_err(|_| BaselineSnapshotError(format!("{value} exceeds the i64 column range")))
    }

    fn enforce_retention(&self) -> Result<(), BaselineSnapshotError> {
        let count = self
            .driver
            .query_optional("SELECT COUNT(*) FROM baseline_snapshots", &[])
            .map_err(|error| BaselineSnapshotError(error.to_string()))?
            .map(|row| row.get_int(0))
            .transpose()
            .map_err(|error| BaselineSnapshotError(error.to_string()))?
            .unwrap_or(0);
        let max_rows = i64::try_from(self.max_rows).unwrap_or(i64::MAX);
        let excess = count.saturating_sub(max_rows);
        if excess > 0 {
            self.driver
                .execute(
                    "DELETE FROM baseline_snapshots WHERE id IN (\
                         SELECT id FROM baseline_snapshots ORDER BY id ASC LIMIT ?1\
                     )",
                    &[DbValue::Integer(excess)],
                )
                .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        }
        Ok(())
    }
}

/// The status readback's source states: `pending`, a readable window
/// (rendered `empty` or `collecting`), or configured-but-unavailable with
/// its cause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaselineSummaryRead {
    Pending,
    Ready(BaselineWindowSummary),
    Unavailable(String),
}

/// The on-demand climatology read. Kept separate from the cheap summary so
/// routine session-state snapshots do not scan the full baseline table.
#[derive(Debug, Clone, PartialEq)]
pub enum BaselineClimatologyRead {
    Pending,
    Ready(BaselineClimatology),
    Unavailable(String),
}

#[derive(Clone, Default)]
enum BaselineSummaryState {
    #[default]
    Pending,
    Ready(Arc<BaselineSnapshotStore>),
    Unavailable(String),
}

/// Shared handoff from the editor's baseline-store opener to the Curator
/// status provider. The store is opened once; each read calls its summary on
/// that same instance, so the reported window stays current without a second
/// database open.
#[derive(Default)]
pub struct BaselineSummarySlot {
    state: RwLock<BaselineSummaryState>,
}

impl BaselineSummarySlot {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_store(&self, store: Arc<BaselineSnapshotStore>) {
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = BaselineSummaryState::Ready(store);
    }

    pub fn set_error(&self, error: impl Into<String>) {
        let mut state = self
            .state
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *state = BaselineSummaryState::Unavailable(error.into());
    }

    #[must_use]
    pub fn summary(&self) -> BaselineSummaryRead {
        match self.with_source(|store| BaselineSnapshotSink::summary(store)) {
            Ok(Some(summary)) => BaselineSummaryRead::Ready(summary),
            Ok(None) => BaselineSummaryRead::Pending,
            Err(error) => BaselineSummaryRead::Unavailable(error),
        }
    }

    #[must_use]
    pub fn climatology(&self) -> BaselineClimatologyRead {
        match self.with_source(|store| store.climatology(DEFAULT_HORIZON_SECS)) {
            Ok(Some(climatology)) => BaselineClimatologyRead::Ready(climatology),
            Ok(None) => BaselineClimatologyRead::Pending,
            Err(error) => BaselineClimatologyRead::Unavailable(error),
        }
    }

    fn with_source<T>(
        &self,
        read: impl FnOnce(&BaselineSnapshotStore) -> Result<T, BaselineSnapshotError>,
    ) -> Result<Option<T>, String> {
        let state = self
            .state
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        match state {
            BaselineSummaryState::Pending => Ok(None),
            BaselineSummaryState::Unavailable(error) => Err(error),
            BaselineSummaryState::Ready(store) => read(store.as_ref())
                .map(Some)
                .map_err(|error| error.to_string()),
        }
    }
}

impl BaselineSnapshotStore {
    fn id_bounds(&self) -> Result<(u64, Option<i64>, Option<i64>), BaselineSnapshotError> {
        let row = self
            .driver
            .query_optional(
                "SELECT COUNT(*), MIN(id), MAX(id) FROM baseline_snapshots",
                &[],
            )
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        let Some(row) = row else {
            return Ok((0, None, None));
        };
        let count = row
            .get_int(0)
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        if count == 0 {
            return Ok((0, None, None));
        }
        let snapshot_count = u64::try_from(count)
            .map_err(|error| BaselineSnapshotError(format!("snapshot_count: {error}")))?;
        let min_id = row.get_int(1).ok();
        let max_id = row.get_int(2).ok();
        Ok((snapshot_count, min_id, max_id))
    }

    fn snapshots_with_id_bounds(
        &self,
    ) -> Result<(Vec<InferenceSnapshot>, u64, Option<i64>, Option<i64>), BaselineSnapshotError>
    {
        let rows = self
            .driver
            .query(
                "SELECT id, observed_at, in_flight, max_concurrency, recent_timeout_count, \
                        circuit_state \
                 FROM baseline_snapshots ORDER BY observed_at ASC, id ASC",
                &[],
            )
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        let mut min_id: Option<i64> = None;
        let mut max_id: Option<i64> = None;
        let mut snapshots = Vec::with_capacity(rows.len());
        for row in &rows {
            let text = |index| {
                row.get_str(index)
                    .map_err(|error| BaselineSnapshotError(error.to_string()))
            };
            let int = |index| {
                row.get_int(index)
                    .map_err(|error| BaselineSnapshotError(error.to_string()))
            };
            let id = int(0)?;
            min_id = Some(min_id.map_or(id, |current| current.min(id)));
            max_id = Some(max_id.map_or(id, |current| current.max(id)));
            snapshots.push(InferenceSnapshot {
                observed_at: Self::parse_time(text(1)?)?,
                in_flight: usize::try_from(int(2)?)
                    .map_err(|error| BaselineSnapshotError(format!("in_flight: {error}")))?,
                max_concurrency: usize::try_from(int(3)?)
                    .map_err(|error| BaselineSnapshotError(format!("max_concurrency: {error}")))?,
                recent_timeout_count: u64::try_from(int(4)?).map_err(|error| {
                    BaselineSnapshotError(format!("recent_timeout_count: {error}"))
                })?,
                circuit_state: Self::parse_circuit_state(text(5)?)?,
            });
        }
        let count = snapshots.len() as u64;
        Ok((snapshots, count, min_id, max_id))
    }

    /// Compute the provisional baseline climatology over the stored window.
    ///
    /// Reuses the cached result when `(horizon_secs, snapshot_count, min_id,
    /// max_id)` is unchanged so repeated status reads within the same
    /// observation tick avoid a full-table scan without introducing staleness.
    pub fn climatology(
        &self,
        horizon_secs: u64,
    ) -> Result<BaselineClimatology, BaselineSnapshotError> {
        let (snapshot_count, min_id, max_id) = self.id_bounds()?;
        let current_key = ClimatologyCacheKey {
            horizon_secs,
            snapshot_count,
            min_id,
            max_id,
        };
        {
            let cache = self
                .climatology_cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = cache.as_ref()
                && cached.key == current_key
            {
                return Ok(cached.climatology.clone());
            }
        }

        let (snapshots, computed_count, computed_min_id, computed_max_id) =
            self.snapshots_with_id_bounds()?;
        let computed_key = ClimatologyCacheKey {
            horizon_secs,
            snapshot_count: computed_count,
            min_id: computed_min_id,
            max_id: computed_max_id,
        };
        let climatology = hkask_regulation::baseline_climatology(&snapshots, horizon_secs);
        {
            let mut cache = self
                .climatology_cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            *cache = Some(CachedBaselineClimatology {
                key: computed_key,
                climatology: climatology.clone(),
            });
        }
        Ok(climatology)
    }
}

impl BaselineSnapshotSink for BaselineSnapshotStore {
    fn append(&self, snapshot: &InferenceSnapshot) -> Result<(), BaselineSnapshotError> {
        self.driver
            .execute(
                "INSERT INTO baseline_snapshots \
                 (observed_at, in_flight, max_concurrency, recent_timeout_count, \
                  circuit_state, recorded_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                &[
                    DbValue::Text(snapshot.observed_at.to_rfc3339()),
                    Self::db_int(
                        u64::try_from(snapshot.in_flight).map_err(|error| {
                            BaselineSnapshotError(format!("in_flight: {error}"))
                        })?,
                    )?,
                    Self::db_int(u64::try_from(snapshot.max_concurrency).map_err(|error| {
                        BaselineSnapshotError(format!("max_concurrency: {error}"))
                    })?)?,
                    Self::db_int(snapshot.recent_timeout_count)?,
                    DbValue::Text(Self::circuit_state_text(snapshot.circuit_state).to_string()),
                    DbValue::Text(Utc::now().to_rfc3339()),
                ],
            )
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        let result = self.enforce_retention();
        let mut cache = self
            .climatology_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = None;
        result
    }

    fn summary(&self) -> Result<BaselineWindowSummary, BaselineSnapshotError> {
        let row = self
            .driver
            .query_optional(
                "SELECT COUNT(*), MIN(observed_at), MAX(observed_at) FROM baseline_snapshots",
                &[],
            )
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        let Some(row) = row else {
            return Ok(BaselineWindowSummary {
                snapshot_count: 0,
                first_observed_at: None,
                last_observed_at: None,
            });
        };
        let count = row
            .get_int(0)
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        if count == 0 {
            return Ok(BaselineWindowSummary {
                snapshot_count: 0,
                first_observed_at: None,
                last_observed_at: None,
            });
        }
        let first = row.get_str(1).ok().map(Self::parse_time).transpose()?;
        let last = row.get_str(2).ok().map(Self::parse_time).transpose()?;
        Ok(BaselineWindowSummary {
            snapshot_count: u64::try_from(count)
                .map_err(|error| BaselineSnapshotError(format!("snapshot_count: {error}")))?,
            first_observed_at: first,
            last_observed_at: last,
        })
    }

    fn snapshots(&self) -> Result<Vec<InferenceSnapshot>, BaselineSnapshotError> {
        let rows = self
            .driver
            .query(
                "SELECT observed_at, in_flight, max_concurrency, recent_timeout_count, \
                        circuit_state \
                 FROM baseline_snapshots ORDER BY observed_at ASC, id ASC",
                &[],
            )
            .map_err(|error| BaselineSnapshotError(error.to_string()))?;
        rows.iter()
            .map(|row| {
                let text = |index| {
                    row.get_str(index)
                        .map_err(|error| BaselineSnapshotError(error.to_string()))
                };
                let int = |index| {
                    row.get_int(index)
                        .map_err(|error| BaselineSnapshotError(error.to_string()))
                };
                Ok(InferenceSnapshot {
                    observed_at: Self::parse_time(text(0)?)?,
                    in_flight: usize::try_from(int(1)?)
                        .map_err(|error| BaselineSnapshotError(format!("in_flight: {error}")))?,
                    max_concurrency: usize::try_from(int(2)?).map_err(|error| {
                        BaselineSnapshotError(format!("max_concurrency: {error}"))
                    })?,
                    recent_timeout_count: u64::try_from(int(3)?).map_err(|error| {
                        BaselineSnapshotError(format!("recent_timeout_count: {error}"))
                    })?,
                    circuit_state: Self::parse_circuit_state(text(4)?)?,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(second: i64, timeouts: u64, in_flight: usize) -> InferenceSnapshot {
        InferenceSnapshot {
            observed_at: DateTime::from_timestamp(second, 0)
                .expect("timestamp")
                .with_timezone(&Utc),
            in_flight,
            max_concurrency: 10,
            recent_timeout_count: timeouts,
            circuit_state: InferenceCircuitState::Closed,
        }
    }

    #[test]
    fn baseline_store_round_trips_snapshots_and_summary() {
        let store = BaselineSnapshotStore::with_driver(SqliteDriver::in_memory_driver(), 100);
        assert_eq!(store.summary().expect("empty").snapshot_count, 0);

        store.append(&snapshot(1, 0, 1)).expect("first");
        store.append(&snapshot(2, 1, 10)).expect("second");
        store.append(&snapshot(3, 1, 2)).expect("third");

        let summary = store.summary().expect("summary");
        assert_eq!(summary.snapshot_count, 3);
        assert_eq!(
            summary.first_observed_at,
            Some(snapshot(1, 0, 1).observed_at)
        );
        assert_eq!(
            summary.last_observed_at,
            Some(snapshot(3, 1, 2).observed_at)
        );

        let stored = store.snapshots().expect("snapshots");
        assert_eq!(stored.len(), 3);
        assert_eq!(stored[1].recent_timeout_count, 1);
        assert_eq!(stored[1].in_flight, 10);
        assert_eq!(stored[2].circuit_state, InferenceCircuitState::Closed);
    }

    #[test]
    fn baseline_store_evicts_oldest_beyond_the_cap() {
        let store = BaselineSnapshotStore::with_driver(SqliteDriver::in_memory_driver(), 2);
        for second in 1..=3 {
            store.append(&snapshot(second, 0, 1)).expect("append");
        }
        let stored = store.snapshots().expect("snapshots");
        assert_eq!(stored.len(), 2);
        assert_eq!(stored[0].observed_at, snapshot(2, 0, 1).observed_at);
        assert_eq!(stored[1].observed_at, snapshot(3, 0, 1).observed_at);
    }

    #[test]
    fn climatology_cache_hits_when_unchanged_and_invalidates_on_append_or_eviction() {
        use hkask_storage::database::driver::TransactionOps;
        use hkask_storage::database::types::DbError;
        use hkask_storage::database::value::DbRow;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CountingDriver {
            inner: Arc<dyn DatabaseDriver>,
            full_scans: AtomicUsize,
        }

        impl DatabaseDriver for CountingDriver {
            fn execute(&self, sql: &str, params: &[DbValue]) -> Result<usize, DbError> {
                self.inner.execute(sql, params)
            }

            fn execute_batch(&self, sql: &str) -> Result<(), DbError> {
                self.inner.execute_batch(sql)
            }

            fn query(&self, sql: &str, params: &[DbValue]) -> Result<Vec<DbRow>, DbError> {
                if sql.contains("ORDER BY observed_at") {
                    self.full_scans.fetch_add(1, Ordering::SeqCst);
                }
                self.inner.query(sql, params)
            }

            fn query_optional(
                &self,
                sql: &str,
                params: &[DbValue],
            ) -> Result<Option<DbRow>, DbError> {
                self.inner.query_optional(sql, params)
            }

            fn as_any(&self) -> &dyn std::any::Any {
                self
            }

            fn transaction(
                &self,
                f: &mut dyn FnMut(&dyn TransactionOps) -> Result<(), DbError>,
            ) -> Result<(), DbError> {
                self.inner.transaction(f)
            }
        }

        let driver = Arc::new(CountingDriver {
            inner: SqliteDriver::in_memory_driver(),
            full_scans: AtomicUsize::new(0),
        });
        let store = BaselineSnapshotStore::with_driver(driver.clone(), 3);
        store.append(&snapshot(0, 0, 0)).expect("first");
        store
            .append(&snapshot(0, 0, 0))
            .expect("second duplicate ts");
        store.append(&snapshot(10, 0, 0)).expect("third");

        let first = store.climatology(10).expect("first climatology");
        assert_eq!(driver.full_scans.load(Ordering::SeqCst), 1);
        assert_eq!(first.timeout.event_count, 0);

        // Second call with unchanged window MUST skip the full-table scan.
        let second = store.climatology(10).expect("cached climatology");
        assert_eq!(second, first);
        assert_eq!(driver.full_scans.load(Ordering::SeqCst), 1);

        // Duplicate-timestamp retention eviction: rows shift from
        // [(id=1, t=0), (id=2, t=0), (id=3, t=10)] to
        // [(id=2, t=0), (id=3, t=10), (id=4, t=10, timeout=1, sat=10)].
        // (count=3, first=0, last=10) is unchanged, so only min_id/max_id +
        // append invalidation prevents a stale cache hit.
        store
            .append(&snapshot(10, 1, 10))
            .expect("fourth (evicts id=1, preserves timestamp bounds)");
        let third = store.climatology(10).expect("post-eviction climatology");
        assert_eq!(driver.full_scans.load(Ordering::SeqCst), 2);
        assert_eq!(third.timeout.event_count, 1);
        assert_eq!(third.saturation.event_count, 1);

        // Repeat call after eviction hits cache again without re-scanning.
        let fourth = store.climatology(10).expect("cached post-eviction");
        assert_eq!(fourth, third);
        assert_eq!(driver.full_scans.load(Ordering::SeqCst), 2);

        // Different horizon invalidates the cache key and triggers a scan.
        let wide = store.climatology(20).expect("wider horizon");
        assert_eq!(driver.full_scans.load(Ordering::SeqCst), 3);
        assert_eq!(wide.horizon_secs, 20);
    }

    #[test]
    fn summary_slot_distinguishes_pending_empty_populated_and_unavailable() {
        let slot = BaselineSummarySlot::new();
        assert_eq!(slot.summary(), BaselineSummaryRead::Pending);
        assert_eq!(slot.climatology(), BaselineClimatologyRead::Pending);

        let store = Arc::new(BaselineSnapshotStore::with_driver(
            SqliteDriver::in_memory_driver(),
            100,
        ));
        slot.set_store(store.clone());
        let BaselineSummaryRead::Ready(empty) = slot.summary() else {
            panic!("a readable store must produce a summary");
        };
        assert_eq!(empty.snapshot_count, 0);
        let BaselineClimatologyRead::Ready(empty_climatology) = slot.climatology() else {
            panic!("a readable store must produce climatology");
        };
        assert_eq!(empty_climatology.scored_windows, 0);
        assert_eq!(empty_climatology.timeout.event_rate, None);

        store.append(&snapshot(0, 0, 1)).expect("first");
        store.append(&snapshot(60, 1, 10)).expect("second");
        let BaselineSummaryRead::Ready(summary) = slot.summary() else {
            panic!("a readable store must produce a summary");
        };
        assert_eq!(summary.snapshot_count, 2);
        assert_eq!(
            summary.first_observed_at,
            Some(snapshot(0, 0, 1).observed_at)
        );
        assert_eq!(
            summary.last_observed_at,
            Some(snapshot(60, 1, 10).observed_at)
        );
        let BaselineClimatologyRead::Ready(climatology) = slot.climatology() else {
            panic!("a readable store must produce climatology");
        };
        assert_eq!(climatology.timeout_transition_count, 1);
        assert_eq!(climatology.saturation_snapshot_count, 1);
        assert_eq!(climatology.largest_observation_gap_secs, Some(60));
        assert_eq!(climatology.scored_windows, 1);
        assert_eq!(climatology.missing_windows, 1);
        assert_eq!(climatology.timeout.event_rate, Some(1.0));
        assert_eq!(climatology.timeout.brier_reference, Some(0.0));

        slot.set_error("baseline snapshot recorder unavailable");
        assert_eq!(
            slot.summary(),
            BaselineSummaryRead::Unavailable("baseline snapshot recorder unavailable".to_string())
        );
        assert_eq!(
            slot.climatology(),
            BaselineClimatologyRead::Unavailable(
                "baseline snapshot recorder unavailable".to_string()
            )
        );
    }

    #[test]
    fn baseline_store_is_encrypted_at_rest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("baseline-snapshots.db");
        let registry = hkask_storage::DatabaseRegistry::new();
        {
            let store = BaselineSnapshotStore::open_at(&registry, &path, "correct horse")
                .expect("opens sqlcipher");
            store.append(&snapshot(1, 0, 1)).expect("append");
        }
        assert!(
            BaselineSnapshotStore::open_at(&registry, &path, "wrong passphrase").is_err(),
            "a wrong passphrase must not open the baseline DB"
        );
        let reopened = BaselineSnapshotStore::open_at(&registry, &path, "correct horse")
            .expect("reopens with the right passphrase");
        assert_eq!(reopened.summary().expect("summary").snapshot_count, 1);
    }
}
