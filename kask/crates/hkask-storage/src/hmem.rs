//! Uni-temporal h_mems — entity/attribute/value with observed_at timestamp.

use crate::database::value::{DbRow, DbValue};
use crate::entity_ref::EntityRef;
use chrono::{DateTime, Utc};

use hkask_types::HMemOntology;
use hkask_types::id::{HMemId, WebID};
use hkask_types::time::now_rfc3339;
use hkask_types::visibility::AccessControl;
use hkask_types::{Confidence, InferenceProvenance, InfrastructureError, NotFound, Visibility};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;
#[derive(Error, Debug)]
pub enum HMemError {
    #[error(transparent)]
    Infra(#[from] InfrastructureError),
    #[error("{0}")]
    NotFound(NotFound),
    /// The write-side tagging floor refused the row: every persisted h_mem
    /// carries ontology tags (memory-system specification, write invariant 7).
    #[error(
        "untagged h_mem {entity}:{attribute} refused — a write needs a dc_type and a dc_source"
    )]
    Untagged { entity: String, attribute: String },
    /// The write-side charset floor refused the row: every h_mem entity key
    /// is lowercase `[a-z0-9:._-]`, regardless of which crate or receiver
    /// binding writes it. MemoryStore adds the curator-specific `skill:`
    /// prefix rule above this floor.
    #[error(
        "h_mem {entity}:{attribute} refused — entity key '{entity}' is not canonical lowercase [a-z0-9:._-] (no spaces, pipes, or uppercase)"
    )]
    InvalidEntityKey { entity: String, attribute: String },
}

impl From<NotFound> for HMemError {
    fn from(nf: NotFound) -> Self {
        HMemError::NotFound(nf)
    }
}

impl From<crate::database::types::DbError> for HMemError {
    fn from(e: crate::database::types::DbError) -> Self {
        HMemError::Infra(InfrastructureError::from(e))
    }
}

impl From<serde_json::Error> for HMemError {
    fn from(e: serde_json::Error) -> Self {
        HMemError::Infra(InfrastructureError::from(e))
    }
}

/// Map a storage-layer failure into the caller's error domain as an
/// infrastructure error — the shared `map_err` of the atomic operations.
fn infra_error<E: From<HMemError>>(error: impl std::fmt::Display) -> E {
    E::from(HMemError::Infra(InfrastructureError::database(
        error.to_string(),
    )))
}

/// Read-only row access inside a caller's `IMMEDIATE` h_mem transaction.
///
/// Constructed only by [`HMemStore::update_value_atomic_with_reads`]: the
/// reads share the transaction's already-held pooled connection, so they can
/// neither deadlock a single-connection pool nor observe rows outside the
/// write lock that will commit the caller's change. A change that admits
/// work against a cross-row count (WIP limits) therefore counts exactly the
/// state its own commit is serialized against.
///
/// The guard borrows the transaction, so it cannot outlive the change
/// closure; it exposes reads only — no writes, no nested pool acquisition.
pub struct TxnReads<'a, 'conn> {
    transaction: &'a rusqlite::Transaction<'conn>,
}

impl<'a, 'conn> TxnReads<'a, 'conn> {
    pub(crate) fn new(transaction: &'a rusqlite::Transaction<'conn>) -> Self {
        Self { transaction }
    }

    /// `(id, attribute, value, inference_provenance)` for every row stored
    /// under `entity`, read inside the caller's write transaction.
    pub fn rows_by_entity(
        &self,
        entity: &EntityRef,
    ) -> Result<Vec<(String, String, String, String)>, HMemError> {
        let database = |error: rusqlite::Error| {
            HMemError::Infra(InfrastructureError::database(error.to_string()))
        };
        let mut statement = self
            .transaction
            .prepare(
                "SELECT id, attribute, value, inference_provenance \
                 FROM hmems WHERE entity = ?1",
            )
            .map_err(database)?;
        let rows = statement
            .query_map(rusqlite::params![entity], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .map_err(database)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(database)
    }

    /// Attributes (row keys) of every row stored under `entity`, sorted
    /// ascending — the canonical id list of an index entity.
    pub fn attributes_by_entity(&self, entity: &EntityRef) -> Result<Vec<String>, HMemError> {
        let database = |error: rusqlite::Error| {
            HMemError::Infra(InfrastructureError::database(error.to_string()))
        };
        let mut statement = self
            .transaction
            .prepare("SELECT attribute FROM hmems WHERE entity = ?1 ORDER BY attribute")
            .map_err(database)?;
        let rows = statement
            .query_map(rusqlite::params![entity], |row| row.get::<_, String>(0))
            .map_err(database)?;
        let mut attributes = Vec::new();
        for row in rows {
            attributes.push(row.map_err(database)?);
        }
        Ok(attributes)
    }

    /// The JSON value of one row, or `None` when absent. More than one row
    /// under the key is refused visibly (the same uniqueness invariant
    /// [`HMemStore::update_value_atomic`] enforces on the row it
    /// transforms) rather than silently reading the first.
    pub fn value_by_key(
        &self,
        entity: &EntityRef,
        attribute: &str,
    ) -> Result<Option<Value>, HMemError> {
        let database = |error: rusqlite::Error| {
            HMemError::Infra(InfrastructureError::database(error.to_string()))
        };
        let count: usize = self
            .transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![entity, attribute],
                |row| row.get(0),
            )
            .map_err(database)?;
        match count {
            0 => return Ok(None),
            1 => {}
            other => {
                return Err(HMemError::Infra(InfrastructureError::database(format!(
                    "required h_mem key {entity}/{attribute} has {other} rows"
                ))));
            }
        }
        let serialized: String = self
            .transaction
            .query_row(
                "SELECT value FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![entity, attribute],
                |row| row.get(0),
            )
            .map_err(database)?;
        let value: Value = serde_json::from_str(&serialized)?;
        Ok(Some(value))
    }
}

/// How an h_mem's value was obtained — the extraction ceiling (fermi's
/// `verification_for_agent_ecologies.md` §5.4/§7: "extraction can never
/// exceed inference; judgement does not inherit retrieval"). A memory the
/// model synthesized from what it read is `model_inference` — permanently,
/// no matter how often it is recalled or re-asserted. Only a write path
/// that records a verbatim tool outcome may claim `tool_observed`.
///
/// The default is `model_inference` because the failure direction is
/// asymmetric: an unstamped memory must never read as tool-observed (the
/// same direction as reliance's `unchecked` ≠ `clean` — a checker can
/// lower, never raise). Machine paths that record tool outcomes stamp
/// `tool_observed` explicitly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provenance {
    /// The value is a verbatim record of what a tool returned (a goal
    /// event's output, a platform watermark) — written only by the machine
    /// paths that hold the tool result.
    ToolObserved,
    /// The value is the model's synthesis or speech — the default, and the
    /// permanent tier for anything the model wrote about what it read.
    #[default]
    ModelInference,
}

impl Provenance {
    pub fn as_str(&self) -> &'static str {
        match self {
            Provenance::ToolObserved => "tool_observed",
            Provenance::ModelInference => "model_inference",
        }
    }

    /// Parse a stored tier. A value outside the closed set reads as
    /// `model_inference` with a warn — fail-safe down (never up: a
    /// corrupted or future tier must not surface as tool-observed), and
    /// the drift is visible in the log (the failure-signal rule).
    pub fn parse_stored(text: &str) -> Self {
        match text {
            "tool_observed" => Provenance::ToolObserved,
            "model_inference" => Provenance::ModelInference,
            other => {
                tracing::warn!(
                    target: "reg.storage",
                    tier = other,
                    "unknown h_mem provenance tier — reading as model_inference (never tool_observed)"
                );
                Provenance::ModelInference
            }
        }
    }
}

/// A memory with observation and recall timestamps; forgetting deletes it.
#[derive(Debug, Clone)]
pub struct HMem {
    pub id: HMemId,
    pub entity: EntityRef,
    pub attribute: String,
    pub value: Value,
    /// When this memory was formed (observation timestamp).
    pub observed_at: DateTime<Utc>,
    pub confidence: Confidence,
    pub access: AccessControl,
    /// Last time this h_mem was recalled. Starts at creation time.
    /// Updated on each recall — resets the decay clock.
    pub recalled_at: DateTime<Utc>,
    /// Dual-axis ontological anchoring (P5.4): DC+BIBO state axis + PKO process
    /// axis + published domain tags. `None` = unclassified (the pre-ontology
    /// default; legacy h_mems carry no
    /// ontology). Queryable via `json_extract(ontology, ...)` so h_mems and
    /// corpus `TaggedChunk`s share a common substrate for graph reasoning.
    pub ontology: Option<HMemOntology>,
    /// How the value was obtained (the extraction ceiling). Defaults to
    /// `model_inference` — see [`Provenance`].
    pub provenance: Provenance,
    /// FR-4's private-inference mark — WHERE this content was produced,
    /// not how the value was obtained (that is [`Provenance`]). A thread
    /// routed to private inference marks its content here so FR-4's
    /// per-surface filters can exclude it from non-private recall and
    /// public export paths. Defaults to `PublicProvider` (the unmarked
    /// default); only the ingest paths that hold the producing thread's
    /// routing state stamp `PrivateInference` — never a model-facing
    /// surface. See [`InferenceProvenance`] for the axis distinction.
    pub inference_provenance: InferenceProvenance,
}
impl HMem {
    /// Create a new HMem with required fields.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — create a h_mem
    /// \[P1\] Constraining: User Sovereignty — owner_webid carries ownership
    /// pre:  entity and attribute are non-empty, owner_webid is valid
    /// post: returns HMem with defaults for temporal, confidence, access, and
    ///        NO ontology. Confidence starts at the neutral 0.5 (one
    ///        observation, no corroboration); a writer that has stronger
    ///        evidence sets it explicitly. That h_mem is untagged:
    ///        `HMemStore` refuses to persist it until tags are set through
    ///        `with_ontology`.
    pub fn new(
        entity: impl Into<EntityRef>,
        attribute: &str,
        value: Value,
        owner_webid: WebID,
    ) -> Self {
        let now = Utc::now();
        Self {
            id: HMemId::new(),
            entity: entity.into(),
            attribute: attribute.to_string(),
            value,
            observed_at: now,
            confidence: Confidence::neutral(),
            access: AccessControl::new(owner_webid),
            recalled_at: now,
            ontology: None,
            provenance: Provenance::default(),
            inference_provenance: InferenceProvenance::default(),
        }
    }

    /// A tagged h_mem for test fixtures: the defaults of [`Self::new`] plus a
    /// structural ontology, so a fixture satisfies the write-side tagging
    /// floor (every persisted h_mem is tagged). Available only under
    /// `cfg(test)` or the `test-fixture` feature; production writers name
    /// their own tags through [`Self::with_ontology`].
    #[cfg(any(test, feature = "test-fixture"))]
    pub fn new_fixture(
        entity: impl Into<EntityRef>,
        attribute: &str,
        value: Value,
        owner_webid: WebID,
    ) -> Self {
        Self::new(entity, attribute, value, owner_webid).with_ontology(HMemOntology::process(
            "test-fixture",
            "h_mem",
            "hkask-storage test-fixture",
        ))
    }
    /// Set confidence on a HMem.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — builder: set confidence
    /// post: returns Self with confidence set (builder pattern)
    pub fn with_confidence(mut self, c: impl Into<Confidence>) -> Self {
        self.confidence = c.into();
        self
    }
    /// Set perspective on a HMem.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — builder: set perspective
    /// post: returns Self with perspective set (builder pattern)
    pub fn with_perspective(mut self, p: WebID) -> Self {
        self.access = self.access.with_perspective(p);
        self
    }
    /// Set visibility on a HMem.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — builder: set visibility
    /// post: returns Self with visibility set (builder pattern)
    pub fn with_visibility(mut self, v: Visibility) -> Self {
        self.access = self.access.with_visibility(v);
        self
    }
    /// Set the ontological anchoring on a HMem.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — builder: set ontology
    /// \[P8\] Constraining: Semantic Grounding — dual-axis anchoring (P5.4)
    /// post: returns Self with ontology set (builder pattern)
    pub fn with_ontology(mut self, ontology: HMemOntology) -> Self {
        self.ontology = Some(ontology);
        self
    }

    /// Set the provenance tier on a HMem. The ceiling is enforced by the
    /// write paths, not here: only a machine path holding a verbatim tool
    /// outcome stamps `tool_observed`; the model-facing surfaces never
    /// accept a tier claim (see [`Provenance`]).
    pub fn with_provenance(mut self, p: Provenance) -> Self {
        self.provenance = p;
        self
    }

    /// Set the private-inference mark on a HMem (FR-4). Like the extraction
    /// tier, the mark is enforced by the write paths, not here: only an
    /// ingest path that holds the producing thread's routing state stamps
    /// `PrivateInference`; model-facing surfaces never accept a mark claim
    /// (a private-claiming builder call from a public thread would be the
    /// P11 violation, not the protection).
    pub fn with_inference_provenance(mut self, p: InferenceProvenance) -> Self {
        self.inference_provenance = p;
        self
    }
}
/// Minimum interval between structural scans on the health surface.
///
/// `PRAGMA quick_check(1)` is a read-only b-tree/page walk, but on a large
/// curator DB it is still a full structural scan. The health surface polls
/// often, so the verdict is cached per store: the first poll after open (or
/// after the interval) pays the scan; the rest read the cache.
const STRUCTURAL_PROBE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
struct StructuralProbeResult {
    checked_at: Instant,
    healthy: bool,
}

/// HMem store — backed by a provider-agnostic DatabaseDriver.
#[derive(Clone)]
pub struct HMemStore {
    driver: Arc<dyn crate::database::driver::DatabaseDriver>,
    structural_probe: Arc<Mutex<Option<StructuralProbeResult>>>,
}

impl HMemStore {
    /// Create from a DatabaseDriver — provider-agnostic constructor.
    ///
    /// The `hmems` table schema is owned by `core/sql/schema.sql`, which
    /// `Database::sqlite_pool` runs on every pool creation (file and
    /// in-memory). This constructor does NOT re-create the table — doing so
    /// would duplicate the schema and drift (the prior `CREATE TABLE IF NOT
    /// EXISTS` here declared `recalled_at TEXT` nullable while `schema.sql`
    /// declared it `NOT NULL DEFAULT`, and the `IF NOT EXISTS` no-op meant
    /// the live schema depended on which ran first).
    pub fn from_driver(driver: Arc<dyn crate::database::driver::DatabaseDriver>) -> Self {
        Self {
            driver,
            structural_probe: Arc::new(Mutex::new(None)),
        }
    }

    /// Access the underlying driver for bulk operations.
    pub fn driver(&self) -> &Arc<dyn crate::database::driver::DatabaseDriver> {
        &self.driver
    }

    /// Side-effect-free writability probe for the health surface.
    ///
    /// Opens a write transaction, allocates a scratch page, and rolls the
    /// transaction back. This exercises the real write path (page
    /// allocation, WAL append) without leaving any logical change. A store
    /// whose reads work but whose writes fail (page-count mismatch,
    /// read-only file, full disk) reports false here.
    pub fn probe_writable(&self) -> bool {
        let Some(pool) = self.driver.sqlite_pool() else {
            return false;
        };
        let Ok(mut conn) = pool.get() else {
            return false;
        };
        let Ok(tx) = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        else {
            return false;
        };
        let payload = vec![0u8; 8192];
        let result = tx
            .execute(
                "CREATE TABLE IF NOT EXISTS storage_health_probe (
                    id INTEGER PRIMARY KEY,
                    payload BLOB
                )",
                [],
            )
            .and_then(|_| {
                tx.execute(
                    "INSERT OR REPLACE INTO storage_health_probe (id, payload) VALUES (1, ?1)",
                    rusqlite::params![payload],
                )
            });
        if result.is_err() {
            return false;
        }
        tx.rollback().is_ok()
    }

    /// Side-effect-free structural-integrity probe for the health surface.
    ///
    /// `PRAGMA quick_check(1)` walks the b-tree/page structure (including
    /// ptrmap/free-page accounting) but skips the more expensive index/table
    /// cross-checks of full `integrity_check`. It is read-only: it never heals,
    /// checkpoints, or writes. The verdict is cached for
    /// [`STRUCTURAL_PROBE_INTERVAL`] so status polling does not rescan the
    /// store.
    ///
    /// A failed query, an iteration error, or any non-`ok` row reports false.
    #[must_use]
    pub fn probe_structural_integrity(&self) -> bool {
        let now = Instant::now();
        if let Ok(cache) = self.structural_probe.lock() {
            if let Some(result) = *cache {
                if now.saturating_duration_since(result.checked_at) < STRUCTURAL_PROBE_INTERVAL {
                    return result.healthy;
                }
            }
        }

        let healthy = self.run_structural_probe();
        if let Ok(mut cache) = self.structural_probe.lock() {
            *cache = Some(StructuralProbeResult {
                checked_at: now,
                healthy,
            });
        }
        healthy
    }

    fn run_structural_probe(&self) -> bool {
        let Some(pool) = self.driver.sqlite_pool() else {
            return false;
        };
        let Ok(conn) = pool.get() else {
            return false;
        };
        let Ok(mut statement) = conn.prepare("PRAGMA quick_check(1)") else {
            return false;
        };
        let Ok(rows) = statement.query_map([], |row| row.get::<_, String>(0)) else {
            return false;
        };
        let mut saw_ok = false;
        for row in rows {
            match row {
                Ok(value) if value == "ok" => saw_ok = true,
                _ => return false,
            }
        }
        saw_ok
    }

    /// The hmems high-water rowid — `SELECT COALESCE(MAX(rowid), 0)`, the
    /// O(log n) rightmost seek of the table's b-tree. Every insert moves
    /// it; confidence-changing updates also advance it;
    /// the consolidation gate reads this to skip no-op passes (hang-audit
    /// Pr4 over F5: 0-row sweeps on every observed tick, ~2s each). A pure
    /// delete can lower it, which only re-arms the gate — never skips one.
    pub fn max_rowid(&self) -> Result<i64, HMemError> {
        crate::database::driver::query_row(
            &*self.driver,
            "SELECT COALESCE(MAX(rowid), 0) FROM hmems",
            &[],
            |row| row.get_int(0),
        )
        .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?
        // COALESCE guarantees one row; a missing row is a contract break
        // worth naming rather than silently treating as 0.
        .ok_or_else(|| {
            HMemError::Infra(InfrastructureError::database(
                "the hmems MAX(rowid) query returned no row".to_string(),
            ))
        })
    }

    /// Consolidation skip watermark: `(COALESCE(MAX(rowid), 0), count_at_or_below_floor)`.
    /// Including the count of rows at or below `confidence_floor` closes the
    /// SQLite rowid-reuse gap where deleting+reinserting the highest-rowid row
    /// with a lowered confidence leaves `MAX(rowid)` unchanged (`GI-181`).
    pub fn consolidation_watermark(&self, confidence_floor: f64) -> Result<(i64, i64), HMemError> {
        crate::database::driver::query_row(
            &*self.driver,
            "SELECT COALESCE(MAX(rowid), 0),
                    (SELECT COUNT(*) FROM hmems WHERE confidence <= ?1)
             FROM hmems",
            &[DbValue::Real(confidence_floor)],
            |row| Ok((row.get_int(0)?, row.get_int(1)?)),
        )
        .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?
        .ok_or_else(|| {
            HMemError::Infra(InfrastructureError::database(
                "the hmems consolidation watermark query returned no row".to_string(),
            ))
        })
    }
}

const HMEM_COLUMNS: &str = "id, entity, attribute, value, valid_from, recalled_at, confidence, perspective, visibility, owner_webid, ontology, provenance, inference_provenance";

impl HMemStore {
    fn exec(&self, sql: &str, params: &[DbValue]) -> Result<usize, HMemError> {
        self.driver
            .execute(sql, params)
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))
    }

    fn query_rows(&self, sql: &str, params: &[DbValue]) -> Result<Vec<HMem>, HMemError> {
        let rows = self
            .driver
            .query(sql, params)
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        let mut results = Vec::with_capacity(rows.len());
        for row in &rows {
            match self.row_to_h_mem(row) {
                Ok(h) => results.push(h),
                Err(e) => {
                    tracing::error!(target: "reg.storage.corruption", error = %e, "Corrupted database row — propagating error for regulator visibility");
                    return Err(e);
                }
            }
        }
        Ok(results)
    }

    fn row_to_h_mem(&self, row: &DbRow) -> Result<HMem, HMemError> {
        let id: HMemId = row
            .get(0)?
            .as_text()?
            .parse()
            .map_err(|_| HMemError::Infra(InfrastructureError::database("invalid id")))?;
        let value_text = row.get(3)?.as_text()?.to_string();
        let perspective = match row.get(7)?.as_text() {
            Ok(s) if !s.is_empty() => match s.parse() {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.storage",
                        h_mem_id = %id,
                        raw = s,
                        %error,
                        "malformed perspective WebID on stored h_mem; degrading to None"
                    );
                    None
                }
            },
            _ => None,
        };
        let visibility = match row.get(8)?.as_text() {
            Ok("public") => Visibility::Public,
            Ok("shared") => Visibility::Shared,
            Ok("private") | Ok("") | Err(_) => Visibility::Private,
            Ok(other) => {
                tracing::warn!(
                    target: "hkask.storage",
                    h_mem_id = %id,
                    raw = other,
                    "unrecognized visibility on stored h_mem; degrading to Private"
                );
                Visibility::Private
            }
        };
        let ontology = match row.get(10)?.as_text() {
            Ok(s) if !s.is_empty() => match HMemOntology::from_json_str(s) {
                Ok(parsed) => Some(parsed),
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.storage",
                        h_mem_id = %id,
                        %error,
                        "malformed ontology JSON on stored h_mem; degrading to None"
                    );
                    None
                }
            },
            _ => None,
        };
        let hrow =
            HMemRow {
                id,
                entity: EntityRef::from_stored(row.get(1)?.as_text()?.to_string()),
                attribute: row.get(2)?.as_text()?.to_string(),
                value: value_text,
                valid_from: row.get(4)?.as_text()?.to_string(),
                recalled_at: row.get(5)?.as_text().ok().unwrap_or_default().to_string(),
                confidence: Confidence::new(row.get(6)?.as_real()?),
                perspective,
                visibility,
                owner_webid: row.get(9)?.as_text()?.parse().map_err(|_| {
                    HMemError::Infra(InfrastructureError::database("invalid webid"))
                })?,
                ontology,
                provenance: row
                    .get(11)?
                    .as_text()
                    .ok()
                    .map_or(Provenance::ModelInference, |s| Provenance::parse_stored(s)),
                inference_provenance: row
                    .get(12)?
                    .as_text()
                    .ok()
                    .map_or(InferenceProvenance::PublicProvider, |s| {
                        InferenceProvenance::parse_stored(s)
                    }),
            };
        Self::row_to_triple(hrow)
    }

    fn count_rows(&self, sql: &str, params: &[DbValue]) -> Result<usize, HMemError> {
        let rows = self
            .driver
            .query(sql, params)
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        // No rows → the legitimate "count is zero" case. A decode or column
        // error on a present row is a real DB failure and must propagate so the
        // consolidation regulation loop sees a stale signal instead of a
        // fabricated Ok(0) that reads as "no deviation from set-point".
        match rows.first() {
            None => Ok(0),
            Some(row) => {
                let value = row
                    .get(0)
                    .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
                let count = value
                    .as_int()
                    .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
                Ok(count as usize)
            }
        }
    }
}

/// Serialize the ontology blob, or refuse the write: an h_mem is persisted
/// only when it is tagged ([`HMemOntology::is_tagged`]). The `hmems.ontology`
/// CHECK constraint is the database-side mirror of this check. Serialization
/// is eager and its failure propagates: a silent `unwrap_or_default()` would
/// write an empty string into a column the ontology queries feed to
/// `json_extract`, and SQLite raises "malformed JSON" on `''` — failing the
/// WHOLE query, not just that row.
fn tagged_ontology(h_mem: &HMem) -> Result<String, HMemError> {
    let untagged = || HMemError::Untagged {
        entity: h_mem.entity.as_str().to_string(),
        attribute: h_mem.attribute.clone(),
    };
    match h_mem.ontology.as_ref() {
        Some(ontology) if ontology.is_tagged() => {
            ontology.to_json_string().map_err(HMemError::from)
        }
        _ => Err(untagged()),
    }
}

fn canonical_entity_key(h_mem: &HMem) -> Result<(), HMemError> {
    if crate::is_canonical_entity_key(h_mem.entity.as_str()) {
        return Ok(());
    }
    Err(HMemError::InvalidEntityKey {
        entity: h_mem.entity.as_str().to_string(),
        attribute: h_mem.attribute.clone(),
    })
}

impl HMemStore {
    /// Insert a h_mem into the store.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — insert h_mem into store
    /// pre:  h_mem has valid entity, attribute, value
    /// post: h_mem inserted
    pub fn insert(&self, h_mem: &HMem) -> Result<(), HMemError> {
        canonical_entity_key(h_mem)?;
        let value = serde_json::to_string(&h_mem.value)?;
        let ontology = DbValue::Text(tagged_ontology(h_mem)?);
        self.exec(
            &format!(
                "INSERT INTO hmems ({HMEM_COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"
            ),
            &[
                DbValue::Text(h_mem.id.to_string()),
                DbValue::Text(h_mem.entity.as_str().to_string()),
                DbValue::Text(h_mem.attribute.clone()),
                DbValue::Text(value),
                DbValue::Text(h_mem.observed_at.to_rfc3339()),
                DbValue::Text(h_mem.recalled_at.to_rfc3339()),
                DbValue::Real(h_mem.confidence.value()),
                h_mem
                    .access
                    .perspective
                    .as_ref()
                    .map_or(DbValue::Null, |p| DbValue::Text(p.to_string())),
                DbValue::Text(h_mem.access.visibility.to_string()),
                DbValue::Text(h_mem.access.owner_webid.to_string()),
                ontology,
                DbValue::Text(h_mem.provenance.as_str().into()),
                DbValue::Text(h_mem.inference_provenance.as_str().into()),
            ],
        )?;
        Ok(())
    }

    pub(crate) fn insert_on(
        connection: &rusqlite::Connection,
        h_mem: &HMem,
    ) -> Result<(), HMemError> {
        canonical_entity_key(h_mem)?;
        let ontology = tagged_ontology(h_mem)?;
        connection.execute(
            &format!("INSERT INTO hmems ({HMEM_COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"),
            rusqlite::params![
                h_mem.id.to_string(), h_mem.entity, h_mem.attribute,
                serde_json::to_string(&h_mem.value)?, h_mem.observed_at.to_rfc3339(),
                h_mem.recalled_at.to_rfc3339(), h_mem.confidence.value(),
                h_mem.access.perspective.as_ref().map(ToString::to_string),
                h_mem.access.visibility.to_string(), h_mem.access.owner_webid.to_string(),
                ontology, h_mem.provenance.as_str(), h_mem.inference_provenance.as_str(),
            ],
        ).map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        Ok(())
    }

    /// Insert a batch of h_mems atomically on one SQLite connection.
    ///
    /// If serialization or any insert fails, dropping the transaction rolls
    /// back every earlier insert, so a
    /// trailing commit marker cannot survive without the records it covers.
    pub fn insert_batch_atomic(&self, h_mems: &[HMem]) -> Result<(), HMemError> {
        self.insert_batch_with_controls(h_mems, None, None)
            .map(|_| ())
    }

    /// Atomically replace one EAV key while publishing a related h_mem batch.
    ///
    /// expect: "A newer commit marker replaces the old marker without exposing a partial batch."
    /// \[P5\] Motivating: Organic Growth — control state stays bounded as history grows.
    /// \[P2\] Constraining: Transparent Imperfection — failed publication preserves the prior marker.
    /// pre: h_mems contains the replacement row for entity + attribute
    /// post: lessons and the one replacement row commit together; prior key versions are absent
    pub fn insert_batch_replacing_key_atomic(
        &self,
        h_mems: &[HMem],
        entity: &EntityRef,
        attribute: &str,
    ) -> Result<(), HMemError> {
        self.insert_batch_with_controls(h_mems, Some((entity, attribute)), None)
            .map(|_| ())
    }

    /// Publish a batch only while a required EAV key exists.
    ///
    /// expect: "Child records cannot be published after their durable parent is deleted."
    /// [P3] Motivating: Generative Space — aggregate creation retains its parent boundary.
    /// [P2] Constraining: Transparent Imperfection — a missing parent produces no partial write.
    /// pre: required_entity + required_attribute identify the parent key
    /// post: returns true and commits the full batch, or false and commits nothing when the key is absent
    pub fn insert_batch_if_key_exists_atomic(
        &self,
        h_mems: &[HMem],
        required_entity: &EntityRef,
        required_attribute: &str,
    ) -> Result<bool, HMemError> {
        self.insert_batch_with_controls(h_mems, None, Some((required_entity, required_attribute)))
    }

    /// [`Self::insert_batch_if_key_exists_atomic`] with a caller guard that
    /// reads the same write transaction before the batch is inserted. The
    /// guard's error type is the caller's; `None` means the required key was
    /// absent and nothing was written.
    pub fn insert_batch_if_key_exists_atomic_with_reads<T, E: From<HMemError>>(
        &self,
        h_mems: &[HMem],
        required_entity: &EntityRef,
        required_attribute: &str,
        guard: impl FnOnce(&TxnReads<'_, '_>) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        self.insert_batch_with_controls_inner(
            h_mems,
            None,
            Some((required_entity, required_attribute)),
            guard,
        )
    }

    fn insert_batch_with_controls(
        &self,
        h_mems: &[HMem],
        replacement: Option<(&EntityRef, &str)>,
        required: Option<(&EntityRef, &str)>,
    ) -> Result<bool, HMemError> {
        if h_mems.is_empty() && required.is_none() {
            return Ok(true);
        }
        Ok(self
            .insert_batch_with_controls_inner(h_mems, replacement, required, |_| {
                Ok::<(), HMemError>(())
            })?
            .is_some())
    }

    fn insert_batch_with_controls_inner<T, E: From<HMemError>>(
        &self,
        h_mems: &[HMem],
        replacement: Option<(&EntityRef, &str)>,
        required: Option<(&EntityRef, &str)>,
        guard: impl FnOnce(&TxnReads<'_, '_>) -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let storage_error = infra_error::<E>;
        let mut conn = self.pooled_sqlite_connection("atomic h_mem batch publication")?;
        let transaction = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        if let Some((entity, attribute)) = required {
            let exists = transaction
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM hmems WHERE entity = ?1 AND attribute = ?2)",
                    rusqlite::params![entity, attribute],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(storage_error)?;
            if !exists {
                return Ok(None);
            }
        }
        let guard_value = guard(&TxnReads::new(&transaction))?;
        if let Some((entity, attribute)) = replacement {
            transaction
                .execute(
                    "DELETE FROM hmems WHERE entity = ?1 AND attribute = ?2",
                    rusqlite::params![entity, attribute],
                )
                .map_err(storage_error)?;
        }
        for h_mem in h_mems {
            Self::insert_on(&transaction, h_mem).map_err(E::from)?;
        }
        transaction.commit().map_err(storage_error)?;
        Ok(Some(guard_value))
    }

    /// Transform one EAV value under a single SQLite IMMEDIATE transaction.
    ///
    /// expect: "Concurrent changes to a record observe the last committed value and never lose one another."
    /// [P2] Motivating: Transparent Imperfection — failed changes leave the prior durable value intact.
    /// pre: entity + attribute identify zero or one row; change validates the current value
    /// post: returns None if absent; otherwise commits an optional new value and returns the change result
    pub fn update_value_atomic<T, E: From<HMemError>>(
        &self,
        entity: &EntityRef,
        attribute: &str,
        change: impl FnOnce(Value) -> Result<(Option<Value>, T), E>,
    ) -> Result<Option<T>, E> {
        self.update_value_atomic_with_reads(entity, attribute, |value, _reads| change(value))
    }

    /// Transform one EAV value under a single SQLite IMMEDIATE transaction,
    /// with read access to other rows through the same transaction.
    ///
    /// expect: "A change that admits work against a cross-row count observes
    /// that count under the same write lock that commits the change."
    /// [P2] Constraining: Transparent Imperfection — the counted state and
    /// the committed change move together or not at all.
    /// pre: entity + attribute identify zero or one row; `change` validates
    /// the current value and may read sibling rows through `reads` (the
    /// guard borrows the held transaction — it cannot outlive the closure).
    /// post: returns None if absent; otherwise commits an optional new value
    /// and returns the change result; rows read through `reads` are not
    /// modified by this call.
    pub fn update_value_atomic_with_reads<T, E: From<HMemError>>(
        &self,
        entity: &EntityRef,
        attribute: &str,
        change: impl FnOnce(Value, &TxnReads<'_, '_>) -> Result<(Option<Value>, T), E>,
    ) -> Result<Option<T>, E> {
        let storage_error = infra_error::<E>;
        let mut connection = self.pooled_sqlite_connection("atomic h_mem update")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let count: usize = transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![entity, attribute],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if count == 0 {
            return Ok(None);
        }
        if count != 1 {
            return Err(E::from(HMemError::Infra(InfrastructureError::database(
                format!("required h_mem key {entity}/{attribute} has {count} rows"),
            ))));
        }
        let (id, current): (String, String) = transaction
            .query_row(
                "SELECT id, value FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![entity, attribute],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(storage_error)?;
        let current =
            serde_json::from_str(&current).map_err(|error| E::from(HMemError::from(error)))?;
        let reads = TxnReads {
            transaction: &transaction,
        };
        let (new_value, result) = change(current, &reads)?;
        if let Some(new_value) = new_value {
            let serialized = serde_json::to_string(&new_value)
                .map_err(|error| E::from(HMemError::from(error)))?;
            transaction
                .execute(
                    "UPDATE hmems SET value = ?1 WHERE id = ?2",
                    rusqlite::params![serialized, id],
                )
                .map_err(storage_error)?;
        }
        transaction.commit().map_err(storage_error)?;
        Ok(Some(result))
    }

    /// Lease a pooled SQLite connection for an atomic h_mem transition — the
    /// shared preamble of the atomic operations. `what` names the operation
    /// in the "… requires a SqliteDriver" error when the driver carries no
    /// pool; the lease failure is an infrastructure error.
    fn pooled_sqlite_connection(
        &self,
        what: &str,
    ) -> Result<crate::PooledSqliteConnection, HMemError> {
        let pool = self.driver.sqlite_pool().ok_or_else(|| {
            HMemError::Infra(InfrastructureError::database(format!(
                "{what} requires a SqliteDriver"
            )))
        })?;
        pool.get()
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))
    }

    /// Delete a primary EAV row and its related EAV row under one write lock.
    ///
    /// expect: "Deleting related durable records either removes both current keys or preserves both."
    /// [P3] Motivating: Generative Space — compound domain state stays coherent.
    /// [P2] Constraining: Transparent Imperfection — failure preserves the last durable state.
    /// pre: primary key identifies at most one row; related key identifies its dependent records
    /// post: true removes both keys atomically, false leaves state unchanged when the primary is absent
    pub fn delete_related_keys_atomic(
        &self,
        primary_entity: &EntityRef,
        primary_attribute: &str,
        related_entity: &EntityRef,
        related_attribute: &str,
    ) -> Result<bool, HMemError> {
        self.delete_related_keys_atomic_with_reads(
            primary_entity,
            primary_attribute,
            related_entity,
            related_attribute,
            |_| Ok::<(), HMemError>(()),
        )
    }

    /// Delete a primary EAV row and its related EAV row under one `IMMEDIATE`
    /// write lock after verifying a caller-supplied guard over the same
    /// transaction's snapshot.
    pub fn delete_related_keys_atomic_with_reads<E: From<HMemError>>(
        &self,
        primary_entity: &EntityRef,
        primary_attribute: &str,
        related_entity: &EntityRef,
        related_attribute: &str,
        guard: impl FnOnce(&TxnReads<'_, '_>) -> Result<(), E>,
    ) -> Result<bool, E> {
        let storage_error = infra_error::<E>;
        let mut connection = self.pooled_sqlite_connection("atomic related-key deletion")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let count = transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![primary_entity, primary_attribute],
                |row| row.get::<_, usize>(0),
            )
            .map_err(storage_error)?;
        if count == 0 {
            return Ok(false);
        }
        if count != 1 {
            return Err(E::from(HMemError::Infra(InfrastructureError::database(
                format!(
                    "required primary key {primary_entity}/{primary_attribute} has {count} rows"
                ),
            ))));
        }
        guard(&TxnReads::new(&transaction))?;
        for (entity, attribute) in [
            (primary_entity, primary_attribute),
            (related_entity, related_attribute),
        ] {
            transaction
                .execute(
                    "DELETE FROM hmems WHERE entity = ?1 AND attribute = ?2",
                    rusqlite::params![entity, attribute],
                )
                .map_err(storage_error)?;
        }
        transaction.commit().map_err(storage_error)?;
        Ok(true)
    }

    /// Delete every h_mem in one PKO procedure on one transaction.
    ///
    /// expect: "Deleting a procedure removes its root, steps, and indexes as one durable change."
    /// [P3] Motivating: Generative Space — procedure lifecycle owns all process records.
    /// [P2] Constraining: Transparent Imperfection — failure preserves the complete procedure.
    /// pre: procedure is the exact pko_procedure identifier; required key identifies its root
    /// post: Some identities are returned after atomic deletion, None leaves state unchanged when the root is absent
    pub fn delete_by_pko_procedure_if_key_exists_atomic(
        &self,
        procedure: &str,
        required_entity: &EntityRef,
        required_attribute: &str,
    ) -> Result<Option<Vec<(String, String)>>, HMemError> {
        let mut connection = self.pooled_sqlite_connection("atomic procedure deletion")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        let root_count = transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![required_entity, required_attribute],
                |row| row.get::<_, usize>(0),
            )
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        if root_count == 0 {
            return Ok(None);
        }
        if root_count != 1 {
            return Err(HMemError::Infra(InfrastructureError::database(format!(
                "required procedure root {required_entity}/{required_attribute} has {root_count} rows"
            ))));
        }
        let anchored = transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2
                 AND json_valid(ontology) AND json_extract(ontology, '$.pko_procedure') = ?3",
                rusqlite::params![required_entity, required_attribute, procedure],
                |row| row.get::<_, usize>(0),
            )
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        if anchored != 1 {
            return Err(HMemError::Infra(InfrastructureError::database(format!(
                "required procedure root {required_entity}/{required_attribute} is not anchored to {procedure}"
            ))));
        }
        let mut deleted = Vec::new();
        {
            let mut statement = transaction
                .prepare(
                    "DELETE FROM hmems
                     WHERE json_valid(ontology)
                       AND json_extract(ontology, '$.pko_procedure') = ?1
                     RETURNING entity, attribute",
                )
                .map_err(|error| {
                    HMemError::Infra(InfrastructureError::database(error.to_string()))
                })?;
            let rows = statement
                .query_map([procedure], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(|error| {
                    HMemError::Infra(InfrastructureError::database(error.to_string()))
                })?;
            for row in rows {
                deleted.push(row.map_err(|error| {
                    HMemError::Infra(InfrastructureError::database(error.to_string()))
                })?);
            }
        }
        transaction
            .commit()
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        Ok(Some(deleted))
    }

    /// Query h_mems by entity.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — query by entity
    /// pre:  entity is non-empty
    /// post: returns Vec of h_mems matching entity
    #[must_use = "result must be used"]
    pub fn query_by_entity(&self, entity: &EntityRef) -> Result<Vec<HMem>, HMemError> {
        self.query_rows(
            &format!("SELECT {HMEM_COLUMNS} FROM hmems WHERE entity = ?1 ORDER BY valid_from DESC"),
            &[DbValue::Text(entity.to_string())],
        )
    }

    /// Query the newest structured memories attributed to one source thread.
    ///
    /// expect: "A later distillation pass can reuse keys learned from the same thread."
    /// \[P8\] Motivating: Semantic Grounding — source_thread provenance defines the exact reuse scope.
    /// pre: source_thread is non-empty and limit > 0
    /// post: returns at most limit JSON-object h_mems, newest first
    pub fn query_by_source_thread(
        &self,
        source_thread: &str,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        if source_thread.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE json_valid(value) AND json_extract(value, '$.source_thread') = ?1 \
                 ORDER BY valid_from DESC LIMIT ?2"
            ),
            &[
                DbValue::Text(source_thread.to_string()),
                DbValue::Integer(limit as i64),
            ],
        )?;
        // CU-26: the cap is visible, never a silent truncation.
        self.warn_on_cap("query_by_source_thread", source_thread, rows.len(), limit);
        Ok(rows)
    }

    /// Compute the exclusive upper bound of the BINARY-collation range that
    /// holds exactly the strings starting with `prefix`: the prefix with its
    /// last byte incremented ("ab" -> "ac"). `None` when no such bound is a
    /// valid UTF-8 string — the empty prefix (no last byte), or a prefix
    /// ending in a byte whose successor is not a valid UTF-8 byte on its
    /// own (0x7F -> 0x80, 0xBF -> 0xC0). Callers fall back to the literal
    /// `substr` predicate there: correct always, index-seek only on the
    /// range path (CU-26).
    #[must_use]
    fn prefix_successor(prefix: &str) -> Option<String> {
        let mut bytes = prefix.as_bytes().to_vec();
        let last = bytes.last_mut()?;
        if *last == 0x7F || *last == 0xBF {
            // 0x80 and 0xC0 are never valid UTF-8 bytes on their own, so the
            // tight bound cannot travel through the TEXT parameter path.
            return None;
        }
        *last += 1;
        // The incremented string is valid UTF-8: ASCII increments stay ASCII,
        // continuation-byte increments (0x80-0xBE -> 0x81-0xBF) stay
        // continuation bytes of the same lead byte.
        Some(String::from_utf8(bytes).expect("incremented bound is valid UTF-8"))
    }

    /// The prefix predicate, as SQL + bound parameters. When the tight
    /// successor exists, the range form `[?1, ?2)` lets SQLite seek the
    /// entity index (EXPLAIN QUERY PLAN: SEARCH USING INDEX
    /// idx_hmems_entity, where the substr form SCANs the whole table);
    /// the two forms hold exactly the same rows under BINARY collation.
    /// Without a successor the literal `substr` predicate keeps exactness
    /// (the fallback: the empty prefix, or a prefix ending 0x7F/0xBF).
    fn prefix_predicate(prefix: &str) -> (&'static str, Vec<String>) {
        match Self::prefix_successor(prefix) {
            Some(successor) => (
                "entity >= ? AND entity < ?",
                vec![prefix.to_string(), successor],
            ),
            None => (
                "substr(entity, 1, length(?)) = ? COLLATE BINARY",
                vec![prefix.to_string(), prefix.to_string()],
            ),
        }
    }

    /// CU-26: a full page is the silent cap made visible — a warn naming
    /// the query, the scope and the cap, so a truncated store surfaces in
    /// the log instead of reading as complete.
    fn warn_on_cap(&self, query: &str, scope: &str, returned: usize, limit: usize) {
        if returned == limit {
            tracing::warn!(
                target: "reg.storage",
                query,
                scope,
                limit,
                "capped read returned a full page — more rows may remain \
                 behind the limit; narrow the scope or raise the limit"
            );
        }
    }

    /// Query h_mems by entity prefix, bounded by `limit`.
    ///
    /// Used by recall paths that need to load h_mems for a family of
    /// entities (e.g. all `curator:thread:*` entities for keyword
    /// search). The prefix is matched literally (`_` and `%` are ordinary
    /// characters) — the same predicate the delete path enforces, so a
    /// listing never over-reports what a prefix deletion removes.
    ///
    /// The `limit` caps the number of rows loaded — without it, a session
    /// with thousands of past turns would load all of them into memory on
    /// every recall call. The recall path only needs the most recent `limit`
    /// h_mems (ordered by `valid_from DESC`), so the SQL LIMIT is the correct
    /// place to bound this.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — query by entity prefix
    /// pre:  limit > 0
    /// post: returns up to `limit` h_mems whose entity starts with `prefix`,
    ///       ordered by `valid_from DESC` (most recent first); a full page
    ///       warns — the cap is visible, never a silent truncation (CU-26)
    #[must_use = "result must be used"]
    pub fn query_by_entity_prefix(
        &self,
        prefix: &str,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        let mut params: Vec<DbValue> = bounds.into_iter().map(DbValue::Text).collect();
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} \
                 ORDER BY valid_from DESC LIMIT ?"
            ),
            &params,
        )?;
        self.warn_on_cap("query_by_entity_prefix", prefix, rows.len(), limit);
        Ok(rows)
    }

    /// Query h_mems by entity prefix observed at or after `since`.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// pre:  prefix is non-empty; `since` is RFC 3339 in the same format
    ///       `store` writes for `valid_from` (`DateTime::to_rfc3339`), so
    ///       lexicographic order equals chronological order
    /// post: returns Vec of matching h_mems, oldest first — the ascending
    ///       order the distillation pass relies on when advancing its
    ///       per-thread watermark to the newest pending turn
    pub fn query_by_entity_prefix_since(
        &self,
        prefix: &str,
        since: &str,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        let mut params: Vec<DbValue> = bounds.into_iter().map(DbValue::Text).collect();
        params.push(DbValue::Text(since.to_string()));
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} \
                 AND valid_from >= ? \
                 ORDER BY valid_from ASC LIMIT ?"
            ),
            &params,
        )?;
        self.warn_on_cap("query_by_entity_prefix_since", prefix, rows.len(), limit);
        Ok(rows)
    }

    /// Query h_mems by entity prefix in `(valid_from, id)` keyset order.
    ///
    /// `after` is the last row of the previous page as `(valid_from, id)` in
    /// the exact text form `store` writes. The predicate is strict, so a page
    /// boundary inside a run of equal `valid_from` values neither repeats nor
    /// skips rows — the failure mode of advancing a bare timestamp cursor.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// pre:  `after` is a `(valid_from, id)` pair previously returned by this
    ///       query; `limit > 0`
    /// post: returns up to `limit` matching h_mems strictly after the cursor,
    ///       ordered by `valid_from ASC, id ASC`; a full page means more rows
    ///       may remain
    #[must_use = "result must be used"]
    pub fn query_by_entity_prefix_keyset(
        &self,
        prefix: &str,
        after: Option<(&str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        let mut params: Vec<DbValue> = bounds.into_iter().map(DbValue::Text).collect();
        let cursor = match after {
            Some((valid_from, id)) => {
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(id.to_string()));
                "AND (valid_from > ? OR (valid_from = ? AND id > ?))"
            }
            None => "",
        };
        params.push(DbValue::Integer(limit as i64));
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} {cursor} \
                 ORDER BY valid_from ASC, id ASC LIMIT ?"
            ),
            &params,
        )
    }

    /// Query h_mems by entity prefix in newest-first `(valid_from, id)`
    /// keyset order. Dedup pages with this so its raw-row limit is applied
    /// before admission, without loading the whole store.
    #[must_use = "result must be used"]
    pub fn query_by_observed_at_keyset_desc(
        &self,
        prefix: &str,
        after: Option<(&str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        let mut params: Vec<DbValue> = bounds.into_iter().map(DbValue::Text).collect();
        let cursor = match after {
            Some((valid_from, id)) => {
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(id.to_string()));
                "AND (valid_from < ? OR (valid_from = ? AND id > ?))"
            }
            None => "",
        };
        params.push(DbValue::Integer(limit as i64));
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} {cursor} \
                 ORDER BY valid_from DESC, id ASC LIMIT ?"
            ),
            &params,
        )
    }

    /// Query h_mems by entity and attribute.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — query by entity + attribute
    /// pre:  entity and attribute are non-empty
    /// post: returns Vec of matching h_mems
    pub fn query_by_entity_attribute(
        &self,
        entity: &EntityRef,
        attribute: &str,
    ) -> Result<Vec<HMem>, HMemError> {
        self.query_rows(
            &format!("SELECT {HMEM_COLUMNS} FROM hmems WHERE entity = ?1 AND attribute = ?2 ORDER BY valid_from DESC"),
            &[DbValue::Text(entity.to_string()), DbValue::Text(attribute.to_string())],
        )
    }

    /// Query all h_mems with a given attribute, regardless of entity.
    /// Query h_mems by attribute.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — query by attribute
    /// pre:  attribute is non-empty
    /// post: returns Vec of h_mems matching attribute
    #[must_use = "result must be used"]
    pub fn query_by_attribute(&self, attribute: &str) -> Result<Vec<HMem>, HMemError> {
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems WHERE attribute = ?1 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(attribute.to_string())],
        )
    }
    /// Update a h_mem's value and confidence: delete the current version
    /// and insert the replacement, wrapped in a transaction for atomicity.
    /// The prior version is deleted — the forgetting spec keeps no
    /// superseded state (operator ruling 2026-09-04: memories are
    /// forgotten or deleted, never "expired").
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — update value and confidence
    /// pre:  id is valid
    /// post: h_mem value and confidence updated
    pub fn update(
        &self,
        id: &HMemId,
        new_value: Value,
        new_confidence: impl Into<Confidence>,
    ) -> Result<(), HMemError> {
        let new_confidence = new_confidence.into();
        let now = now_rfc3339();
        // Hold a single pooled connection for the entire transaction. The
        // prior `execute_batch("BEGIN")` / `execute()` / `execute_batch("COMMIT")
        // pattern acquired a different pool connection per call, so the
        // writes ran outside any transaction (autocommit on conns B/C, COMMIT
        // was a no-op on conn D). A crash between the DELETE and INSERT now
        // rolls back both — no window where the row is gone with no
        // replacement.
        let pool = self.driver.sqlite_pool().ok_or_else(|| {
            HMemError::Infra(InfrastructureError::database(
                "HMemStore::update requires a SqliteDriver",
            ))
        })?;
        let mut conn = pool
            .get()
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        // BEGIN IMMEDIATE, not the DEFERRED default: the metadata SELECT below
        // opens a WAL read snapshot, and under DEFERRED behavior the following
        // DELETE upgrades that snapshot to a write lock — any sibling commit in
        // the window returns SQLITE_BUSY_SNAPSHOT immediately, which
        // busy_timeout cannot retry (a stale snapshot never becomes fresh).
        // That was the live "h_mem update failed: database is locked" class
        // under concurrent kanban writers (parallel card writes, the
        // regulation connector, concurrent sessions). IMMEDIATE takes the
        // write lock at BEGIN and waits under the pool's busy_timeout, the
        // same discipline as insert_batch_with_controls / update_value_atomic.
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        // Read the old version's metadata to carry into the replacement —
        // before the delete, because the row is gone afterwards.
        let row = tx.query_row(
            "SELECT entity, attribute, perspective, visibility, owner_webid, ontology, provenance, inference_provenance FROM hmems WHERE id = ?1",
            rusqlite::params![id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        ).map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        let (
            entity,
            attribute,
            perspective,
            visibility,
            owner_webid,
            ontology,
            provenance,
            inference_provenance,
        ) = row;
        // Delete the old version — the forgetting spec keeps no superseded
        // state (operator ruling 2026-09-04: memories are forgotten or
        // deleted, never "expired").
        tx.execute(
            "DELETE FROM hmems WHERE id = ?1",
            rusqlite::params![id.to_string()],
        )
        .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        let new_id = HMemId::new();
        tx.execute(
            &format!(
                "INSERT INTO hmems ({HMEM_COLUMNS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"
            ),
            rusqlite::params![
                new_id.to_string(),
                entity,
                attribute,
                serde_json::to_string(&new_value)?,
                now,
                now,
                new_confidence.value(),
                perspective,
                visibility,
                owner_webid,
                ontology,
                // The tier carries through an update — an update never
                // elevates (the ceiling: only the write path that holds
                // the tool outcome stamps tool_observed).
                provenance,
                // The private-inference mark carries through an update too —
                // and for a stronger reason (FR-4): a confidence update that
                // stripped the mark would let private content flow into
                // non-private recall and public exports the moment the
                // per-surface filters land. The mark moves only through the
                // ingest paths that hold the thread's routing state.
                inference_provenance,
            ],
        )
        .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        tx.commit()
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        Ok(())
    }
    /// Get a h_mem by ID.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — get h_mem by ID
    /// pre:  id is valid
    /// post: returns Some(HMem) if found, None otherwise
    #[must_use = "result must be used"]
    pub fn get_by_id(&self, id: &HMemId) -> Result<Option<HMem>, HMemError> {
        let results = self.query_rows(
            &format!("SELECT {HMEM_COLUMNS} FROM hmems WHERE id = ?1"),
            &[DbValue::Text(id.to_string())],
        )?;
        Ok(results.into_iter().next())
    }

    /// Compare and set confidence without replacing a cited observation.
    /// Advance the internal rowid so the consolidation sweep sees the write.
    pub fn set_observed_confidence(
        &self,
        id: &HMemId,
        previous: Confidence,
        next: Confidence,
    ) -> Result<bool, HMemError> {
        self.exec(
            "UPDATE hmems SET confidence = ?1, rowid = (SELECT MAX(rowid) + 1 FROM hmems) \
             WHERE id = ?2 AND provenance = 'tool_observed' AND confidence = ?3",
            &[
                DbValue::Real(next.value()),
                DbValue::Text(id.to_string()),
                DbValue::Real(previous.value()),
            ],
        )
        .map(|count| count == 1)
    }

    /// Touch a h_mem's recalled_at timestamp to now — resets the decay clock.
    ///
    /// Called on recall so that actively-used memories don't decay.
    /// Unused memories continue their natural decay toward the half-life.
    /// `valid_from` is never modified — it remains the creation timestamp.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// pre:  id is a valid h_mem ID
    /// post: h_mem's recalled_at updated to current time
    pub fn touch_recall(&self, id: &HMemId) -> Result<(), HMemError> {
        self.exec(
            "UPDATE hmems SET recalled_at = ?1 WHERE id = ?2",
            &[DbValue::Text(now_rfc3339()), DbValue::Text(id.to_string())],
        )?;
        Ok(())
    }

    /// Query all h_mems, without decay or dedup. Used by the dedup
    /// tool to scan the full memory set for near-duplicate values.
    ///
    /// pre:  limit > 0
    /// post: returns up to `limit` h_mems, ordered newest first
    #[must_use = "result must be used"]
    pub fn query_all(&self, limit: usize) -> Result<Vec<HMem>, HMemError> {
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 ORDER BY valid_from DESC LIMIT ?1"
            ),
            &[DbValue::Integer(limit as i64)],
        )?;
        self.warn_on_cap("query_all", "all rows", rows.len(), limit);
        Ok(rows)
    }

    /// Delete by literal prefix and return the count and distinct affected
    /// entities for coupled-reference cleanup. Identities come from DELETE
    /// RETURNING, not a capped or separately scoped discovery query. Payloads
    /// are not decoded; even a malformed memory must remain deletable.
    pub fn delete_by_entity_prefix_with_entities(
        &self,
        prefix: &str,
    ) -> Result<(usize, std::collections::HashSet<String>), HMemError> {
        let pool = self.driver.sqlite_pool().ok_or_else(|| {
            HMemError::Infra(InfrastructureError::database(
                "HMemStore::delete_by_entity_prefix_with_entities requires a SqliteDriver",
            ))
        })?;
        let mut conn = pool
            .get()
            .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))?;
        // Keep deletion, identity collection, and commit on one connection,
        // as in update(). RAII also rolls back partially executed statements
        // (e.g. a trigger using RAISE(FAIL)) before the connection is reused.
        (|| -> rusqlite::Result<_> {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let mut count = 0;
            let mut entities = std::collections::HashSet::new();
            {
                let (predicate, bounds) = Self::prefix_predicate(prefix);
                let mut stmt = tx.prepare(&format!(
                    "DELETE FROM hmems WHERE {predicate} RETURNING entity",
                ))?;
                let mut rows = stmt.query(rusqlite::params_from_iter(bounds.iter()))?;
                while let Some(row) = rows.next()? {
                    entities.insert(row.get::<_, String>(0)?);
                    count += 1;
                }
            }
            tx.commit()?;
            Ok((count, entities))
        })()
        .map_err(|e| HMemError::Infra(InfrastructureError::database(e.to_string())))
    }

    /// Hard-delete a h_mem row entirely.
    /// Hard-delete a h_mem by ID.
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — hard-delete h_mem
    /// pre:  id is valid
    /// post: h_mem permanently deleted
    pub fn delete_by_id(&self, id: &HMemId) -> Result<(), HMemError> {
        self.exec(
            "DELETE FROM hmems WHERE id = ?1",
            &[DbValue::Text(id.to_string())],
        )?;
        Ok(())
    }
    /// HMemRow → HMem: parse timestamps + JSON value.
    fn row_to_triple(row: HMemRow) -> Result<HMem, HMemError> {
        let value: Value = serde_json::from_str(&row.value)?;
        let valid_from = DateTime::parse_from_rfc3339(&row.valid_from)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|e| {
                HMemError::Infra(InfrastructureError::database(format!(
                    "corrupt valid_from timestamp '{}': {}",
                    row.valid_from, e
                )))
            })?;
        let recalled_at = DateTime::parse_from_rfc3339(&row.recalled_at)
            .map(|dt| dt.with_timezone(&Utc))
            .unwrap_or(valid_from);
        Ok(HMem {
            id: row.id,
            entity: row.entity,
            attribute: row.attribute,
            value,
            observed_at: valid_from,
            confidence: row.confidence,
            access: AccessControl {
                perspective: row.perspective,
                visibility: row.visibility,
                owner_webid: row.owner_webid,
            },
            recalled_at,
            ontology: row.ontology,
            provenance: row.provenance,
            inference_provenance: row.inference_provenance,
        })
    }
}

struct HMemRow {
    id: HMemId,
    entity: EntityRef,
    attribute: String,
    value: String,
    valid_from: String,
    recalled_at: String,
    confidence: Confidence,
    perspective: Option<WebID>,
    visibility: Visibility,
    owner_webid: WebID,
    ontology: Option<HMemOntology>,
    provenance: Provenance,
    inference_provenance: InferenceProvenance,
}

mod ontology_queries;
mod retention;

#[cfg(test)]
mod tests;
