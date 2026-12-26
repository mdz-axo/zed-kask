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
    ) -> Result<r2d2::PooledConnection<crate::SqliteConnectionManager>, HMemError> {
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
        let mut connection = self.pooled_sqlite_connection("atomic related-key deletion")?;
        let transaction = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        let count = transaction
            .query_row(
                "SELECT COUNT(*) FROM hmems WHERE entity = ?1 AND attribute = ?2",
                rusqlite::params![primary_entity, primary_attribute],
                |row| row.get::<_, usize>(0),
            )
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
        if count == 0 {
            return Ok(false);
        }
        if count != 1 {
            return Err(HMemError::Infra(InfrastructureError::database(format!(
                "required primary key {primary_entity}/{primary_attribute} has {count} rows"
            ))));
        }
        for (entity, attribute) in [
            (primary_entity, primary_attribute),
            (related_entity, related_attribute),
        ] {
            transaction
                .execute(
                    "DELETE FROM hmems WHERE entity = ?1 AND attribute = ?2",
                    rusqlite::params![entity, attribute],
                )
                .map_err(|error| {
                    HMemError::Infra(InfrastructureError::database(error.to_string()))
                })?;
        }
        transaction
            .commit()
            .map_err(|error| HMemError::Infra(InfrastructureError::database(error.to_string())))?;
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

    /// Count h_mems below confidence threshold. Used by consolidation.
    pub fn count_below_confidence(&self, threshold: f64) -> Result<usize, HMemError> {
        self.count_rows(
            "SELECT COUNT(*) FROM hmems WHERE confidence <= ?1",
            &[DbValue::Real(threshold)],
        )
    }
    /// Query h_mems below a confidence threshold, ordered ASC. Used by consolidation.
    pub fn query_below_confidence(
        &self,
        threshold: f64,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        self.query_rows(
            &format!("SELECT {HMEM_COLUMNS} FROM hmems WHERE confidence <= ?1 ORDER BY confidence ASC, valid_from ASC LIMIT ?2"),
            &[DbValue::Real(threshold), DbValue::Integer(limit as i64)],
        )
    }
    /// Query h_mems below a confidence threshold in
    /// `(confidence, valid_from, id)` keyset order. Consolidation pages with
    /// this so a sweep never loads the whole below-floor set.
    #[must_use = "result must be used"]
    pub fn query_below_confidence_keyset(
        &self,
        threshold: f64,
        after: Option<(f64, &str, &str)>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let mut params: Vec<DbValue> = vec![DbValue::Real(threshold)];
        let cursor = match after {
            Some((confidence, valid_from, id)) => {
                params.push(DbValue::Real(confidence));
                params.push(DbValue::Real(confidence));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(valid_from.to_string()));
                params.push(DbValue::Text(id.to_string()));
                "AND (confidence > ?2 OR (confidence = ?3 AND \
                 (valid_from > ?4 OR (valid_from = ?5 AND id > ?6))))"
            }
            None => "",
        };
        params.push(DbValue::Integer(limit as i64));
        let limit_param = params.len();
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE confidence <= ?1 {cursor} \
                 ORDER BY confidence ASC, valid_from ASC, id ASC LIMIT ?{limit_param}"
            ),
            &params,
        )
    }

    /// Count all h_mems.
    #[must_use = "result must be used"]
    pub fn count(&self) -> Result<usize, HMemError> {
        self.count_rows("SELECT COUNT(*) FROM hmems", &[])
    }

    /// Count h_mems by entity prefix (literal prefix match).
    ///
    /// The counting counterpart of `query_by_entity_prefix` — the same
    /// predicate, so the count never over-reports what a prefix deletion
    /// removes — but returns the row count without loading rows. Used by
    /// the memory-health growth sensor's sheddable-tier count (turn storage
    /// + goal events).
    ///
    /// expect: "The system provides durable storage for h_mem data"
    /// \[P3\] Motivating: Generative Space — count by entity prefix
    /// post: returns the number of h_mems whose entity starts with `prefix`
    #[must_use = "result must be used"]
    pub fn count_by_entity_prefix(&self, prefix: &str) -> Result<usize, HMemError> {
        let (predicate, bounds) = Self::prefix_predicate(prefix);
        self.count_rows(
            &format!("SELECT COUNT(*) FROM hmems WHERE {predicate}"),
            &bounds.into_iter().map(DbValue::Text).collect::<Vec<_>>(),
        )
    }

    /// Query h_mems whose `valid_from` (observation timestamp) is older than
    /// the given cutoff. Used by age-based pruning — distinct from confidence
    /// decay, which lowers recall weight but never deletes. An h_mem that is
    /// old but frequently recalled (`recalled_at` recent) still qualifies for
    /// age pruning here; the caller decides whether to spare actively-recalled
    /// memories by filtering on `recalled_at` after the query.
    ///
    /// pre:  cutoff is a valid RFC 3339 timestamp
    /// post: returns h_mems with `valid_from < cutoff`, ordered oldest
    ///       first
    #[must_use = "result must be used"]
    pub fn query_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE valid_from < ?1 \
                 ORDER BY valid_from ASC LIMIT ?2"
            ),
            &[
                DbValue::Text(cutoff.to_rfc3339()),
                DbValue::Integer(limit as i64),
            ],
        )?;
        self.warn_on_cap("query_older_than", "valid_from < cutoff", rows.len(), limit);
        Ok(rows)
    }

    /// Query h_mems older than `cutoff` whose entity starts with one of
    /// `prefixes`, oldest first.
    ///
    /// The prefix predicate is part of the SQL `WHERE` clause, so it is
    /// applied before `ORDER BY ... LIMIT`. Filtering prefixes in Rust
    /// after a capped read let a large aged out-of-prefix population fill
    /// the page and starve the in-prefix rows the caller asked for.
    ///
    /// pre:  cutoff is a valid RFC 3339 timestamp; limit > 0
    /// post: returns up to `limit` h_mems with `valid_from < cutoff` and an
    ///       entity matching at least one prefix, ordered oldest first; a
    ///       full page warns — the cap is visible, never silent
    #[must_use = "result must be used"]
    pub fn query_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        if prefixes.is_empty() {
            return Ok(Vec::new());
        }
        let mut predicates = Vec::with_capacity(prefixes.len());
        let mut params: Vec<DbValue> = vec![DbValue::Text(cutoff.to_rfc3339())];
        for prefix in prefixes {
            let (predicate, bounds) = Self::prefix_predicate(prefix);
            predicates.push(format!("({predicate})"));
            params.extend(bounds.into_iter().map(DbValue::Text));
        }
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE valid_from < ? AND ({}) \
                 ORDER BY valid_from ASC LIMIT ?",
                predicates.join(" OR ")
            ),
            &params,
        )?;
        self.warn_on_cap(
            "query_older_than_in_prefixes",
            "prefix-scoped",
            rows.len(),
            limit,
        );
        Ok(rows)
    }

    /// Build the shared age/prefix/recall predicate for prune scans. The
    /// caller supplies parameter values in the same order the placeholders
    /// are emitted, so the prunable page and the spared count cannot drift
    /// into different scopes.
    fn age_scope_predicates(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        recalled: Option<(&chrono::DateTime<chrono::Utc>, bool)>,
    ) -> (String, Vec<DbValue>) {
        let mut clauses = vec!["valid_from < ?".to_string()];
        let mut params = vec![DbValue::Text(cutoff.to_rfc3339())];
        if let Some(prefixes) = prefixes {
            let mut prefix_predicates = Vec::with_capacity(prefixes.len());
            for prefix in prefixes {
                let (predicate, bounds) = Self::prefix_predicate(prefix);
                prefix_predicates.push(format!("({predicate})"));
                params.extend(bounds.into_iter().map(DbValue::Text));
            }
            clauses.push(format!("({})", prefix_predicates.join(" OR ")));
        }
        if let Some((recalled_cutoff, include_spared)) = recalled {
            clauses.push(
                if include_spared {
                    "recalled_at <= ?"
                } else {
                    "recalled_at > ?"
                }
                .to_string(),
            );
            params.push(DbValue::Text(recalled_cutoff.to_rfc3339()));
        }
        (clauses.join(" AND "), params)
    }

    /// Query the prunable page of an age scan. The `recalled_at <=`
    /// spare-cutoff predicate is applied in SQL before `LIMIT`, so a large
    /// recently-recalled population cannot starve older prunable rows.
    #[must_use = "result must be used"]
    pub fn query_prunable_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        self.query_prunable_scoped(cutoff, None, spare_cutoff, limit)
    }

    /// Prefix-scoped variant of [`Self::query_prunable_older_than`].
    #[must_use = "result must be used"]
    pub fn query_prunable_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        if prefixes.is_empty() {
            return Ok(Vec::new());
        }
        self.query_prunable_scoped(cutoff, Some(prefixes), spare_cutoff, limit)
    }

    fn query_prunable_scoped(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<HMem>, HMemError> {
        let (predicate, mut params) =
            self.age_scope_predicates(cutoff, prefixes, Some((spare_cutoff, true)));
        params.push(DbValue::Integer(limit as i64));
        let rows = self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {predicate} \
                 ORDER BY valid_from ASC LIMIT ?"
            ),
            &params,
        )?;
        self.warn_on_cap(
            "query_prunable_older_than",
            "age/prefix/spare",
            rows.len(),
            limit,
        );
        Ok(rows)
    }

    /// Count the rows the prunable query excludes because their recall is
    /// inside the grace window. Keeps `PruneOutcome`'s candidate/spared
    /// accounting intact while the page itself contains only prunable rows.
    #[must_use = "result must be used"]
    pub fn count_spared_older_than(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        self.count_spared_scoped(cutoff, None, spare_cutoff)
    }

    /// Prefix-scoped variant of [`Self::count_spared_older_than`].
    #[must_use = "result must be used"]
    pub fn count_spared_older_than_in_prefixes(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: &[&str],
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        if prefixes.is_empty() {
            return Ok(0);
        }
        self.count_spared_scoped(cutoff, Some(prefixes), spare_cutoff)
    }

    fn count_spared_scoped(
        &self,
        cutoff: &chrono::DateTime<chrono::Utc>,
        prefixes: Option<&[&str]>,
        spare_cutoff: &chrono::DateTime<chrono::Utc>,
    ) -> Result<usize, HMemError> {
        let (predicate, params) =
            self.age_scope_predicates(cutoff, prefixes, Some((spare_cutoff, false)));
        self.count_rows(
            &format!("SELECT COUNT(*) FROM hmems WHERE {predicate}"),
            &params,
        )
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

    // ── Ontology query paths (P5.4 dual-axis anchoring) ──────────────────
    //
    // The `ontology` column is a JSON blob, so these queries reach into it
    // with SQLite's `json_extract`. Every query is guarded by
    // `ontology_is_json()`: SQLite raises "malformed JSON" on a bad blob,
    // which would abort the whole query and blind every ontology recall
    // rather than just excluding the bad row. The guard makes an unparsable
    // blob mean "unanchored" — the same reading `row_to_h_mem` already gives
    // it — instead of a hard failure.

    /// A predicate that is true only when `ontology` holds parseable JSON.
    /// Rows failing this are treated as unanchored.
    fn ontology_is_json(&self) -> &'static str {
        "json_valid(ontology)"
    }

    /// Scalar extraction of `$.<field>` from `ontology`.
    fn ontology_scalar(&self, field: &str) -> String {
        format!("json_extract(ontology, '$.{field}')")
    }

    /// Text rendering of the JSON sub-document at `$.<field>` (used for
    /// substring matching over an array field).
    fn ontology_json_text(&self, field: &str) -> String {
        format!("json_extract(ontology, '$.{field}')")
    }

    /// Query h_mems whose Dublin Core type (`$.dc_type`) matches exactly.
    ///
    /// The state-axis type query: "give me every `bibo:Article` h_mem".
    #[must_use = "result must be used"]
    pub fn query_by_dc_type(&self, dc_type: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_scalar("dc_type");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} = ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(dc_type.to_string())],
        )
    }

    /// Query h_mems whose Dublin Core subject list (`$.dc_subject`) contains
    /// the given term as a substring.
    ///
    /// `dc_subject` is an array, so the match runs against its JSON rendering
    /// (`["a","b"]`). Two consequences the caller must know:
    ///
    /// - The subject must not contain SQL LIKE wildcards (`%`, `_`) — they
    ///   would be interpreted as wildcards.
    /// - JSON punctuation is part of the haystack, so a needle containing
    ///   `"`, `[`, `]`, or `,` can match structure rather than content. A
    ///   needle spanning two elements never matches (element boundaries are
    ///   real separators), but `,` alone matches any multi-element row. Pass
    ///   plain concept text.
    #[must_use = "result must be used"]
    pub fn query_by_dc_subject(&self, subject: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_json_text("dc_subject");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} LIKE ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(format!("%{subject}%"))],
        )
    }

    /// Query h_mems belonging to a PKO procedure (`$.pko_procedure`).
    ///
    /// The process-axis query: "give me every step of `diagnose-bug-123`".
    #[must_use = "result must be used"]
    pub fn query_by_pko_procedure(&self, procedure: &str) -> Result<Vec<HMem>, HMemError> {
        let valid = self.ontology_is_json();
        let extract = self.ontology_scalar("pko_procedure");
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {extract} = ?1 \
                 ORDER BY valid_from DESC"
            ),
            &[DbValue::Text(procedure.to_string())],
        )
    }

    /// Query h_mems carrying at least one tag from an open-world ontology
    /// namespace (`$.ontology_tags.<namespace>`).
    ///
    /// This is what makes adding a domain ontology (GOLEM, SEPIO, OMC)
    /// a data change rather than a schema change: the namespace is a key in
    /// the blob, and this query reaches it without a migration.
    ///
    /// The namespace is bound as a parameter — it is caller-supplied and
    /// must not be interpolated into the SQL text. SQLite has no
    /// parameterizable JSON path, so the path is built by concatenation
    /// inside SQL (`'$.ontology_tags.' || ?1`) rather than by Rust string
    /// interpolation — the namespace stays a bound parameter and cannot
    /// inject SQL.
    #[must_use = "result must be used"]
    pub fn query_by_ontology_namespace(&self, namespace: &str) -> Result<Vec<HMem>, HMemError> {
        let predicate = "json_extract(ontology, '$.ontology_tags.' || ?1) IS NOT NULL".to_string();
        let params = vec![DbValue::Text(namespace.to_string())];
        let valid = self.ontology_is_json();
        self.query_rows(
            &format!(
                "SELECT {HMEM_COLUMNS} FROM hmems \
                 WHERE {valid} AND {predicate} \
                 ORDER BY valid_from DESC"
            ),
            &params,
        )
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::sqlite::SqliteDriver;

    #[test]
    fn new_h_mem_starts_at_neutral_confidence() {
        let h_mem = HMem::new(
            "curator:thread:t",
            "turn",
            serde_json::json!("text"),
            WebID::new(),
        );
        assert_eq!(h_mem.confidence, Confidence::neutral());
    }

    #[test]
    fn insert_refuses_a_non_canonical_entity_key() {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let h_mem = HMem::new("Bad Key", "fact", serde_json::json!("x"), WebID::new())
            .with_ontology(HMemOntology::state("bibo:Note", Vec::new(), "test"));
        assert!(matches!(
            store.insert(&h_mem),
            Err(HMemError::InvalidEntityKey { .. })
        ));
        assert!(matches!(
            store.insert_batch_atomic(&[h_mem]),
            Err(HMemError::InvalidEntityKey { .. })
        ));
    }

    /// Seed a deliberately non-canonical legacy row through raw SQL: HMemStore
    /// refuses new non-canonical keys (MI-2), but prefix/read/update paths
    /// must keep handling grandfathered rows.
    fn insert_legacy(store: &HMemStore, h_mem: &HMem) -> Result<(), HMemError> {
        store.driver().execute(
            "INSERT INTO hmems (id, entity, attribute, value, valid_from, recalled_at, owner_webid, ontology)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            &[
                DbValue::Text(h_mem.id.to_string()),
                DbValue::Text(h_mem.entity.as_str().to_string()),
                DbValue::Text(h_mem.attribute.clone()),
                DbValue::Text(serde_json::to_string(&h_mem.value)?),
                DbValue::Text(h_mem.observed_at.to_rfc3339()),
                DbValue::Text(h_mem.recalled_at.to_rfc3339()),
                DbValue::Text(h_mem.access.owner_webid.to_string()),
                DbValue::Text(serde_json::to_string(&h_mem.ontology)?),
            ],
        )?;
        Ok(())
    }

    /// Write invariant 7: an untagged h_mem never reaches storage. The store
    /// refuses it before SQL, naming the row it refused.
    #[test]
    fn insert_refuses_an_untagged_h_mem() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let owner = WebID::new();
        let refused = |h_mem: &HMem| match store.insert(h_mem) {
            Err(HMemError::Untagged { entity, attribute }) => format!("{entity}:{attribute}"),
            other => panic!("an untagged write must be refused with Untagged, got {other:?}"),
        };

        assert_eq!(
            refused(&HMem::new(
                "curator:thread:none",
                "turn",
                serde_json::json!(1),
                owner,
            )),
            "curator:thread:none:turn"
        );
        assert_eq!(
            refused(
                &HMem::new("curator:thread:empty", "turn", serde_json::json!(1), owner,)
                    .with_ontology(HMemOntology::default())
            ),
            "curator:thread:empty:turn"
        );

        store.insert(
            &HMem::new("curator:thread:tagged", "turn", serde_json::json!(1), owner)
                .with_ontology(HMemOntology::state("bibo:Note", Vec::new(), "test")),
        )?;
        assert_eq!(store.max_rowid()?, 1);
        Ok(())
    }

    /// The database is the second layer: a raw INSERT that bypasses
    /// `HMemStore` is refused by the `hmems.ontology` CHECK constraint.
    #[test]
    fn schema_check_refuses_untagged_rows() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let insert = |id: usize, ontology: Option<&str>| {
            store.driver().execute(
                &format!(
                    "INSERT INTO hmems (id, entity, attribute, value, valid_from, owner_webid, ontology) \
                     VALUES ('id-{id}', 'e', 'a', '1', '2026-01-01T00:00:00Z', 'w', ?1)"
                ),
                &[ontology.map_or(DbValue::Null, |value: &str| {
                    DbValue::Text(value.to_string())
                })],
            )
        };
        let tagged = r#"{"dc_type":"bibo:Note","dc_source":"test"}"#;
        assert!(insert(0, Some(tagged)).is_ok(), "a tagged row is admitted");

        for (id, ontology) in [
            (1, None),
            (2, Some("null")),
            (3, Some("not json")),
            (4, Some("{}")),
            (6, Some(r#"{"dc_type":"","dc_source":"test"}"#)),
            (7, Some(r#"{"dc_type":"bibo:Note"}"#)),
        ] {
            assert!(
                insert(id, ontology).is_err(),
                "the CHECK constraint must refuse ontology {ontology:?}"
            );
        }
        Ok(())
    }

    /// The prefix reads are LITERAL, not LIKE: `_` and `%` are ordinary
    /// characters. The pre-fix split (listing LIKE, deletion literal) made
    /// the purge preview over-report what a delete removes — an entity key
    /// like `skill_use_issue:` wildcard-matched `skillXuseXissue:` rows.
    /// The spare predicate must be in SQL before the page limit: a
    /// recently-recalled row that sorts first must not hide an older
    /// prunable row behind the cap.
    #[test]
    fn prunable_queries_filter_spared_rows_before_the_limit() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let now = chrono::Utc::now();
        let old = now - chrono::Duration::days(100);
        let owner = WebID::new();

        let mut spared =
            HMem::new_fixture("curator:thread:spared", "note", serde_json::json!(1), owner);
        spared.observed_at = old - chrono::Duration::days(1);
        spared.recalled_at = now;
        let mut prunable = HMem::new_fixture(
            "curator:thread:prunable",
            "note",
            serde_json::json!(2),
            owner,
        );
        prunable.observed_at = old;
        prunable.recalled_at = old;
        store.insert(&spared)?;
        store.insert(&prunable)?;

        let cutoff = now - chrono::Duration::days(50);
        let spare_cutoff = now - chrono::Duration::days(30);
        let unfiltered = store.query_older_than(&cutoff, 1)?;
        assert_eq!(
            unfiltered[0].id, spared.id,
            "the fixture must reproduce the starvation ordering"
        );

        let page = store.query_prunable_older_than(&cutoff, &spare_cutoff, 1)?;
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].id, prunable.id);
        assert_eq!(store.count_spared_older_than(&cutoff, &spare_cutoff)?, 1);

        let prefix_page = store.query_prunable_older_than_in_prefixes(
            &cutoff,
            &["curator:thread:"],
            &spare_cutoff,
            1,
        )?;
        assert_eq!(prefix_page.len(), 1);
        assert_eq!(prefix_page[0].id, prunable.id);
        assert_eq!(
            store.count_spared_older_than_in_prefixes(
                &cutoff,
                &["curator:thread:"],
                &spare_cutoff
            )?,
            1
        );
        Ok(())
    }

    #[test]
    fn entity_prefix_reads_are_literal_not_like_wildcards() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        store.insert(&HMem::new_fixture(
            "skill_use_issue:a",
            "note",
            serde_json::json!(1),
            WebID::new(),
        ))?;
        store.insert(&HMem::new_fixture(
            "skillxusexissue:b",
            "note",
            serde_json::json!(2),
            WebID::new(),
        ))?;
        let listed = store.query_by_entity_prefix("skill_use_issue:", 10)?;
        assert_eq!(listed.len(), 1, "literal prefix: no wildcard expansion");
        assert_eq!(listed[0].entity, "skill_use_issue:a");
        assert_eq!(store.count_by_entity_prefix("skill_use_issue:")?, 1);
        // The since-variant shares the literal predicate.
        let since = store.query_by_entity_prefix_since(
            "skill_use_issue:",
            "1970-01-01T00:00:00+00:00",
            10,
        )?;
        assert_eq!(since.len(), 1, "the since-variant stays literal too");
        Ok(())
    }

    /// A page boundary inside a run of equal `valid_from` values must resume
    /// inside the tie: a bare timestamp cursor re-reads the page and then
    /// advances past the remaining tied rows.
    #[test]
    fn keyset_prefix_scan_resumes_inside_timestamp_ties() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let observed_at = DateTime::parse_from_rfc3339("2000-01-02T00:00:00+00:00")
            .expect("timestamp")
            .with_timezone(&Utc);
        let mut ids = Vec::new();
        for index in 0..5 {
            let mut row = HMem::new_fixture(
                "bulk:tie",
                &format!("fact{index}"),
                serde_json::json!(index),
                WebID::new(),
            );
            row.observed_at = observed_at;
            ids.push(row.id.to_string());
            store.insert(&row)?;
        }
        ids.sort();

        let mut seen = Vec::new();
        let mut cursor: Option<(String, String)> = None;
        loop {
            let page = store.query_by_entity_prefix_keyset(
                "bulk:tie",
                cursor
                    .as_ref()
                    .map(|(valid_from, id)| (valid_from.as_str(), id.as_str())),
                2,
            )?;
            let page_len = page.len();
            if let Some(last) = page.last() {
                cursor = Some((last.observed_at.to_rfc3339(), last.id.to_string()));
            }
            seen.extend(page.into_iter().map(|row| row.id.to_string()));
            if page_len < 2 {
                break;
            }
        }
        assert_eq!(
            seen, ids,
            "every tied row is returned exactly once, in keyset order"
        );
        Ok(())
    }

    #[test]
    fn malformed_ontology_and_visibility_degrade_readably_instead_of_failing_recall()
    -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let row = HMem::new_fixture(
            "corrupt:meta",
            "fact",
            serde_json::json!("still readable"),
            WebID::new(),
        );
        store.insert(&row)?;
        store.driver().execute(
            "UPDATE hmems SET ontology = ?1, visibility = ?2, perspective = ?3 WHERE id = ?4",
            &[
                DbValue::Text(r#"{"dc_type":"x","dc_source":"y","dc_subject":123}"#.to_string()),
                DbValue::Text("weird".to_string()),
                DbValue::Text("not-a-webid".to_string()),
                DbValue::Text(row.id.to_string()),
            ],
        )?;
        let loaded = store.query_by_entity(&EntityRef::new("corrupt:meta"))?;
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].value, serde_json::json!("still readable"));
        assert_eq!(loaded[0].ontology, None);
        assert_eq!(loaded[0].access.visibility, Visibility::Private);
        assert_eq!(loaded[0].access.perspective, None);
        Ok(())
    }

    /// CU-26: the tight successor bound. ASCII increments stay ASCII,
    /// continuation-byte increments stay valid UTF-8, and the two bytes whose
    /// successors are never valid UTF-8 bytes (0x7F -> 0x80, 0xBF -> 0xC0)
    /// return None — the documented fallback to the literal substr
    /// predicate. The empty prefix has no last byte: None.
    #[test]
    fn prefix_successor_increments_or_falls_back() {
        assert_eq!(HMemStore::prefix_successor("ab"), Some("ac".to_string()));
        assert_eq!(HMemStore::prefix_successor("a"), Some("b".to_string()));
        assert_eq!(HMemStore::prefix_successor("az"), Some("a{".to_string()));
        assert_eq!(
            HMemStore::prefix_successor("\u{00E9}"),
            Some("\u{00EA}".to_string())
        );
        // U+007F (DEL, one byte 0x7F) and U+00BF (0xC2 0xBF) are the
        // fallback triggers; the empty prefix has no last byte.
        assert_eq!(HMemStore::prefix_successor("a\u{007F}"), None);
        assert_eq!(HMemStore::prefix_successor("\u{00BF}"), None);
        assert_eq!(HMemStore::prefix_successor(""), None);
    }

    /// CU-26 equivalence pin (written before the range rewrite, run on the
    /// substr form first, then re-run on the range form): the prefix read
    /// returns EXACTLY the prefix set — the boundary neighbors "a" and "ac"
    /// never leak in, and a prefix containing DEL (0x7F, whose successor
    /// byte 0x80 is not valid UTF-8, the fallback trigger) still matches
    /// literally. The delete removes exactly that set and nothing else.
    #[test]
    fn prefix_boundary_set_is_exact_across_query_count_and_delete() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let entities = ["a", "ab", "abc", "ab:x", "ab\u{007F}", "ac", "b"];
        for (index, entity) in entities.iter().enumerate() {
            let h_mem = HMem::new_fixture(
                *entity,
                &format!("fact{index}"),
                serde_json::json!(index),
                WebID::new(),
            );
            if entity.contains('\u{007F}') {
                // DEL is outside the canonical charset; seed the legacy
                // boundary case through raw SQL (grandfathered row).
                insert_legacy(&store, &h_mem)?;
            } else {
                store.insert(&h_mem)?;
            }
        }
        let expected: Vec<&str> = vec!["ab", "abc", "ab:x", "ab\u{007F}"];

        let listed = store.query_by_entity_prefix("ab", 10)?;
        let mut got: Vec<String> = listed.iter().map(|h| h.entity.to_string()).collect();
        got.sort();
        let mut want: Vec<String> = expected
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        want.sort();
        assert_eq!(got, want, "the prefix set is exact — no boundary leak");
        assert_eq!(store.count_by_entity_prefix("ab")?, expected.len());

        let since = store.query_by_entity_prefix_since("ab", "1970-01-01T00:00:00+00:00", 10)?;
        assert_eq!(
            since.len(),
            expected.len(),
            "the since-variant matches the same set"
        );

        let (removed_count, removed) = store.delete_by_entity_prefix_with_entities("ab")?;
        let mut removed_entities: Vec<String> = removed.into_iter().collect();
        removed_entities.sort();
        let mut sorted_want = want.clone();
        sorted_want.sort();
        assert_eq!(
            removed_entities, sorted_want,
            "the prefix delete removes exactly the prefix set"
        );
        assert_eq!(
            removed_count,
            expected.len(),
            "the returned row count matches the removed set"
        );
        let survivors = store.query_all(100)?;
        let mut survivor_entities: Vec<String> =
            survivors.iter().map(|h| h.entity.to_string()).collect();
        survivor_entities.sort();
        let mut remaining: Vec<String> = ["a", "ac", "b"]
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        remaining.sort();
        assert_eq!(
            survivor_entities, remaining,
            "nothing outside the prefix was touched"
        );
        Ok(())
    }

    /// The provenance tier round-trips through the store, and the default
    /// is the ceiling's fail-safe direction: an unstamped `HMem::new`
    /// reads as `model_inference`, never `tool_observed` (R5 — a
    /// model-synthesized memory never retrieves as tool-observed).
    #[test]
    fn provenance_round_trips_and_defaults_to_model_inference() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let unstamped = HMem::new_fixture(
            "company:a",
            "lesson",
            serde_json::json!("mix shift"),
            WebID::new(),
        );
        let stamped = HMem::new_fixture(
            "curator:goal:1",
            "current",
            serde_json::json!({"achieved": true}),
            WebID::new(),
        )
        .with_provenance(Provenance::ToolObserved);
        assert_eq!(unstamped.provenance, Provenance::ModelInference);
        store.insert(&unstamped)?;
        store.insert(&stamped)?;
        assert_eq!(
            store.get_by_id(&unstamped.id)?.expect("stored").provenance,
            Provenance::ModelInference
        );
        assert_eq!(
            store.get_by_id(&stamped.id)?.expect("stored").provenance,
            Provenance::ToolObserved
        );
        Ok(())
    }

    /// A stored tier outside the closed set reads as `model_inference` —
    /// fail-safe down, never up (a corrupted or future tier must not
    /// surface as tool-observed).
    #[test]
    fn unknown_stored_tier_reads_as_model_inference() {
        assert_eq!(
            Provenance::parse_stored("tool_observed"),
            Provenance::ToolObserved
        );
        assert_eq!(
            Provenance::parse_stored("model_inference"),
            Provenance::ModelInference
        );
        assert_eq!(
            Provenance::parse_stored("future_tier"),
            Provenance::ModelInference
        );
        assert_eq!(Provenance::parse_stored(""), Provenance::ModelInference);
    }

    /// FR-4's mark round-trips through the store, and the default is the
    /// unmarked leg: an `HMem::new` reads back `PublicProvider`, while an
    /// ingest path's `PrivateInference` stamp survives the round trip.
    #[test]
    fn inference_mark_round_trips_and_defaults_to_public_provider() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let unmarked = HMem::new_fixture(
            "company:a",
            "lesson",
            serde_json::json!("mix shift"),
            WebID::new(),
        );
        let marked = HMem::new_fixture(
            "curator:goal:1",
            "current",
            serde_json::json!({"achieved": true}),
            WebID::new(),
        )
        .with_inference_provenance(InferenceProvenance::PrivateInference);
        assert_eq!(
            unmarked.inference_provenance,
            InferenceProvenance::PublicProvider
        );
        store.insert(&unmarked)?;
        store.insert(&marked)?;
        assert_eq!(
            store
                .get_by_id(&unmarked.id)?
                .expect("stored")
                .inference_provenance,
            InferenceProvenance::PublicProvider
        );
        assert_eq!(
            store
                .get_by_id(&marked.id)?
                .expect("stored")
                .inference_provenance,
            InferenceProvenance::PrivateInference
        );
        Ok(())
    }

    /// A value/confidence update carries the private-inference mark through
    /// (FR-4): `update` mints a replacement row, and a replacement that
    /// dropped the mark would let private content flow into non-private
    /// recall and public exports the moment the per-surface filters land.
    #[test]
    fn update_carries_the_inference_mark_through() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let marked = HMem::new_fixture(
            "company:a",
            "lesson",
            serde_json::json!("stale read"),
            WebID::new(),
        )
        .with_inference_provenance(InferenceProvenance::PrivateInference);
        store.insert(&marked)?;
        store.update(&marked.id, serde_json::json!("refreshed"), 0.4)?;
        let replaced = store
            .query_by_entity(&crate::EntityRef::from("company:a"))?
            .into_iter()
            .find(|h_mem| h_mem.value == serde_json::json!("refreshed"))
            .expect("replacement row");
        assert_eq!(
            replaced.inference_provenance,
            InferenceProvenance::PrivateInference,
            "the replacement row must keep the private-inference mark"
        );
        Ok(())
    }

    /// Approved slice 1: identities and deletion commit together; a partially
    /// executed DELETE must roll back before the pool connection is reused.
    #[test]
    fn prefix_deletion_rolls_back_and_returns_exact_distinct_entities() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let first = HMem::new_fixture("qa:target", "first", serde_json::json!("one"), WebID::new());
        let second = HMem::new_fixture(
            "qa:target",
            "second",
            serde_json::json!("two"),
            WebID::new(),
        );
        let unrelated = HMem::new_fixture("keep", "fact", serde_json::json!("keep"), WebID::new());
        for memory in [&first, &second, &unrelated] {
            store.insert(memory)?;
        }
        store.driver().execute_batch(
            "CREATE TRIGGER fail_last_delete BEFORE DELETE ON hmems
             WHEN OLD.entity = 'qa:target' AND (SELECT COUNT(*) FROM hmems WHERE entity = 'qa:target') = 1
             BEGIN SELECT RAISE(FAIL, 'forced partial DELETE failure'); END;",
        )?;
        assert!(store.delete_by_entity_prefix_with_entities("qa:").is_err());
        assert_eq!(
            store.count()?,
            3,
            "even the first deleted row must be restored"
        );
        for memory in [&first, &second, &unrelated] {
            assert!(store.get_by_id(&memory.id)?.is_some());
        }
        store
            .driver()
            .execute_batch("DROP TRIGGER fail_last_delete;")?;
        let (count, entities) = store.delete_by_entity_prefix_with_entities("qa:")?;
        assert_eq!(count, 2);
        assert_eq!(
            entities,
            std::collections::HashSet::from(["qa:target".to_string()])
        );
        assert!(store.get_by_id(&unrelated.id)?.is_some());
        let (count, entities) = store.delete_by_entity_prefix_with_entities("qa:")?;
        assert_eq!(count, 0);
        assert!(entities.is_empty());
        Ok(())
    }

    #[test]
    fn atomic_batch_rolls_back_earlier_inserts_when_commit_marker_fails() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let lesson = HMem::new_fixture(
            "lesson:atomic",
            "fact",
            serde_json::json!("durable lesson"),
            WebID::new(),
        );
        let watermark = HMem::new_fixture(
            "curator:distilled:atomic",
            "distilled_through",
            serde_json::json!({"through": chrono::Utc::now().to_rfc3339()}),
            WebID::new(),
        );
        store.driver().execute_batch(
            "CREATE TRIGGER fail_atomic_watermark BEFORE INSERT ON hmems
             WHEN NEW.entity = 'curator:distilled:atomic'
             BEGIN SELECT RAISE(FAIL, 'forced watermark failure'); END;",
        )?;

        assert!(
            store
                .insert_batch_atomic(&[lesson.clone(), watermark])
                .is_err()
        );
        assert!(
            store.get_by_id(&lesson.id)?.is_none(),
            "the lesson inserted before the failing watermark must roll back"
        );
        assert_eq!(store.count()?, 0);
        Ok(())
    }

    /// expect: "A failed marker replacement restores the prior marker and publishes no partial lesson."
    /// [P5] Motivating: Organic Growth — latest-only control state must remain crash-safe.
    /// [P2] Constraining: Transparent Imperfection — failure preserves the last proven coverage boundary.
    /// pre: one prior marker exists and the replacement insert is forced to fail
    /// post: prior marker survives; replacement marker and lesson are absent
    #[test]
    fn atomic_replacement_failure_preserves_prior_marker() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let entity = "curator:distilled:replace";
        let old_marker = HMem::new_fixture(
            entity,
            "distilled_through",
            serde_json::json!({"through": "2026-09-20T00:00:00Z"}),
            WebID::new(),
        );
        store.insert(&old_marker)?;
        let lesson = HMem::new_fixture(
            "lesson:replacement",
            "fact",
            serde_json::json!("new lesson"),
            WebID::new(),
        );
        let new_marker = HMem::new_fixture(
            entity,
            "distilled_through",
            serde_json::json!({"through": "2026-09-21T00:00:00Z"}),
            WebID::new(),
        );
        store.driver().execute_batch(
            "CREATE TRIGGER fail_replacement_marker BEFORE INSERT ON hmems
             WHEN NEW.entity = 'curator:distilled:replace'
             BEGIN SELECT RAISE(FAIL, 'forced replacement failure'); END;",
        )?;

        assert!(
            store
                .insert_batch_replacing_key_atomic(
                    &[lesson.clone(), new_marker.clone()],
                    &crate::EntityRef::from(entity),
                    "distilled_through",
                )
                .is_err()
        );
        assert!(store.get_by_id(&old_marker.id)?.is_some());
        assert!(store.get_by_id(&lesson.id)?.is_none());
        assert!(store.get_by_id(&new_marker.id)?.is_none());
        assert_eq!(store.count()?, 1);
        Ok(())
    }

    /// A file-backed SQLite database with WAL pragmas, sqlite-vec, and the
    /// full h_mem schema initialized — the fixture the real-WAL-semantics
    /// tests share (a file-backed pool, not the in-memory driver). `extra`
    /// runs additional setup SQL on the same initializing connection. The
    /// directory rides the return as the keep-alive for `path`.
    fn file_backed_schema_db(
        filename: &str,
        extra: Option<&str>,
    ) -> anyhow::Result<(tempfile::TempDir, std::path::PathBuf)> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(filename);
        {
            let mut conn = rusqlite::Connection::open(&path)?;
            crate::init_wal_pragmas(&mut conn)?;
            crate::core::connection::init_sqlite_vec_on(&conn)?;
            conn.execute_batch(
                &include_str!("core/sql/schema.sql")
                    .replace("$DIM", &crate::embedding_dim().to_string()),
            )?;
            if let Some(extra) = extra {
                conn.execute_batch(extra)?;
            }
        }
        Ok((directory, path))
    }

    /// expect: "A commit failure rolls back data and marker on one connection; a later successful batch survives reopen" [P1]
    /// post: after the operation returns, a second pooled connection sees no failed batch records
    #[test]
    fn atomic_batch_commit_failure_is_rolled_back_before_reuse_and_reopen() -> anyhow::Result<()> {
        let (_directory, path) = file_backed_schema_db(
            "atomic-batch.sqlite",
            Some(
                "CREATE TABLE commit_parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE commit_child (parent_id INTEGER REFERENCES commit_parent(id)
                     DEFERRABLE INITIALLY DEFERRED);
                 CREATE TRIGGER fail_at_commit AFTER INSERT ON hmems
                 WHEN NEW.entity = 'batch:marker'
                 BEGIN INSERT INTO commit_child VALUES (1); END;",
            ),
        )?;
        let pool = r2d2::Pool::builder().max_size(2).build(
            crate::SqliteConnectionManager::file(&path).with_init(crate::init_wal_pragmas),
        )?;
        // Retain the observer so insert_batch_atomic must use a different
        // connection. Its own leased connection owns BEGIN, writes and COMMIT.
        let observer = pool.get()?;
        let store = HMemStore::from_driver(Arc::new(SqliteDriver::new(pool.clone())));
        let owner = WebID::new();
        let records = [
            HMem::new_fixture("batch:data", "fact", serde_json::json!("payload"), owner),
            HMem::new_fixture(
                "batch:marker",
                "commit",
                serde_json::json!("complete"),
                owner,
            ),
        ];
        let error = store
            .insert_batch_atomic(&records)
            .expect_err("deferred constraint fails at commit");
        assert!(error.to_string().contains("FOREIGN KEY"), "{error}");
        for table in ["hmems", "commit_child"] {
            let count: i64 =
                observer.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0, "failed commit must roll back {table}");
        }
        observer.execute_batch("DROP TRIGGER fail_at_commit;")?;
        store.insert_batch_atomic(&records)?;
        let count: i64 = observer.query_row("SELECT COUNT(*) FROM hmems", [], |r| r.get(0))?;
        assert_eq!(count, 2);
        drop(store);
        drop(observer);
        drop(pool);

        let reopened_pool = r2d2::Pool::builder()
            .max_size(2)
            .build(crate::SqliteConnectionManager::file(path).with_init(crate::init_wal_pragmas))?;
        let reopened = HMemStore::from_driver(Arc::new(SqliteDriver::new(reopened_pool)));
        for original in records {
            let stored = reopened
                .get_by_id(&original.id)?
                .expect("committed record survives reopen");
            assert_eq!(stored.value, original.value);
            assert_eq!(stored.access.owner_webid, owner);
        }
        assert_eq!(reopened.count()?, 2);
        Ok(())
    }

    #[test]
    fn update_deletes_prior_row_and_preserves_metadata() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let original = HMem::new_fixture("entity", "fact", serde_json::json!("old"), WebID::new())
            .with_perspective(WebID::new())
            .with_visibility(Visibility::Shared)
            .with_ontology(HMemOntology::from_json_str(
                r#"{"dc_type":"bibo:Note","dc_source":"test"}"#,
            )?);
        store.insert(&original)?;
        store.update(&original.id, serde_json::json!("replacement"), 0.7)?;

        assert!(store.get_by_id(&original.id)?.is_none());
        assert_eq!(
            store.count()?,
            1,
            "replacement must not retain prior versions"
        );
        let rows = store.query_all(10)?;
        let replacement = rows
            .first()
            .ok_or_else(|| anyhow::anyhow!("missing replacement"))?;
        assert_ne!(replacement.id, original.id);
        assert_eq!(replacement.entity, original.entity);
        assert_eq!(replacement.attribute, original.attribute);
        assert_eq!(replacement.value, serde_json::json!("replacement"));
        assert_eq!(replacement.confidence, Confidence::new(0.7));
        assert_eq!(replacement.access.perspective, original.access.perspective);
        assert_eq!(replacement.access.visibility, original.access.visibility);
        assert_eq!(replacement.access.owner_webid, original.access.owner_webid);
        assert_eq!(
            replacement
                .ontology
                .as_ref()
                .map(HMemOntology::to_json_string)
                .transpose()?,
            original
                .ontology
                .as_ref()
                .map(HMemOntology::to_json_string)
                .transpose()?,
        );
        assert!(replacement.observed_at >= original.observed_at);
        assert_eq!(replacement.recalled_at, replacement.observed_at);
        Ok(())
    }

    #[test]
    fn update_rolls_back_deletion_when_replacement_insert_fails() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let original = HMem::new_fixture("entity", "fact", serde_json::json!("old"), WebID::new());
        store.insert(&original)?;
        store.driver().execute_batch(
            "CREATE TRIGGER reject_replacement BEFORE INSERT ON hmems
             BEGIN SELECT RAISE(ABORT, 'injected replacement failure'); END;",
        )?;

        let error = store
            .update(&original.id, serde_json::json!("replacement"), 0.7)
            .expect_err("the injected insert failure must reach the caller");
        assert!(error.to_string().contains("injected replacement failure"));
        assert_eq!(store.count()?, 1);
        let retained = store
            .get_by_id(&original.id)?
            .ok_or_else(|| anyhow::anyhow!("failed update deleted the original"))?;
        assert_eq!(retained.value, original.value);
        assert_eq!(retained.confidence, original.confidence);
        assert_eq!(retained.observed_at, original.observed_at);
        assert_eq!(retained.recalled_at, original.recalled_at);
        Ok(())
    }

    /// `HMemStore::update` must hold the write lock before its metadata read.
    /// Under DEFERRED behavior the SELECT opens a WAL read snapshot and the
    /// DELETE then upgrades it; any sibling commit in that window returns
    /// SQLITE_BUSY_SNAPSHOT immediately — busy_timeout cannot retry a stale
    /// snapshot. That was the live "h_mem update failed: database(other):
    /// database is locked" failure class on the kanban board (parallel card
    /// writes, the regulation connector, concurrent sessions). The trap needs
    /// real WAL semantics across pooled connections, so this runs against a
    /// file-backed pool, not the in-memory driver.
    #[test]
    fn concurrent_updates_on_a_wal_pool_do_not_fail_with_stale_snapshot_busy() -> anyhow::Result<()>
    {
        let (_directory, path) = file_backed_schema_db("concurrent-update.sqlite", None)?;
        let pool = r2d2::Pool::builder().max_size(8).build(
            crate::SqliteConnectionManager::file(&path).with_init(crate::init_wal_pragmas),
        )?;
        let store = HMemStore::from_driver(Arc::new(SqliteDriver::new(pool)));

        const WRITERS: usize = 8;
        const ROUNDS: usize = 25;
        let owner = WebID::new();
        let failures: Vec<String> = std::thread::scope(|scope| {
            let store = &store;
            let owner = &owner;
            let mut handles = Vec::new();
            for writer in 0..WRITERS {
                handles.push(scope.spawn(move || {
                    let mut failures = Vec::new();
                    for round in 0..ROUNDS {
                        let record = HMem::new_fixture(
                            &format!("concurrent:{writer}"),
                            "fact",
                            serde_json::json!(round),
                            *owner,
                        );
                        if let Err(error) = store.insert(&record) {
                            failures.push(format!("insert {writer}/{round}: {error}"));
                            continue;
                        }
                        if let Err(error) =
                            store.update(&record.id, serde_json::json!(round + 1000), 0.7)
                        {
                            failures.push(format!("update {writer}/{round}: {error}"));
                        }
                    }
                    failures
                }));
            }
            handles
                .into_iter()
                .flat_map(|handle| handle.join().expect("writer thread panicked"))
                .collect()
        });
        assert!(
            failures.is_empty(),
            "concurrent updates must not fail under WAL contention: {failures:#?}"
        );
        Ok(())
    }

    /// expect: Prefix deletion treats wildcards and case as literal entity identity.
    /// [P1] Motivating: deleting one corpus must not delete a similarly named corpus.
    #[test]
    fn delete_prefix_matches_literal_entities() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        for prefix in ["corpus:a_", "corpus:a%", "corpus:a\\", "Corpus:Case"] {
            let target = HMem::new_fixture(
                &format!("{prefix}:target"),
                "fact",
                serde_json::json!(1),
                WebID::new(),
            );
            let retained = HMem::new_fixture(
                "corpus:ab:retained",
                "fact",
                serde_json::json!(2),
                WebID::new(),
            );
            let lower = HMem::new_fixture(
                "corpus:case:retained",
                "fact",
                serde_json::json!(3),
                WebID::new(),
            );
            for memory in [&target, &retained, &lower] {
                if crate::is_canonical_entity_key(memory.entity.as_str()) {
                    store.insert(memory)?;
                } else {
                    insert_legacy(&store, memory)?;
                }
            }
            assert_eq!(
                store.delete_by_entity_prefix_with_entities(prefix)?.0,
                1,
                "{prefix}"
            );
            assert!(store.get_by_id(&target.id)?.is_none());
            assert!(store.get_by_id(&retained.id)?.is_some());
            assert!(store.get_by_id(&lower.id)?.is_some());
        }
        Ok(())
    }

    #[test]
    fn deletion_removes_rows_without_hiding_them() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let owner = WebID::new();
        let first = HMem::new_fixture("thread:first", "chunk:0", serde_json::json!("one"), owner);
        let second = HMem::new_fixture("thread:second", "chunk:0", serde_json::json!("two"), owner);
        let retained = HMem::new_fixture("knowledge", "fact", serde_json::json!("lesson"), owner);
        for memory in [&first, &second, &retained] {
            store.insert(memory)?;
        }
        store.delete_by_id(&first.id)?;
        assert!(store.get_by_id(&first.id)?.is_none());
        assert_eq!(store.delete_by_entity_prefix_with_entities("thread:")?.0, 1);
        assert_eq!(store.delete_by_entity_prefix_with_entities("thread:")?.0, 0);
        let raw_count = store
            .driver()
            .query_optional("SELECT count(*) FROM hmems", &[])?
            .ok_or_else(|| anyhow::anyhow!("missing count row"))?
            .get_int(0)?;
        assert_eq!(raw_count, 1);
        assert!(store.get_by_id(&retained.id)?.is_some());
        Ok(())
    }

    #[test]
    fn conditional_batch_insert_reports_commit_and_missing_key() -> anyhow::Result<()> {
        let store = HMemStore::from_driver(SqliteDriver::in_memory_driver());
        let owner = WebID::new();
        let parent = HMem::new_fixture("kanban:board", "board-1", serde_json::json!({}), owner);
        store.insert(&parent)?;

        let child = HMem::new_fixture("kanban:task", "task-1", serde_json::json!({}), owner);
        let inserted = store.insert_batch_if_key_exists_atomic(
            &[child],
            &EntityRef::from("kanban:board"),
            "board-1",
        )?;
        assert!(inserted, "a present required key commits the batch");
        assert_eq!(
            store
                .query_by_entity(&EntityRef::from("kanban:task"))?
                .len(),
            1
        );

        let orphan = HMem::new_fixture("kanban:task", "task-2", serde_json::json!({}), owner);
        let inserted = store.insert_batch_if_key_exists_atomic(
            &[orphan],
            &EntityRef::from("kanban:board"),
            "missing-board",
        )?;
        assert!(!inserted, "an absent required key writes nothing");
        assert_eq!(
            store
                .query_by_entity(&EntityRef::from("kanban:task"))?
                .len(),
            1
        );
        Ok(())
    }
}
