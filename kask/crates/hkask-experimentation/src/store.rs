//! SQLCipher-backed experiment registry (§P8.4).
//!
//! One database per server (the per-agent default under the hKask data dir,
//! overridable via `HKASK_EXPERIMENTATION_DB`), opened through the canonical
//! passphrase chain. The registry is the record of record from day one —
//! there is no legacy-import path (§P8.7-Q5).
//!
//! Replay convergence: `experiment_propose` and `variant_register` mint
//! server-side identity, so an interrupted-then-retried call could duplicate
//! a registry row. Optional caller-supplied keys converge those replays onto
//! the existing record (a `UNIQUE` index plus `INSERT OR IGNORE` — the same
//! single-statement-atomicity shape as the kata-kanban replay store).

use std::sync::Arc;

use hkask_storage::database::driver::{DatabaseDriver, TransactionOps};
use hkask_storage::database::types::DbError;
use hkask_storage::database::value::{DbRow, DbValue};
use sha2::{Digest, Sha256};

/// Maximum variant-ancestry walk before a parent cycle is suspected.
const MAX_VARIANT_ANCESTRY: usize = 128;

/// Column order for every `dispatch_receipts` read.
const DISPATCH_COLUMNS: &str = "id, experiment_id, variant_id, step_id, request_digest, \
     destination, requested_model, mode, status, reported_model, result_text, error, run_count, \
     created_at, prompt_tokens, completion_tokens, total_tokens, usage_reported";

/// Total runs spent against an experiment's budget across all three ledgers
/// (fitness records, final evaluations, and dispatch receipts). Shared so no
/// write path can omit a ledger and let a reservation bypass the ceiling.
const USED_RUNS_SQL: &str = "SELECT COALESCE((SELECT SUM(run_count) FROM fitness_records \
     WHERE experiment_id = ?1), 0) + COALESCE((SELECT SUM(run_count) \
     FROM final_evaluations WHERE experiment_id = ?1), 0) + \
     COALESCE((SELECT SUM(run_count) FROM dispatch_receipts \
     WHERE experiment_id = ?1), 0)";

fn ensure_columns(
    driver: &dyn DatabaseDriver,
    table: &str,
    columns: &[(&str, &str)],
) -> Result<(), DbError> {
    let existing = driver.query(&format!("PRAGMA table_info({table})"), &[])?;
    for (name, definition) in columns {
        if !existing
            .iter()
            .any(|row| row.get_str(1).ok() == Some(*name))
        {
            driver.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {name} {definition}"),
                &[],
            )?;
        }
    }
    Ok(())
}

fn check_budget_in_tx(
    tx: &dyn TransactionOps,
    experiment_id: &str,
    experiment_param: &[DbValue],
    run_count: u64,
    ceiling: u64,
) -> Result<Option<ExperimentationError>, DbError> {
    let recorded = tx
        .query_optional(USED_RUNS_SQL, experiment_param)?
        .map(|row| row.get_int(0))
        .transpose()?
        .unwrap_or(0);
    let recorded = u64::try_from(recorded)
        .map_err(|_| DbError::Database("negative recorded run total".to_string()))?;
    let would_be_total = recorded.checked_add(run_count);
    if would_be_total.is_none_or(|total| total > ceiling) {
        return Ok(Some(ExperimentationError::BudgetExhausted(
            experiment_id.to_string(),
            would_be_total.unwrap_or(u64::MAX),
            ceiling,
        )));
    }
    Ok(None)
}

use crate::read_model::{ExperimentReadModel, PriorOutcomeView};
use crate::reliability::{ReliabilityAssessment, ReliabilitySettings, classify_selection_fossil};
use crate::types::{
    DispatchReceipt, DispatchTokenUsage, DisqualifierOutcome, ExperimentBlockReason,
    ExperimentHealth, ExperimentRecord, ExperimentStatus, ExperimentSummary, ExperimentationError,
    ExperimentationHealthSnapshot, FinalEvaluationRecord, FitnessKind, FitnessRecord,
    MeasurementStage, Prediction, RUBRIC_KIND_DISQUALIFIER, ResolutionToken, Rubric,
    ScientificHeadroom, ScientificOutcome, SealRecord, SelectionRecord, VARIANT_ROLE_ABLATION,
    VARIANT_ROLE_BASELINE, VARIANT_ROLES, VariantRecord, validate_eval_set_size,
};

/// Read-only preview of whether a dispatch step would be admitted under the
/// same status, seal/baseline, and checked budget rules that `reserve_dispatch`
/// enforces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchAdmissionPreview {
    pub used_runs: u64,
    pub remaining_runs: u64,
    pub dispatch_allowed: bool,
}

/// Shared status and seal/baseline admission gate for both
/// `preview_dispatch_admission` (`dry_run`) and `reserve_dispatch`.
fn check_dispatch_gate(
    experiment_id: &str,
    status: ExperimentStatus,
    sealed: bool,
    variant_role: &str,
) -> Result<(), ExperimentationError> {
    if status == ExperimentStatus::Resolved {
        return Err(ExperimentationError::ExperimentResolved(
            experiment_id.to_string(),
        ));
    }
    if !sealed && variant_role != VARIANT_ROLE_BASELINE {
        return Err(ExperimentationError::DispatchRequiresBaseline(
            experiment_id.to_string(),
        ));
    }
    Ok(())
}

/// Serialize a column value as canonical JSON text. `?Sized` admits slice
/// references (`&[Rubric]`) alongside owned values.
fn value_column<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, ExperimentationError> {
    serde_json::to_string(value)
        .map_err(|error| ExperimentationError::Serialization(error.to_string()))
}

/// Optional key columns: an absent key is NULL (SQLite treats NULLs as
/// distinct in UNIQUE indexes, so convergence applies only when a key is
/// actually supplied).
fn text_or_null(value: Option<&str>) -> DbValue {
    value
        .map(|text| DbValue::Text(text.to_string()))
        .unwrap_or(DbValue::Null)
}

/// Read an optional TEXT column (NULL or missing value → None).
fn optional_text(row: &DbRow, idx: usize) -> Option<String> {
    row.get_str(idx).ok().map(str::to_string)
}

/// Read an optional `block_reason` TEXT column, refusing unknown wire values.
fn optional_block_reason(
    row: &DbRow,
    idx: usize,
) -> Result<Option<ExperimentBlockReason>, ExperimentationError> {
    match row.get_str(idx) {
        Ok(raw) => ExperimentBlockReason::from_db(raw).map(Some),
        Err(_) => Ok(None),
    }
}

/// Validate an optional `expected_progress_interval_days` value: positive and
/// representable as SQLite INTEGER (`i64`).
fn interval_db_value(days: Option<u64>) -> Result<DbValue, ExperimentationError> {
    match days {
        None => Ok(DbValue::Null),
        Some(0) => Err(ExperimentationError::InvalidExpectedProgressInterval(0)),
        Some(value) => i64::try_from(value)
            .map(DbValue::Integer)
            .map_err(|_| ExperimentationError::InvalidExpectedProgressInterval(value)),
    }
}

/// Read an optional JSON column. A NULL or absent cell reads as `None`; a
/// present cell is parsed and a malformed value surfaces as a serialization
/// error rather than a silent `None` (the silent-fallback trap). The typed
/// scientific fields (`design_spec`, `scientific_headroom`) are optional.
fn optional_json<T: serde::de::DeserializeOwned>(
    row: &DbRow,
    idx: usize,
) -> Result<Option<T>, ExperimentationError> {
    match row.get_str(idx) {
        Ok(text) => serde_json::from_str(text).map(Some).map_err(|error| {
            ExperimentationError::Serialization(format!("JSON column {idx}: {error}"))
        }),
        Err(_) => Ok(None),
    }
}

/// Read an optional INTEGER column as u64. NULL or an absent cell reads as
/// `None`; a negative value surfaces as a serialization error rather than a
/// silently-normalized zero.
fn optional_int(row: &DbRow, idx: usize) -> Result<Option<u64>, ExperimentationError> {
    match row.get_int(idx) {
        Ok(value) => u64::try_from(value).map(Some).map_err(|_| {
            ExperimentationError::Serialization(format!("negative integer at column {idx}"))
        }),
        Err(_) => Ok(None),
    }
}

/// Read an optional INTEGER column as u32, preserving NULL as `None`.
fn optional_u32(row: &DbRow, idx: usize) -> Result<Option<u32>, ExperimentationError> {
    optional_int(row, idx)?
        .map(|value| {
            u32::try_from(value).map_err(|_| {
                ExperimentationError::Serialization(format!(
                    "integer at column {idx} exceeds the u32 range"
                ))
            })
        })
        .transpose()
}

/// Read a required INTEGER column as u64 — a value outside the u64 range
/// (negative on read, or wrapped by a legacy write) surfaces as a
/// serialization error, never as a silently-normalized zero.
fn required_int(row: &DbRow, idx: usize) -> Result<u64, ExperimentationError> {
    let value = row.get_int(idx).map_err(ExperimentationError::from)?;
    u64::try_from(value).map_err(|_| {
        ExperimentationError::Serialization(format!("negative integer at column {idx}"))
    })
}

/// Convert a u64 budget/run count to the DbValue::Integer storage range —
/// values above i64::MAX are rejected, never wrapped by an unchecked cast
/// (a wrapped negative ceiling reads as an unspent budget forever: the
/// budget refusal and the stuck-running sensor fail together). Callers
/// validate the range at the tool boundary; this is the defensive floor
/// under any caller that skips it.
fn db_int(value: u64) -> Result<DbValue, ExperimentationError> {
    i64::try_from(value).map(DbValue::Integer).map_err(|_| {
        ExperimentationError::Serialization(format!(
            "integer {value} exceeds the i64 storage range"
        ))
    })
}

/// Input declaration for [`ExperimentationStore::propose_experiment`] (EX-17
/// item 7: replaces 13 positional arguments).
pub struct ExperimentProposal<'a> {
    pub hypothesis: &'a str,
    pub layer: &'a str,
    pub genotype_refs: &'a [String],
    pub eval_set: &'a serde_json::Value,
    pub fitness_fn: &'a str,
    pub noise_band: &'a serde_json::Value,
    pub rubrics: &'a [Rubric],
    pub prediction: &'a Prediction,
    pub budget: &'a serde_json::Value,
    pub max_runs: u64,
    pub linked_goal_id: Option<&'a str>,
    pub continues_experiment_id: Option<&'a str>,
    pub expected_progress_interval_days: Option<u64>,
    pub block_reason: Option<ExperimentBlockReason>,
    pub experiment_key: Option<&'a str>,
    pub design_spec: Option<&'a serde_json::Value>,
}

/// The shared filter construction behind `population` and
/// `population_summaries`. The two methods keep their own projections.
struct PopulationFilter {
    where_clause: String,
    params: Vec<DbValue>,
}

fn population_filter(
    layer: Option<&str>,
    status: Option<&str>,
    created_since: Option<&str>,
) -> PopulationFilter {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<DbValue> = Vec::new();
    if let Some(layer) = layer {
        params.push(DbValue::Text(layer.to_string()));
        clauses.push(format!("layer = ?{}", params.len()));
    }
    if let Some(status) = status {
        params.push(DbValue::Text(status.to_string()));
        clauses.push(format!("status = ?{}", params.len()));
    }
    if let Some(created_since) = created_since {
        params.push(DbValue::Text(created_since.to_string()));
        clauses.push(format!("created_at >= ?{}", params.len()));
    }
    let where_clause = if clauses.is_empty() {
        "1 = 1".to_string()
    } else {
        clauses.join(" AND ")
    };
    PopulationFilter {
        where_clause,
        params,
    }
}

/// Strip `max_runs` from the stored `budget` JSON object so the run ceiling
/// lives solely in the `max_runs` column (EX-17 item 3). Non-object values and
/// all other budget metadata keys pass through unchanged.
fn strip_max_runs_from_budget(budget: &serde_json::Value) -> serde_json::Value {
    match budget.as_object() {
        Some(map) if map.contains_key("max_runs") => {
            let mut stripped = map.clone();
            stripped.remove("max_runs");
            serde_json::Value::Object(stripped)
        }
        _ => budget.clone(),
    }
}

fn experiment_status(row: &DbRow, index: usize) -> Result<ExperimentStatus, ExperimentationError> {
    row.get_str(index)?
        .parse()
        .map_err(ExperimentationError::Serialization)
}

fn experiment_from_row(row: &DbRow) -> Result<ExperimentRecord, ExperimentationError> {
    Ok(ExperimentRecord {
        id: row.get_str(0)?.to_string(),
        hypothesis: row.get_str(1)?.to_string(),
        layer: row.get_str(2)?.to_string(),
        genotype_refs: row.get_json(3)?,
        eval_set: row.get_json(4)?,
        eval_set_size: optional_int(row, 15)?,
        eval_set_unit: optional_text(row, 16),
        fitness_fn: row.get_str(5)?.to_string(),
        noise_band: row.get_json(6)?,
        prediction: row.get_json(7)?,
        budget: row.get_json(8)?,
        max_runs: required_int(row, 11)?,
        linked_goal_id: optional_text(row, 12),
        rubrics: row.get_json(13)?,
        design_spec: optional_json(row, 14)?,
        status: experiment_status(row, 9)?,
        created_at: row.get_str(10)?.to_string(),
        continues_experiment_id: optional_text(row, 17),
        expected_progress_interval_days: optional_int(row, 18)?,
        block_reason: optional_block_reason(row, 19)?,
    })
}

fn dispatch_from_row(row: &DbRow) -> Result<DispatchReceipt, ExperimentationError> {
    Ok(DispatchReceipt {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        variant_id: row.get_str(2)?.to_string(),
        step_id: row.get_str(3)?.to_string(),
        request_digest: row.get_str(4)?.to_string(),
        destination: row.get_str(5)?.to_string(),
        requested_model: row.get_str(6)?.to_string(),
        mode: row.get_str(7)?.to_string(),
        status: row.get_str(8)?.to_string(),
        reported_model: optional_text(row, 9),
        result_text: optional_text(row, 10),
        error: optional_text(row, 11),
        run_count: required_int(row, 12)?,
        prompt_tokens: optional_u32(row, 14)?,
        completion_tokens: optional_u32(row, 15)?,
        total_tokens: optional_u32(row, 16)?,
        usage_reported: required_int(row, 17)? != 0,
        created_at: row.get_str(13)?.to_string(),
    })
}

fn variant_from_row(row: &DbRow) -> Result<VariantRecord, ExperimentationError> {
    Ok(VariantRecord {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        genotype_config: row.get_json(2)?,
        parent_variant_id: optional_text(row, 3),
        created_at: row.get_str(4)?.to_string(),
        role: row.get_str(5)?.to_string(),
    })
}

fn fitness_from_row(row: &DbRow) -> Result<FitnessRecord, ExperimentationError> {
    let seal_id = optional_text(row, 7);
    let stage = match optional_text(row, 9) {
        Some(stored) => stored.parse::<MeasurementStage>().map_err(|_| {
            ExperimentationError::Serialization(format!(
                "unknown stored measurement stage {stored:?}"
            ))
        })?,
        None => MeasurementStage::from_legacy_seal(seal_id.as_deref()),
    };
    Ok(FitnessRecord {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        variant_id: row.get_str(2)?.to_string(),
        runs: row.get_json(3)?,
        run_count: required_int(row, 5)?,
        scores: row.get_json(4)?,
        seal_id,
        stage,
        declared_assumptions: row.get_json(8)?,
        created_at: row.get_str(6)?.to_string(),
    })
}

fn selection_from_row(row: &DbRow) -> Result<SelectionRecord, ExperimentationError> {
    let verdict_text = row.get_str(2)?;
    let scientific_text = optional_text(row, 7);
    // The stored pair is the fossil of the typed resolution: a scientific
    // outcome always carries its own token in `verdict`, while a legacy
    // verdict has no `scientific_outcome`. A mismatch is a corrupt row, not
    // a resolution the registry can represent.
    let verdict = match scientific_text.as_deref() {
        Some(outcome_text) => {
            let outcome = outcome_text.parse::<ScientificOutcome>().map_err(|_| {
                ExperimentationError::InvalidStoredSelection(format!(
                    "scientific_outcome {outcome_text:?} is not a known outcome"
                ))
            })?;
            if verdict_text != outcome.as_str() {
                return Err(ExperimentationError::InvalidStoredSelection(format!(
                    "verdict {verdict_text:?} does not match scientific_outcome {outcome_text:?}"
                )));
            }
            ResolutionToken::Scientific(outcome)
        }
        None => match verdict_text {
            "selected" => ResolutionToken::Selected,
            "rejected" => ResolutionToken::Rejected,
            other => {
                return Err(ExperimentationError::InvalidStoredSelection(format!(
                    "verdict {other:?} has no scientific_outcome"
                )));
            }
        },
    };
    Ok(SelectionRecord {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        verdict,
        selected_variant_id: optional_text(row, 3),
        reject_reasons: row.get_json(4)?,
        algedonic_reference: optional_text(row, 5),
        scientific_outcome: verdict.scientific_outcome(),
        rubric_outcomes: row.get_json(8)?,
        created_at: row.get_str(6)?.to_string(),
    })
}

fn seal_from_row(row: &DbRow) -> Result<SealRecord, ExperimentationError> {
    let pass_rate = optional_text(row, 5)
        .map(|text| {
            text.parse::<f64>().map_err(|error| {
                ExperimentationError::Serialization(format!("baseline_pass_rate column: {error}"))
            })
        })
        .transpose()?;
    Ok(SealRecord {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        fingerprint: row.get_str(2)?.to_string(),
        baseline_variant_id: row.get_str(3)?.to_string(),
        baseline_fitness_ids: row.get_json(4)?,
        baseline_pass_rate: pass_rate,
        created_at: row.get_str(6)?.to_string(),
        scientific_headroom: optional_json(row, 7)?,
    })
}

fn final_eval_from_row(row: &DbRow) -> Result<FinalEvaluationRecord, ExperimentationError> {
    Ok(FinalEvaluationRecord {
        id: row.get_str(0)?.to_string(),
        experiment_id: row.get_str(1)?.to_string(),
        variant_id: row.get_str(2)?.to_string(),
        seal_id: row.get_str(3)?.to_string(),
        stage: MeasurementStage::HeldOut,
        runs: row.get_json(4)?,
        run_count: required_int(row, 5)?,
        scores: row.get_json(6)?,
        created_at: row.get_str(7)?.to_string(),
    })
}

/// What a fitness record or final evaluation is checked against inside its
/// write transaction (`ExperimentationStore::insert_record`).
struct RecordWrite<'a> {
    experiment_id: &'a str,
    /// The caller's checks saw no seal: a baseline's measurement before the
    /// seal. Refused if a seal has landed since.
    unsealed: bool,
    runs: &'a [String],
    run_count: u64,
    ceiling: u64,
    /// A final evaluation's refs must be absent from every record of the
    /// experiment and must not repeat. A fitness record's refs must be
    /// absent from every final evaluation.
    final_evaluation: bool,
}

/// One dispatch reservation request. The server computes the digest and
/// destination; the store owns the budget check and the durable receipt.
#[derive(Debug, Clone, Copy)]
pub struct DispatchReservation<'a> {
    pub experiment_id: &'a str,
    pub variant_id: &'a str,
    pub step_id: &'a str,
    pub request_digest: &'a str,
    pub destination: &'a str,
    pub requested_model: &'a str,
    pub mode: &'a str,
    pub run_count: u64,
}

/// The outcome of a reservation: a new receipt, or the existing receipt for
/// the same experiment/variant/step (a replay — no budget spent twice).
pub enum DispatchReservationOutcome {
    Reserved(DispatchReceipt),
    Existing(DispatchReceipt),
}

pub struct ExperimentationStore {
    driver: Arc<dyn DatabaseDriver>,
}

impl ExperimentationStore {
    /// Build the store over an existing driver, creating the schema if
    /// needed. Takes a driver rather than a path so the store shares the
    /// server's durability domain (and its encryption).
    pub fn with_driver(driver: Arc<dyn DatabaseDriver>) -> Result<Self, DbError> {
        driver.execute_batch(
            "CREATE TABLE IF NOT EXISTS experiments (\
                 id TEXT PRIMARY KEY, \
                 experiment_key TEXT UNIQUE, \
                 hypothesis TEXT NOT NULL, \
                 layer TEXT NOT NULL, \
                 genotype_refs TEXT NOT NULL, \
                 eval_set TEXT NOT NULL, \
                 eval_set_size INTEGER, \
                 eval_set_unit TEXT, \
                 fitness_fn TEXT NOT NULL, \
                 noise_band TEXT NOT NULL, \
                 prediction TEXT NOT NULL, \
                 budget TEXT NOT NULL, \
                 max_runs INTEGER NOT NULL, \
                 linked_goal_id TEXT, \
                 rubrics TEXT NOT NULL, \
                 design_spec TEXT, \
                 status TEXT NOT NULL, \
                 created_at TEXT NOT NULL, \
                 continues_experiment_id TEXT, \
                 expected_progress_interval_days INTEGER, \
                 block_reason TEXT \
             ); \
             CREATE TABLE IF NOT EXISTS variants (\
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 variant_key TEXT, \
                 genotype_config TEXT NOT NULL, \
                 parent_variant_id TEXT, \
                 role TEXT NOT NULL, \
                 created_at TEXT NOT NULL, \
                 UNIQUE (experiment_id, variant_key) \
             ); \
             CREATE TABLE IF NOT EXISTS fitness_records (\
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 variant_id TEXT NOT NULL, \
                 runs TEXT NOT NULL, \
                 scores TEXT NOT NULL, \
                 run_count INTEGER NOT NULL, \
                 seal_id TEXT, \
                 declared_assumptions TEXT NOT NULL DEFAULT '[]', \
                 created_at TEXT NOT NULL, \
                 stage TEXT \
             ); \
             CREATE TABLE IF NOT EXISTS selection_records (\
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 verdict TEXT NOT NULL, \
                 selected_variant_id TEXT, \
                 reject_reasons TEXT NOT NULL, \
                 algedonic_reference TEXT, \
                 created_at TEXT NOT NULL, \
                 scientific_outcome TEXT, \
                 rubric_outcomes TEXT NOT NULL DEFAULT '[]' \
             ); \
            CREATE TABLE IF NOT EXISTS seals (\
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL UNIQUE, \
                 fingerprint TEXT NOT NULL, \
                 baseline_variant_id TEXT NOT NULL, \
                 baseline_fitness_ids TEXT NOT NULL, \
                 baseline_pass_rate TEXT, \
                 created_at TEXT NOT NULL, \
                 scientific_headroom TEXT \
             ); \
            CREATE TABLE IF NOT EXISTS final_evaluations (\
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 variant_id TEXT NOT NULL, \
                 seal_id TEXT NOT NULL, \
                 runs TEXT NOT NULL, \
                 run_count INTEGER NOT NULL, \
                 scores TEXT NOT NULL, \
                 created_at TEXT NOT NULL \
             ); \
             CREATE TABLE IF NOT EXISTS dispatch_receipts ( \
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 variant_id TEXT NOT NULL, \
                 step_id TEXT NOT NULL, \
                 request_digest TEXT NOT NULL, \
                 destination TEXT NOT NULL, \
                 requested_model TEXT NOT NULL, \
                 mode TEXT NOT NULL, \
                 status TEXT NOT NULL, \
                 reported_model TEXT, \
                 result_text TEXT, \
                 error TEXT, \
                 run_count INTEGER NOT NULL, \
                 created_at TEXT NOT NULL, \
                 prompt_tokens INTEGER, \
                 completion_tokens INTEGER, \
                 total_tokens INTEGER, \
                 usage_reported INTEGER NOT NULL DEFAULT 0, \
                 UNIQUE (experiment_id, variant_id, step_id) \
             ); \
             CREATE INDEX IF NOT EXISTS variants_by_experiment ON variants(experiment_id); \
             CREATE INDEX IF NOT EXISTS fitness_by_variant ON fitness_records(variant_id); \
             CREATE INDEX IF NOT EXISTS selection_by_experiment ON selection_records(experiment_id); \
             CREATE INDEX IF NOT EXISTS dispatch_by_experiment ON dispatch_receipts(experiment_id)",
        )?;
        ensure_columns(
            driver.as_ref(),
            "fitness_records",
            &[
                ("declared_assumptions", "TEXT NOT NULL DEFAULT '[]'"),
                ("stage", "TEXT"),
            ],
        )?;
        ensure_columns(
            driver.as_ref(),
            "selection_records",
            &[("rubric_outcomes", "TEXT NOT NULL DEFAULT '[]'")],
        )?;
        // Task 52a39301: additive guarded columns for the verified eval-set
        // size/unit. Existing rows stay NULL (unknown); there is no backfill
        // and no inference from the heterogeneous eval_set payload.
        ensure_columns(
            driver.as_ref(),
            "experiments",
            &[
                ("eval_set_size", "INTEGER"),
                ("eval_set_unit", "TEXT"),
                ("continues_experiment_id", "TEXT"),
                ("expected_progress_interval_days", "INTEGER"),
                ("block_reason", "TEXT"),
            ],
        )?;
        // Additive dispatch-usage columns. Existing rows stay NULL/false:
        // absence is not zero, and no token counts are backfilled.
        ensure_columns(
            driver.as_ref(),
            "dispatch_receipts",
            &[
                ("prompt_tokens", "INTEGER"),
                ("completion_tokens", "INTEGER"),
                ("total_tokens", "INTEGER"),
                ("usage_reported", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        Ok(Self { driver })
    }

    // ── Experiments ────────────────────────────────────────────────────

    /// Register an experiment. When `experiment_key` is supplied and already
    /// present, the existing experiment is returned (replay convergence).
    pub fn propose_experiment(
        &self,
        proposal: ExperimentProposal<'_>,
    ) -> Result<ExperimentRecord, ExperimentationError> {
        let ExperimentProposal {
            hypothesis,
            layer,
            genotype_refs,
            eval_set,
            fitness_fn,
            noise_band,
            rubrics,
            prediction,
            budget,
            max_runs,
            linked_goal_id,
            continues_experiment_id,
            expected_progress_interval_days,
            block_reason,
            experiment_key,
            design_spec,
        } = proposal;
        if continues_experiment_id.is_some_and(|parent| parent.trim().is_empty()) {
            return Err(ExperimentationError::BlankOptional(
                "continues_experiment_id",
            ));
        }
        let interval_value = interval_db_value(expected_progress_interval_days)?;
        let stored_budget = strip_max_runs_from_budget(budget);
        let eval_set_declaration = validate_eval_set_size(eval_set)?;
        let id = format!("exp_{}", uuid::Uuid::new_v4().simple());
        if let Some(parent) = continues_experiment_id {
            if parent == id {
                return Err(ExperimentationError::ContinuationNotFound(
                    parent.to_string(),
                ));
            }
            self.experiment_by_id(parent).map_err(|error| match error {
                ExperimentationError::ExperimentNotFound(_) => {
                    ExperimentationError::ContinuationNotFound(parent.to_string())
                }
                other => other,
            })?;
        }
        let created_at = chrono::Utc::now().to_rfc3339();
        let inserted = self.driver.execute(
            "INSERT OR IGNORE INTO experiments \
             (id, experiment_key, hypothesis, layer, genotype_refs, eval_set, \
              eval_set_size, eval_set_unit, fitness_fn, noise_band, prediction, budget, \
              max_runs, linked_goal_id, rubrics, design_spec, status, created_at, \
              continues_experiment_id, expected_progress_interval_days, block_reason) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
            &[
                DbValue::Text(id.clone()),
                text_or_null(experiment_key),
                DbValue::Text(hypothesis.to_string()),
                DbValue::Text(layer.to_string()),
                DbValue::Text(value_column(&genotype_refs)?),
                DbValue::Text(value_column(eval_set)?),
                eval_set_declaration
                    .as_ref()
                    .map(|(size, _)| db_int(*size))
                    .transpose()?
                    .unwrap_or(DbValue::Null),
                eval_set_declaration
                    .as_ref()
                    .map(|(_, unit)| DbValue::Text(unit.clone()))
                    .unwrap_or(DbValue::Null),
                DbValue::Text(fitness_fn.to_string()),
                DbValue::Text(value_column(noise_band)?),
                DbValue::Text(value_column(prediction)?),
                DbValue::Text(value_column(&stored_budget)?),
                db_int(max_runs)?,
                text_or_null(linked_goal_id),
                DbValue::Text(value_column(rubrics)?),
                design_spec
                    .map(value_column)
                    .transpose()?
                    .map(DbValue::Text)
                    .unwrap_or(DbValue::Null),
                DbValue::Text(ExperimentStatus::Proposed.as_str().to_string()),
                DbValue::Text(created_at),
                text_or_null(continues_experiment_id),
                interval_value,
                text_or_null(block_reason.map(ExperimentBlockReason::as_str)),
            ],
        )?;
        if inserted == 0 {
            // Converged on an existing experiment_key — replay convergence
            // is for IDENTICAL retries only: a different payload under the
            // same key is a typed refusal (dual-axis review Q3, matching
            // the seal path and kata-kanban's idempotency), never a silent
            // return of a record the caller believes was just revised.
            let key = experiment_key.ok_or_else(|| {
                ExperimentationError::Serialization(
                    "INSERT was ignored without an experiment_key — an unexpected \
                     constraint was violated"
                        .to_string(),
                )
            })?;
            let existing = self.experiment_by_key(key)?;
            // Compare stripped budget JSON so legacy rows written with
            // `max_runs` inside `budget` still converge on identical replay.
            let declaration_matches = existing.hypothesis == hypothesis
                && existing.layer == layer
                && existing.genotype_refs.as_slice() == genotype_refs
                && existing.eval_set == *eval_set
                && existing.fitness_fn == fitness_fn
                && existing.noise_band == *noise_band
                && value_column(&existing.prediction)? == value_column(prediction)?
                && strip_max_runs_from_budget(&existing.budget) == stored_budget
                && existing.max_runs == max_runs
                && existing.linked_goal_id.as_deref() == linked_goal_id
                && existing.continues_experiment_id.as_deref() == continues_experiment_id
                && existing.expected_progress_interval_days == expected_progress_interval_days
                && existing.block_reason == block_reason
                && value_column(&existing.rubrics)? == value_column(rubrics)?
                && existing.design_spec.as_ref() == design_spec;
            if declaration_matches {
                return Ok(existing);
            }
            return Err(ExperimentationError::ExperimentKeyDiffers(key.to_string()));
        }
        self.experiment_by_id(&id)
    }

    pub fn experiment_by_id(&self, id: &str) -> Result<ExperimentRecord, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, \
             noise_band, prediction, budget, status, created_at, max_runs, linked_goal_id, rubrics, \
             design_spec, eval_set_size, eval_set_unit, continues_experiment_id, \
             expected_progress_interval_days, block_reason \
             FROM experiments WHERE id = ?1",
            &[DbValue::Text(id.to_string())],
        )?;
        row.map(|row| experiment_from_row(&row))
            .transpose()?
            .ok_or_else(|| ExperimentationError::ExperimentNotFound(id.to_string()))
    }

    /// Update operational health metadata (`expected_progress_interval_days`
    /// and/or `block_reason`) on an unresolved experiment without altering its
    /// sealed scientific contract or status (card 47f4389c, Option B).
    pub fn set_health_metadata(
        &self,
        experiment_id: &str,
        expected_progress_interval_days: Option<Option<u64>>,
        block_reason: Option<Option<ExperimentBlockReason>>,
    ) -> Result<ExperimentRecord, ExperimentationError> {
        let existing = self.experiment_by_id(experiment_id)?;
        if existing.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        let next_interval =
            expected_progress_interval_days.unwrap_or(existing.expected_progress_interval_days);
        let next_block_reason = block_reason.unwrap_or(existing.block_reason);
        let interval_value = interval_db_value(next_interval)?;
        self.driver.execute(
            "UPDATE experiments \
             SET expected_progress_interval_days = ?1, block_reason = ?2 \
             WHERE id = ?3",
            &[
                interval_value,
                text_or_null(next_block_reason.map(ExperimentBlockReason::as_str)),
                DbValue::Text(experiment_id.to_string()),
            ],
        )?;
        self.experiment_by_id(experiment_id)
    }

    fn experiment_by_key(&self, key: &str) -> Result<ExperimentRecord, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, \
             noise_band, prediction, budget, status, created_at, max_runs, linked_goal_id, rubrics, \
             design_spec, eval_set_size, eval_set_unit, continues_experiment_id, \
             expected_progress_interval_days, block_reason \
             FROM experiments WHERE experiment_key = ?1",
            &[DbValue::Text(key.to_string())],
        )?;
        row.map(|row| experiment_from_row(&row))
            .transpose()?
            .ok_or_else(|| {
                ExperimentationError::ExperimentNotFound(format!("experiment_key {key}"))
            })
    }

    // ── Variants ───────────────────────────────────────────────────────

    /// Register a variant inside an experiment. The first variant moves the
    /// experiment to running. A resolved experiment refuses new variants.
    pub fn register_variant(
        &self,
        experiment_id: &str,
        genotype_config: &serde_json::Value,
        parent_variant_id: Option<&str>,
        role: &str,
        variant_key: Option<&str>,
    ) -> Result<VariantRecord, ExperimentationError> {
        if !VARIANT_ROLES.contains(&role) {
            return Err(ExperimentationError::UnknownVariantRole(role.to_string()));
        }
        if role == VARIANT_ROLE_ABLATION && parent_variant_id.is_none() {
            return Err(ExperimentationError::AblationWithoutParent);
        }
        self.experiment_by_id(experiment_id)?;
        // A keyed retry is answered from the key before any state check: the
        // first call may have registered the baseline or the experiment may
        // have resolved since, and neither makes the retry a new request.
        let replayed = |existing: VariantRecord, key: &str| {
            if existing.genotype_config == *genotype_config
                && existing.parent_variant_id.as_deref() == parent_variant_id
                && existing.role == role
            {
                Ok(existing)
            } else {
                Err(ExperimentationError::VariantKeyDiffers(key.to_string()))
            }
        };
        if let Some(key) = variant_key {
            if let Some(existing) = self.variant_by_key(experiment_id, key)? {
                return replayed(existing, key);
            }
        }
        // Variants are never deleted or moved, so the parent check needs no lock.
        if let Some(parent) = parent_variant_id {
            let parent_record = self.variant_by_id(parent)?;
            if parent_record.experiment_id != experiment_id {
                return Err(ExperimentationError::VariantNotInExperiment(
                    parent.to_string(),
                    experiment_id.to_string(),
                ));
            }
        }
        let id = format!("var_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        let genotype_column = value_column(genotype_config)?;
        // One write transaction holds the status check, the one-baseline
        // check, the insert and the proposed -> running flip: a concurrent
        // selection or second baseline cannot land between them, and a
        // failure cannot leave a variant on an experiment still `proposed`.
        let mut refusal = None;
        let mut inserted = 0;
        let transaction = self.driver.transaction(&mut |tx| {
            let experiment_key = [DbValue::Text(experiment_id.to_string())];
            // A concurrent call with the same key got here first: leave
            // `inserted` at 0 so the replay comparison below answers it.
            if let Some(key) = variant_key {
                let taken = tx.query_optional(
                    "SELECT 1 FROM variants WHERE experiment_id = ?1 AND variant_key = ?2",
                    &[
                        DbValue::Text(experiment_id.to_string()),
                        DbValue::Text(key.to_string()),
                    ],
                )?;
                if taken.is_some() {
                    return Ok(());
                }
            }
            let status = tx
                .query_optional("SELECT status FROM experiments WHERE id = ?1", &experiment_key)?
                .map(|row| row.get_str(0).map(str::to_string))
                .transpose()?;
            if status.as_deref() == Some(ExperimentStatus::Resolved.as_str()) {
                refusal = Some(ExperimentationError::ExperimentResolved(
                    experiment_id.to_string(),
                ));
                return Err(DbError::Database("registration refused".to_string()));
            }
            if role == VARIANT_ROLE_BASELINE {
                let baseline = tx.query_optional(
                    "SELECT id FROM variants WHERE experiment_id = ?1 AND role = ?2",
                    &[
                        DbValue::Text(experiment_id.to_string()),
                        DbValue::Text(VARIANT_ROLE_BASELINE.to_string()),
                    ],
                )?;
                if let Some(existing) = baseline {
                    refusal = Some(ExperimentationError::DuplicateBaseline(
                        experiment_id.to_string(),
                        existing.get_str(0)?.to_string(),
                    ));
                    return Err(DbError::Database("registration refused".to_string()));
                }
            }
            inserted = tx.execute(
                "INSERT OR IGNORE INTO variants \
                 (id, experiment_id, variant_key, genotype_config, parent_variant_id, role, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                &[
                    DbValue::Text(id.clone()),
                    DbValue::Text(experiment_id.to_string()),
                    text_or_null(variant_key),
                    DbValue::Text(genotype_column.clone()),
                    text_or_null(parent_variant_id),
                    DbValue::Text(role.to_string()),
                    DbValue::Text(created_at.clone()),
                ],
            )?;
            if inserted == 1 {
                tx.execute(
                    "UPDATE experiments SET status = ?2 WHERE id = ?1 AND status = ?3",
                    &[
                        DbValue::Text(experiment_id.to_string()),
                        DbValue::Text(ExperimentStatus::Running.as_str().to_string()),
                        DbValue::Text(ExperimentStatus::Proposed.as_str().to_string()),
                    ],
                )?;
            }
            Ok(())
        });
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        transaction?;
        if inserted == 0 {
            // The key was taken between the lookup above and the insert.
            let key = variant_key.ok_or_else(|| {
                ExperimentationError::Serialization(
                    "INSERT was ignored without a variant_key — an unexpected \
                     constraint was violated"
                        .to_string(),
                )
            })?;
            let existing = self.variant_by_key(experiment_id, key)?.ok_or_else(|| {
                ExperimentationError::Serialization(format!(
                    "variant_key {key} blocked the insert but names no variant"
                ))
            })?;
            return replayed(existing, key);
        }
        Ok(VariantRecord {
            id,
            experiment_id: experiment_id.to_string(),
            genotype_config: genotype_config.clone(),
            parent_variant_id: parent_variant_id.map(str::to_string),
            role: role.to_string(),
            created_at,
        })
    }

    pub fn variant_by_id(&self, id: &str) -> Result<VariantRecord, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, experiment_id, genotype_config, parent_variant_id, created_at, role \
             FROM variants WHERE id = ?1",
            &[DbValue::Text(id.to_string())],
        )?;
        row.map(|row| variant_from_row(&row))
            .transpose()?
            .ok_or_else(|| ExperimentationError::VariantNotFound(id.to_string()))
    }

    fn variant_by_key(
        &self,
        experiment_id: &str,
        key: &str,
    ) -> Result<Option<VariantRecord>, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, experiment_id, genotype_config, parent_variant_id, created_at, role \
             FROM variants WHERE experiment_id = ?1 AND variant_key = ?2",
            &[
                DbValue::Text(experiment_id.to_string()),
                DbValue::Text(key.to_string()),
            ],
        )?;
        row.map(|row| variant_from_row(&row)).transpose()
    }

    pub fn variants_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<Vec<VariantRecord>, ExperimentationError> {
        let rows = self.driver.query(
            "SELECT id, experiment_id, genotype_config, parent_variant_id, created_at, role \
             FROM variants WHERE experiment_id = ?1 ORDER BY created_at",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        rows.iter().map(variant_from_row).collect()
    }

    /// The variant's ancestry chain, oldest parent first, ending with the
    /// variant itself (§P8.1 lineage). Cycle-guarded: a malformed parent loop
    /// surfaces as an error, never an infinite walk.
    pub fn variant_ancestry(
        &self,
        variant_id: &str,
    ) -> Result<Vec<VariantRecord>, ExperimentationError> {
        let mut chain = Vec::new();
        let mut current = Some(variant_id.to_string());
        while let Some(id) = current {
            let variant = self.variant_by_id(&id)?;
            current = variant.parent_variant_id.clone();
            chain.push(variant);
            if chain.len() > MAX_VARIANT_ANCESTRY {
                return Err(ExperimentationError::Serialization(format!(
                    "variant ancestry exceeds {MAX_VARIANT_ANCESTRY} members — a parent cycle is suspected"
                )));
            }
        }
        chain.reverse();
        Ok(chain)
    }

    // ── Record writes ──────────────────────────────────────────────────

    /// Insert a fitness record or a final evaluation inside ONE write
    /// transaction that re-reads everything the insert depends on: the
    /// experiment is still open, the seal state is the one the caller
    /// checked, the run refs are not shared (see [`RecordWrite`]) and the
    /// run budget holds. The transaction takes the write lock at BEGIN, so
    /// two concurrent calls cannot both pass a check the other invalidates.
    fn insert_record(
        &self,
        write: RecordWrite<'_>,
        sql: &str,
        params: &[DbValue],
    ) -> Result<(), ExperimentationError> {
        let experiment = [DbValue::Text(write.experiment_id.to_string())];
        let refused = || DbError::Database("record refused".to_string());
        let mut refusal = None;
        let transaction = self.driver.transaction(&mut |tx| {
            let status = tx
                .query_optional("SELECT status FROM experiments WHERE id = ?1", &experiment)?
                .map(|row| row.get_str(0).map(str::to_string))
                .transpose()?;
            if status.as_deref() == Some(ExperimentStatus::Resolved.as_str()) {
                refusal = Some(ExperimentationError::ExperimentResolved(
                    write.experiment_id.to_string(),
                ));
                return Err(refused());
            }
            if write.unsealed {
                let seal = tx
                    .query_optional("SELECT id FROM seals WHERE experiment_id = ?1", &experiment)?;
                if let Some(seal) = seal {
                    refusal = Some(ExperimentationError::SealCitationMissing(
                        write.experiment_id.to_string(),
                        seal.get_str(0)?.to_string(),
                    ));
                    return Err(refused());
                }
            }
            let tables: &[&str] = if write.final_evaluation {
                &["final_evaluations", "fitness_records"]
            } else {
                &["final_evaluations"]
            };
            let mut recorded_refs = std::collections::HashSet::new();
            for table in tables {
                let rows = tx.query(
                    &format!("SELECT runs FROM {table} WHERE experiment_id = ?1"),
                    &experiment,
                )?;
                for row in rows {
                    recorded_refs.extend(row.get_json::<Vec<String>>(0)?);
                }
            }
            let mut overlap: Vec<String> = Vec::new();
            for run in write.runs {
                // A final evaluation also refuses a ref repeated inside the
                // call: `insert` is false for the second occurrence.
                let taken = if write.final_evaluation {
                    !recorded_refs.insert(run.clone())
                } else {
                    recorded_refs.contains(run)
                };
                if taken && !overlap.contains(run) {
                    overlap.push(run.clone());
                }
            }
            if !overlap.is_empty() {
                refusal = Some(ExperimentationError::RunRefsNotDisjoint(overlap));
                return Err(refused());
            }
            if let Some(budget_err) = check_budget_in_tx(
                tx,
                write.experiment_id,
                &experiment,
                write.run_count,
                write.ceiling,
            )? {
                refusal = Some(budget_err);
                return Err(refused());
            }
            tx.execute(sql, params)?;
            Ok(())
        });
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        transaction?;
        Ok(())
    }

    // ── Fitness ────────────────────────────────────────────────────────

    /// Append an immutable fitness record. Recorded report refs only —
    /// the caller asserts these name real harness/evaluator reports
    /// (§P8.3); the store validates shape and bookkeeping, not report
    /// authenticity. A resolved experiment refuses new fitness.
    ///
    /// §P8.9 step 2 (D-1: enforce): `run_count` is the number of rollouts the
    /// referenced reports cover; the store sums recorded run counts against
    /// the experiment's declared `max_runs` ceiling and refuses the record
    /// with a typed `BudgetExhausted` error — never a silent overshoot.
    pub fn record_fitness(
        &self,
        experiment_id: &str,
        variant_id: &str,
        runs: &[String],
        run_count: u64,
        scores: &serde_json::Value,
        seal_id: Option<&str>,
        declared_assumptions: &[String],
        kind: FitnessKind,
    ) -> Result<FitnessRecord, ExperimentationError> {
        if declared_assumptions.iter().any(|a| a.trim().is_empty()) {
            return Err(ExperimentationError::Empty("declared_assumptions entry"));
        }
        let experiment = self.experiment_by_id(experiment_id)?;
        if experiment.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        let variant = self.variant_by_id(variant_id)?;
        if variant.experiment_id != experiment_id {
            return Err(ExperimentationError::VariantNotInExperiment(
                variant_id.to_string(),
                experiment_id.to_string(),
            ));
        }
        // P2: the seal gates challenger measurement. Pre-seal, only the
        // baseline variant records fitness; post-seal, every record cites
        // the active seal.
        let active_seal = self.seal_for_experiment(experiment_id)?;
        let seal_column = match (active_seal.as_ref(), seal_id) {
            (Some(active), Some(cited)) => {
                if cited != active.id {
                    return Err(ExperimentationError::SealMismatch(
                        cited.to_string(),
                        active.id.clone(),
                    ));
                }
                Some(active.id.clone())
            }
            (Some(active), None) => {
                return Err(ExperimentationError::SealCitationMissing(
                    experiment_id.to_string(),
                    active.id.clone(),
                ));
            }
            (None, Some(_)) => {
                return Err(ExperimentationError::ExperimentNotSealed(
                    experiment_id.to_string(),
                ));
            }
            (None, None) => {
                if variant.role != VARIANT_ROLE_BASELINE {
                    return Err(ExperimentationError::ExperimentNotSealed(
                        experiment_id.to_string(),
                    ));
                }
                None
            }
        };
        let stage = match (seal_column.as_deref(), kind) {
            (Some(_), FitnessKind::Admission) => MeasurementStage::Admission,
            (Some(_), FitnessKind::Confirmation) => MeasurementStage::Confirmation,
            (None, FitnessKind::Admission) => MeasurementStage::Baseline,
            (None, FitnessKind::Confirmation) => {
                return Err(ExperimentationError::ConfirmationRequiresSeal);
            }
        };
        let id = format!("fit_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        self.insert_record(
            RecordWrite {
                experiment_id,
                unsealed: seal_column.is_none(),
                runs,
                run_count,
                ceiling: experiment.max_runs,
                final_evaluation: false,
            },
            "INSERT INTO fitness_records \
             (id, experiment_id, variant_id, runs, run_count, scores, seal_id, declared_assumptions, created_at, stage) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            &[
                DbValue::Text(id.clone()),
                DbValue::Text(experiment_id.to_string()),
                DbValue::Text(variant_id.to_string()),
                DbValue::Text(value_column(&runs)?),
                db_int(run_count)?,
                DbValue::Text(value_column(scores)?),
                text_or_null(seal_column.as_deref()),
                DbValue::Text(value_column(&declared_assumptions)?),
                DbValue::Text(created_at.clone()),
                DbValue::Text(stage.as_str().to_string()),
            ],
        )?;
        Ok(FitnessRecord {
            id,
            experiment_id: experiment_id.to_string(),
            variant_id: variant_id.to_string(),
            runs: runs.to_vec(),
            run_count,
            scores: scores.clone(),
            seal_id: seal_column,
            stage,
            declared_assumptions: declared_assumptions.to_vec(),
            created_at,
        })
    }

    pub fn fitness_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<Vec<FitnessRecord>, ExperimentationError> {
        let rows = self.driver.query(
            "SELECT id, experiment_id, variant_id, runs, scores, run_count, created_at, seal_id, \
             declared_assumptions, stage \
             FROM fitness_records WHERE experiment_id = ?1 ORDER BY created_at",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        rows.iter().map(fitness_from_row).collect()
    }

    // ── Seals (P2) ─────────────────────────────────────────────────

    /// Seal the experiment's eval contract (P2): freeze the declaration's
    /// (eval_set, rubrics, fitness_fn, noise_band) under a SHA-256
    /// fingerprint and record the headroom attestation — the baseline
    /// variant, its recorded fitness evidence, and its measured pass rate
    /// (§5 Q6: a saturated baseline is the no-headroom void condition).
    /// UNIQUE(experiment_id) makes the insert race-safe: an identical
    /// retried seal converges on the existing record; a different attempt
    /// is a typed `AlreadySealed` refusal.
    pub fn seal_experiment(
        &self,
        experiment_id: &str,
        baseline_variant_id: &str,
        baseline_pass_rate: Option<f64>,
        scientific_headroom: Option<&ScientificHeadroom>,
    ) -> Result<SealRecord, ExperimentationError> {
        let experiment = self.experiment_by_id(experiment_id)?;
        if experiment.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        // Exactly one attestation: a meaningful binary pass rate or a tagged
        // scientific headroom criterion. Both-supplied or neither is a typed
        // refusal — the headroom pre-check must have a subject.
        match (&baseline_pass_rate, &scientific_headroom) {
            (Some(pass_rate), None) => {
                if !(0.0..=1.0).contains(pass_rate) {
                    return Err(ExperimentationError::SealPassRateInvalid(*pass_rate));
                }
                if *pass_rate >= 1.0 {
                    return Err(ExperimentationError::NoHeadroom(*pass_rate));
                }
            }
            (None, Some(headroom)) => {
                crate::types::validate_scientific_headroom(headroom)?;
            }
            _ => return Err(ExperimentationError::SealAttestationConflict),
        }
        let variant = self.variant_by_id(baseline_variant_id)?;
        if variant.experiment_id != experiment_id {
            return Err(ExperimentationError::VariantNotInExperiment(
                baseline_variant_id.to_string(),
                experiment_id.to_string(),
            ));
        }
        if variant.role != VARIANT_ROLE_BASELINE {
            return Err(ExperimentationError::SealBaselineMismatch(
                baseline_variant_id.to_string(),
                variant.role,
            ));
        }
        // The fingerprint is SHA-256 over the JSON text of the sealed
        // declaration fields, in the five-key order written below. The
        // workspace builds serde_json with `preserve_order`, so objects
        // inside `eval_set`, `noise_band` and `design_spec` serialize in the
        // key order the caller declared, NOT sorted: the same content with
        // keys in another order seals to a different fingerprint. Stored
        // fingerprints depend on this exact computation; it is pinned by
        // `seal_fingerprint_computation_is_pinned`. A `None` design
        // serializes as JSON `null`.
        let sealed_contract = serde_json::json!({
            "eval_set": experiment.eval_set,
            "fitness_fn": experiment.fitness_fn,
            "noise_band": experiment.noise_band,
            "rubrics": experiment.rubrics,
            "design_spec": experiment.design_spec,
        });
        let mut hasher = Sha256::new();
        hasher.update(value_column(&sealed_contract)?.as_bytes());
        let fingerprint = format!("{:x}", hasher.finalize());
        let id = format!("seal_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        let headroom_column = scientific_headroom
            .map(value_column)
            .transpose()?
            .map(DbValue::Text)
            .unwrap_or(DbValue::Null);
        // The baseline's records are read and the seal is inserted in ONE
        // write transaction: a baseline record written while the seal is
        // taken is either listed in `baseline_fitness_ids` or, landing after
        // the seal, refused for not citing it (`insert_record`).
        let mut missing_fitness = false;
        let mut resolved = false;
        let mut inserted = 0;
        let mut baseline_fitness_ids: Vec<String> = Vec::new();
        self.driver.transaction(&mut |tx| {
            // Re-check the lifecycle inside the write transaction: a
            // concurrent selection_record may have resolved the experiment
            // after the caller's pre-check.
            let status = tx
                .query_optional(
                    "SELECT status FROM experiments WHERE id = ?1",
                    &[DbValue::Text(experiment_id.to_string())],
                )?
                .map(|row| row.get_str(0).map(str::to_string))
                .transpose()?;
            if status.as_deref() == Some(ExperimentStatus::Resolved.as_str()) {
                resolved = true;
                return Ok(());
            }
            let sealed = tx.query_optional(
                "SELECT 1 FROM seals WHERE experiment_id = ?1",
                &[DbValue::Text(experiment_id.to_string())],
            )?;
            if sealed.is_some() {
                // Already sealed: the comparison below answers the retry.
                return Ok(());
            }
            baseline_fitness_ids = tx
                .query(
                    "SELECT id FROM fitness_records WHERE variant_id = ?1 ORDER BY created_at",
                    &[DbValue::Text(baseline_variant_id.to_string())],
                )?
                .iter()
                .map(|row| row.get_str(0).map(str::to_string))
                .collect::<Result<_, _>>()?;
            if baseline_fitness_ids.is_empty() {
                missing_fitness = true;
                return Ok(());
            }
            let fitness_ids_column = serde_json::to_string(&baseline_fitness_ids)
                .map_err(|error| DbError::Database(error.to_string()))?;
            inserted = tx.execute(
                "INSERT OR IGNORE INTO seals \
                 (id, experiment_id, fingerprint, baseline_variant_id, baseline_fitness_ids, \
                  baseline_pass_rate, created_at, scientific_headroom) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                &[
                    DbValue::Text(id.clone()),
                    DbValue::Text(experiment_id.to_string()),
                    DbValue::Text(fingerprint.clone()),
                    DbValue::Text(baseline_variant_id.to_string()),
                    DbValue::Text(fitness_ids_column),
                    baseline_pass_rate
                        .map(|rate| DbValue::Text(rate.to_string()))
                        .unwrap_or(DbValue::Null),
                    DbValue::Text(created_at.clone()),
                    headroom_column.clone(),
                ],
            )?;
            Ok(())
        })?;
        if resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        if missing_fitness {
            return Err(ExperimentationError::SealFitnessMissing);
        }
        if inserted == 0 {
            let existing = self.seal_for_experiment(experiment_id)?.ok_or_else(|| {
                ExperimentationError::Serialization(
                    "seal INSERT was ignored but no seal exists — an unexpected \
                     constraint was violated"
                        .to_string(),
                )
            })?;
            let pass_rate_matches = match (existing.baseline_pass_rate, baseline_pass_rate) {
                (Some(a), Some(b)) => (a - b).abs() < f64::EPSILON,
                (None, None) => true,
                _ => false,
            };
            // The headroom attestation is part of the payload the seal
            // freezes (dual-axis review H6): a retried seal citing a
            // different scientific_headroom is a different attempt —
            // refuse, never silently converge.
            let headroom_matches = match (&existing.scientific_headroom, scientific_headroom) {
                (Some(a), Some(b)) => value_column(a)? == value_column(b)?,
                (None, None) => true,
                _ => false,
            };
            if existing.baseline_variant_id == baseline_variant_id
                && existing.fingerprint == fingerprint
                && pass_rate_matches
                && headroom_matches
            {
                return Ok(existing);
            }
            return Err(ExperimentationError::AlreadySealed(
                experiment_id.to_string(),
                existing.id,
            ));
        }
        Ok(SealRecord {
            id,
            experiment_id: experiment_id.to_string(),
            fingerprint,
            baseline_variant_id: baseline_variant_id.to_string(),
            baseline_fitness_ids,
            baseline_pass_rate,
            scientific_headroom: scientific_headroom.cloned(),
            created_at,
        })
    }

    /// The experiment's active seal, if any (P2).
    pub fn seal_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<Option<SealRecord>, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, experiment_id, fingerprint, baseline_variant_id, \
             baseline_fitness_ids, baseline_pass_rate, created_at, scientific_headroom \
             FROM seals WHERE experiment_id = ?1",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        row.map(|row| seal_from_row(&row)).transpose()
    }

    // ── Final evaluations (P3) ─────────────────────────────────────

    /// Record the sealed final evaluation (P3): the leading variant
    /// re-scored on the selection set. The server enforces run-ref
    /// disjointness — no ref may appear in any prior fitness record or
    /// final evaluation for the experiment (the GEPA feedback/selection
    /// split made mechanical) — and the run count joins the declared
    /// budget ceiling atomically (fitness + final evaluations).
    pub fn record_final_evaluation(
        &self,
        experiment_id: &str,
        variant_id: &str,
        runs: &[String],
        run_count: u64,
        scores: &serde_json::Value,
    ) -> Result<FinalEvaluationRecord, ExperimentationError> {
        let experiment = self.experiment_by_id(experiment_id)?;
        if experiment.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        let seal = self
            .seal_for_experiment(experiment_id)?
            .ok_or_else(|| ExperimentationError::ExperimentNotSealed(experiment_id.to_string()))?;
        let variant = self.variant_by_id(variant_id)?;
        if variant.experiment_id != experiment_id {
            return Err(ExperimentationError::VariantNotInExperiment(
                variant_id.to_string(),
                experiment_id.to_string(),
            ));
        }
        let id = format!("fev_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        self.insert_record(
            RecordWrite {
                experiment_id,
                unsealed: false,
                runs,
                run_count,
                ceiling: experiment.max_runs,
                final_evaluation: true,
            },
            "INSERT INTO final_evaluations \
             (id, experiment_id, variant_id, seal_id, runs, run_count, scores, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            &[
                DbValue::Text(id.clone()),
                DbValue::Text(experiment_id.to_string()),
                DbValue::Text(variant_id.to_string()),
                DbValue::Text(seal.id.clone()),
                DbValue::Text(value_column(&runs)?),
                db_int(run_count)?,
                DbValue::Text(value_column(scores)?),
                DbValue::Text(created_at.clone()),
            ],
        )?;
        Ok(FinalEvaluationRecord {
            id,
            experiment_id: experiment_id.to_string(),
            variant_id: variant_id.to_string(),
            seal_id: seal.id,
            stage: MeasurementStage::HeldOut,
            runs: runs.to_vec(),
            run_count,
            scores: scores.clone(),
            created_at,
        })
    }

    /// The experiment's final evaluations, oldest first (P3).
    pub fn final_evaluations_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<Vec<FinalEvaluationRecord>, ExperimentationError> {
        let rows = self.driver.query(
            "SELECT id, experiment_id, variant_id, seal_id, runs, run_count, scores, created_at \
             FROM final_evaluations WHERE experiment_id = ?1 ORDER BY created_at",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        rows.iter().map(|row| final_eval_from_row(row)).collect()
    }

    // ── Dispatch (bounded explicit-message inference) ───────────────────

    /// The dispatch receipt for one experiment/variant/step, if any.
    pub fn dispatch_receipt_by_step(
        &self,
        experiment_id: &str,
        variant_id: &str,
        step_id: &str,
    ) -> Result<Option<DispatchReceipt>, ExperimentationError> {
        let row = self.driver.query_optional(
            &format!(
                "SELECT {DISPATCH_COLUMNS} FROM dispatch_receipts \
                 WHERE experiment_id = ?1 AND variant_id = ?2 AND step_id = ?3"
            ),
            &[
                DbValue::Text(experiment_id.to_string()),
                DbValue::Text(variant_id.to_string()),
                DbValue::Text(step_id.to_string()),
            ],
        )?;
        row.map(|row| dispatch_from_row(&row)).transpose()
    }

    fn dispatch_receipt_by_id(
        &self,
        id: &str,
    ) -> Result<Option<DispatchReceipt>, ExperimentationError> {
        let row = self.driver.query_optional(
            &format!("SELECT {DISPATCH_COLUMNS} FROM dispatch_receipts WHERE id = ?1"),
            &[DbValue::Text(id.to_string())],
        )?;
        row.map(|row| dispatch_from_row(&row)).transpose()
    }

    /// Runs already spent against the experiment's ceiling: fitness records,
    /// final evaluations, and dispatch receipts (a `reserved` receipt has
    /// already committed its budget, so a crash cannot unspend it).
    pub fn used_run_count(&self, experiment_id: &str) -> Result<u64, ExperimentationError> {
        let row = self
            .driver
            .query_optional(USED_RUNS_SQL, &[DbValue::Text(experiment_id.to_string())])?;
        let recorded = row.map(|row| row.get_int(0)).transpose()?.unwrap_or(0);
        u64::try_from(recorded).map_err(|_| {
            ExperimentationError::Serialization("negative recorded run total".to_string())
        })
    }

    /// Dispatch run_count spent against an experiment's ceiling. This is the
    /// component the review read model must expose alongside fitness/final
    /// run_counts so its total matches `used_run_count`.
    fn dispatch_run_count(&self, experiment_id: &str) -> Result<u64, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT COALESCE((SELECT SUM(run_count) FROM dispatch_receipts \
               WHERE experiment_id = ?1), 0)",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        let recorded = row.map(|row| row.get_int(0)).transpose()?.unwrap_or(0);
        u64::try_from(recorded).map_err(|_| {
            ExperimentationError::Serialization("negative dispatch run total".to_string())
        })
    }

    /// Preview dispatch admission for `experiment_dispatch(dry_run=true)` using
    /// the same gate, digest-replay check, and checked-addition budget ceiling
    /// as `reserve_dispatch`.
    pub fn preview_dispatch_admission(
        &self,
        experiment: &ExperimentRecord,
        variant: &VariantRecord,
        existing_receipt: Option<&DispatchReceipt>,
        request_digest: &str,
        run_count: u64,
    ) -> Result<DispatchAdmissionPreview, ExperimentationError> {
        if variant.experiment_id != experiment.id {
            return Err(ExperimentationError::VariantNotInExperiment(
                variant.id.clone(),
                experiment.id.clone(),
            ));
        }
        let used_runs = self.used_run_count(&experiment.id)?;
        let sealed = self.seal_for_experiment(&experiment.id)?.is_some();
        let gate_ok =
            check_dispatch_gate(&experiment.id, experiment.status, sealed, &variant.role).is_ok();
        let replay_and_budget_ok = match existing_receipt {
            Some(existing) => existing.request_digest == request_digest,
            None => used_runs
                .checked_add(run_count)
                .is_some_and(|total| total <= experiment.max_runs),
        };
        Ok(DispatchAdmissionPreview {
            used_runs,
            remaining_runs: experiment.max_runs.saturating_sub(used_runs),
            dispatch_allowed: gate_ok && replay_and_budget_ok,
        })
    }

    /// Reserve one dispatch step. The reservation is the budget spend: it
    /// happens before any send, so a replay of the same step returns the
    /// existing receipt without spending twice, and a crash leaves a
    /// `reserved` row whose outcome is visibly uncertain. Pre-seal, only the
    /// baseline variant may dispatch (the fitness ordering).
    pub fn reserve_dispatch(
        &self,
        request: DispatchReservation<'_>,
    ) -> Result<DispatchReservationOutcome, ExperimentationError> {
        let experiment = self.experiment_by_id(request.experiment_id)?;
        let variant = self.variant_by_id(request.variant_id)?;
        if variant.experiment_id != request.experiment_id {
            return Err(ExperimentationError::VariantNotInExperiment(
                request.variant_id.to_string(),
                request.experiment_id.to_string(),
            ));
        }
        let sealed = self.seal_for_experiment(request.experiment_id)?.is_some();
        check_dispatch_gate(
            request.experiment_id,
            experiment.status,
            sealed,
            &variant.role,
        )?;
        if let Some(existing) = self.dispatch_receipt_by_step(
            request.experiment_id,
            request.variant_id,
            request.step_id,
        )? {
            return Ok(DispatchReservationOutcome::Existing(existing));
        }

        let id = format!("dsp_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        let run_count_value = db_int(request.run_count)?;
        let experiment_param = [DbValue::Text(request.experiment_id.to_string())];
        let mut refusal = None;
        let mut inserted = false;
        let transaction = self.driver.transaction(&mut |tx| {
            // Re-check status and seal gate first (matching the pre-tx order)
            // before idempotent replay so a resolved experiment never accepts
            // or replays a dispatch step.
            let raw_status = tx
                .query_optional(
                    "SELECT status FROM experiments WHERE id = ?1",
                    &experiment_param,
                )?
                .map(|row| row.get_str(0).map(str::to_string))
                .transpose()?;
            let status = match raw_status {
                Some(text) => match text.parse::<ExperimentStatus>() {
                    Ok(parsed) => parsed,
                    Err(_) => {
                        refusal = Some(ExperimentationError::Serialization(format!(
                            "invalid stored experiment status: {text:?}"
                        )));
                        return Err(DbError::Database("dispatch refused".to_string()));
                    }
                },
                None => {
                    refusal = Some(ExperimentationError::ExperimentNotFound(
                        request.experiment_id.to_string(),
                    ));
                    return Err(DbError::Database("dispatch refused".to_string()));
                }
            };
            let sealed = tx
                .query_optional(
                    "SELECT id FROM seals WHERE experiment_id = ?1",
                    &experiment_param,
                )?
                .is_some();
            if let Err(err) =
                check_dispatch_gate(request.experiment_id, status, sealed, &variant.role)
            {
                refusal = Some(err);
                return Err(DbError::Database("dispatch refused".to_string()));
            }
            // Re-check idempotency inside the write transaction before budget
            // enforcement so a concurrent same-step retry at max_runs returns
            // Existing instead of false BudgetExhausted.
            let already_exists = tx
                .query_optional(
                    "SELECT 1 FROM dispatch_receipts \
                     WHERE experiment_id = ?1 AND variant_id = ?2 AND step_id = ?3",
                    &[
                        DbValue::Text(request.experiment_id.to_string()),
                        DbValue::Text(request.variant_id.to_string()),
                        DbValue::Text(request.step_id.to_string()),
                    ],
                )?
                .is_some();
            if already_exists {
                inserted = false;
                return Ok(());
            }
            if let Some(budget_err) = check_budget_in_tx(
                tx,
                request.experiment_id,
                &experiment_param,
                request.run_count,
                experiment.max_runs,
            )? {
                refusal = Some(budget_err);
                return Err(DbError::Database("dispatch refused".to_string()));
            }
            let changes = tx.execute(
                "INSERT OR IGNORE INTO dispatch_receipts \
                 (id, experiment_id, variant_id, step_id, request_digest, destination, \
                  requested_model, mode, status, reported_model, result_text, error, \
                  run_count, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'reserved', NULL, NULL, NULL, ?9, ?10)",
                &[
                    DbValue::Text(id.clone()),
                    DbValue::Text(request.experiment_id.to_string()),
                    DbValue::Text(request.variant_id.to_string()),
                    DbValue::Text(request.step_id.to_string()),
                    DbValue::Text(request.request_digest.to_string()),
                    DbValue::Text(request.destination.to_string()),
                    DbValue::Text(request.requested_model.to_string()),
                    DbValue::Text(request.mode.to_string()),
                    run_count_value.clone(),
                    DbValue::Text(created_at.clone()),
                ],
            )?;
            inserted = changes > 0;
            Ok(())
        });
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        transaction?;
        if inserted {
            let receipt = self.dispatch_receipt_by_id(&id)?.ok_or_else(|| {
                ExperimentationError::Serialization(
                    "reserved dispatch receipt missing after insert".to_string(),
                )
            })?;
            Ok(DispatchReservationOutcome::Reserved(receipt))
        } else {
            let existing = self
                .dispatch_receipt_by_step(
                    request.experiment_id,
                    request.variant_id,
                    request.step_id,
                )?
                .ok_or_else(|| {
                    ExperimentationError::Serialization(
                        "conflicting dispatch receipt missing after insert".to_string(),
                    )
                })?;
            Ok(DispatchReservationOutcome::Existing(existing))
        }
    }

    /// Complete a reserved dispatch with its outcome. The receipt is the
    /// durable record; a `reserved` row left by a crash stays visible as
    /// uncertain rather than being silently retried.
    pub fn complete_dispatch(
        &self,
        id: &str,
        status: &str,
        reported_model: Option<&str>,
        result_text: Option<&str>,
        error: Option<&str>,
        usage: Option<DispatchTokenUsage>,
    ) -> Result<DispatchReceipt, ExperimentationError> {
        let (prompt_tokens, completion_tokens, total_tokens, usage_reported) = match usage {
            Some(usage) => (
                DbValue::Integer(i64::from(usage.prompt_tokens)),
                DbValue::Integer(i64::from(usage.completion_tokens)),
                DbValue::Integer(i64::from(usage.total_tokens)),
                DbValue::Integer(1),
            ),
            None => (
                DbValue::Null,
                DbValue::Null,
                DbValue::Null,
                DbValue::Integer(0),
            ),
        };
        self.driver.execute(
            "UPDATE dispatch_receipts SET status = ?2, reported_model = ?3, \
             result_text = ?4, error = ?5, prompt_tokens = ?6, \
             completion_tokens = ?7, total_tokens = ?8, usage_reported = ?9 \
             WHERE id = ?1",
            &[
                DbValue::Text(id.to_string()),
                DbValue::Text(status.to_string()),
                text_or_null(reported_model),
                text_or_null(result_text),
                text_or_null(error),
                prompt_tokens,
                completion_tokens,
                total_tokens,
                usage_reported,
            ],
        )?;
        self.dispatch_receipt_by_id(id)?
            .ok_or_else(|| ExperimentationError::DispatchNotFound(id.to_string()))
    }

    // ── Selection ──────────────────────────────────────────────────────

    pub fn record_selection_with_outcomes(
        &self,
        experiment_id: &str,
        resolution: ResolutionToken,
        selected_variant_id: Option<&str>,
        reject_reasons: &[String],
        algedonic_reference: Option<&str>,
        rubric_outcomes: &[DisqualifierOutcome],
    ) -> Result<(SelectionRecord, ExperimentRecord), ExperimentationError> {
        let experiment = self.experiment_by_id(experiment_id)?;
        if experiment.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                experiment_id.to_string(),
            ));
        }
        // The typed resolution carries its own vocabulary: a legacy
        // `Selected` names a winning variant, and either rejection form names
        // why. A scientific outcome is stored as itself — never renamed to
        // selected/rejected, which would mislabel the fossil.
        if resolution.requires_selected_variant() && selected_variant_id.is_none() {
            return Err(ExperimentationError::SelectedWithoutVariant);
        }
        if resolution.requires_reject_reasons() && reject_reasons.is_empty() {
            return Err(ExperimentationError::RejectedWithoutReasons);
        }
        if reject_reasons.iter().any(|reason| reason.trim().is_empty()) {
            return Err(ExperimentationError::Empty("a reject_reasons entry"));
        }
        // A named variant is checked under every resolution, not only
        // `selected`: the fossil never points at a variant that is not there.
        if let Some(selected) = selected_variant_id {
            let variant = self.variant_by_id(selected)?;
            if variant.experiment_id != experiment_id {
                return Err(ExperimentationError::VariantNotInExperiment(
                    selected.to_string(),
                    experiment_id.to_string(),
                ));
            }
        }
        let is_affirmative = resolution.is_affirmative();
        // Affirmative resolutions require both a frozen contract and measured
        // evidence. These were formerly checked only in the MCP handler; the
        // store owns them so every caller receives the same protection.
        if is_affirmative {
            if self.seal_for_experiment(experiment_id)?.is_none() {
                return Err(ExperimentationError::ExperimentNotSealed(
                    experiment_id.to_string(),
                ));
            }
            let fitness = self.fitness_for_experiment(experiment_id)?;
            let final_evaluations = self.final_evaluations_for_experiment(experiment_id)?;
            let has_runs = if let Some(variant_id) = selected_variant_id {
                fitness
                    .iter()
                    .any(|record| record.variant_id == variant_id && record.run_count > 0)
                    || final_evaluations
                        .iter()
                        .any(|record| record.variant_id == variant_id && record.run_count > 0)
            } else {
                fitness.iter().any(|record| record.run_count > 0)
                    || final_evaluations.iter().any(|record| record.run_count > 0)
            };
            if !has_runs {
                let message = if let Some(variant_id) = selected_variant_id {
                    format!(
                        "cannot select variant '{variant_id}' with zero recorded fitness or final-evaluation runs"
                    )
                } else {
                    format!(
                        "cannot record affirmative scientific_outcome on experiment '{experiment_id}' with zero recorded evaluations"
                    )
                };
                return Err(ExperimentationError::SelectionWithoutEvidence(message));
            }
        }
        // Fish-papers PDCA-1 / ADOPT-2: bind declared disqualifier rubrics to
        // affirmative resolutions so omission or triggered disqualifiers cannot
        // silently pass selection.
        let declared_disqualifiers: Vec<&str> = experiment
            .rubrics
            .iter()
            .filter(|r| r.kind == RUBRIC_KIND_DISQUALIFIER)
            .map(|r| r.id.as_str())
            .collect();
        let mut seen_outcomes = std::collections::HashSet::new();
        for outcome in rubric_outcomes {
            if outcome.rubric_id.trim().is_empty() {
                return Err(ExperimentationError::Empty("rubric_outcomes.rubric_id"));
            }
            if !declared_disqualifiers.contains(&outcome.rubric_id.as_str()) {
                return Err(ExperimentationError::UnknownDisqualifierOutcome(
                    outcome.rubric_id.clone(),
                ));
            }
            if !seen_outcomes.insert(outcome.rubric_id.as_str()) {
                return Err(ExperimentationError::DuplicateDisqualifierOutcome(
                    outcome.rubric_id.clone(),
                ));
            }
            if let Some(ref evidence) = outcome.evidence_ref
                && evidence.trim().is_empty()
            {
                return Err(ExperimentationError::BlankOptional(
                    "rubric_outcomes.evidence_ref",
                ));
            }
        }
        // Q4: the Gemba walk is the single selection surface. An
        // affirmative resolution must name its review record; the registry
        // records the review, it does not replace it.
        if is_affirmative && algedonic_reference.is_none_or(|s| s.trim().is_empty()) {
            return Err(ExperimentationError::AffirmativeSelectionMissingReview);
        }
        if is_affirmative && !declared_disqualifiers.is_empty() {
            let missing: Vec<String> = declared_disqualifiers
                .iter()
                .filter(|id| !seen_outcomes.contains(*id))
                .map(|id| (*id).to_string())
                .collect();
            if !missing.is_empty() {
                return Err(ExperimentationError::DisqualifierOutcomeMissing(missing));
            }
            let triggered: Vec<String> = rubric_outcomes
                .iter()
                .filter(|o| o.triggered)
                .map(|o| o.rubric_id.clone())
                .collect();
            if !triggered.is_empty() {
                return Err(ExperimentationError::DisqualifierTriggered(triggered));
            }
            let missing_evidence: Vec<String> = rubric_outcomes
                .iter()
                .filter(|o| {
                    o.evidence_ref
                        .as_deref()
                        .is_none_or(|s| s.trim().is_empty())
                })
                .map(|o| o.rubric_id.clone())
                .collect();
            if !missing_evidence.is_empty() {
                return Err(ExperimentationError::DisqualifierEvidenceMissing(
                    missing_evidence,
                ));
            }
        }
        let id = format!("sel_{}", uuid::Uuid::new_v4().simple());
        let created_at = chrono::Utc::now().to_rfc3339();
        // Serialized before the closure: the closure's error type is DbError,
        // so the ExperimentationError-producing column serialization happens here.
        let reject_reasons_column = value_column(&reject_reasons)?;
        let rubric_outcomes_column = value_column(&rubric_outcomes)?;
        // The insert and the resolve flip are ONE transaction (§P8.9 follow-up,
        // 2026-10-01): the conditional UPDATE is the authoritative
        // first-selection gate — a concurrent selection that committed first
        // leaves this UPDATE at zero rows and the whole transaction (insert
        // included) rolls back, so exactly one fossil ever records. The prior
        // check-then-insert shape could double-record under concurrent
        // dispatch (the same TOCTOU class as the budget gate).
        let mut concurrently_resolved = false;
        let transaction = self.driver.transaction(&mut |tx| {
            tx.execute(
                "INSERT INTO selection_records \
                 (id, experiment_id, verdict, selected_variant_id, reject_reasons, \
                  algedonic_reference, created_at, scientific_outcome, rubric_outcomes) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                &[
                    DbValue::Text(id.clone()),
                    DbValue::Text(experiment_id.to_string()),
                    DbValue::Text(resolution.as_str().to_string()),
                    text_or_null(selected_variant_id),
                    DbValue::Text(reject_reasons_column.clone()),
                    text_or_null(algedonic_reference),
                    DbValue::Text(created_at.clone()),
                    text_or_null(resolution.scientific_outcome().map(|o| o.as_str())),
                    DbValue::Text(rubric_outcomes_column.clone()),
                ],
            )?;
            let resolved = tx.execute(
                "UPDATE experiments SET status = ?2 WHERE id = ?1 AND status != ?2",
                &[
                    DbValue::Text(experiment_id.to_string()),
                    DbValue::Text(ExperimentStatus::Resolved.as_str().to_string()),
                ],
            )?;
            if resolved == 0 {
                concurrently_resolved = true;
                return Err(DbError::Database(
                    "selection lost the resolve race — the experiment was \
                     resolved concurrently; this insert rolls back"
                        .to_string(),
                ));
            }
            Ok(())
        });
        if let Err(error) = transaction {
            if concurrently_resolved {
                return Err(ExperimentationError::ExperimentResolved(
                    experiment_id.to_string(),
                ));
            }
            return Err(ExperimentationError::Database(error));
        }
        let updated = self.experiment_by_id(experiment_id)?;
        let record = SelectionRecord {
            id,
            experiment_id: experiment_id.to_string(),
            verdict: resolution,
            selected_variant_id: selected_variant_id.map(str::to_string),
            reject_reasons: reject_reasons.to_vec(),
            algedonic_reference: algedonic_reference.map(str::to_string),
            scientific_outcome: resolution.scientific_outcome(),
            rubric_outcomes: rubric_outcomes.to_vec(),
            created_at,
        };
        Ok((record, updated))
    }

    pub fn selections_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<Vec<SelectionRecord>, ExperimentationError> {
        let rows = self.driver.query(
            "SELECT id, experiment_id, verdict, selected_variant_id, reject_reasons, \
             algedonic_reference, created_at, scientific_outcome, rubric_outcomes \
             FROM selection_records WHERE experiment_id = ?1 ORDER BY created_at",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
        rows.iter().map(selection_from_row).collect()
    }

    // ── Population ──────────────────────────────────────────────────────

    /// Query the experiment population, newest first. Filters compose; the
    /// limit is interpolated as a u32 (no injection surface).
    pub fn population(
        &self,
        layer: Option<&str>,
        status: Option<&str>,
        created_since: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ExperimentRecord>, ExperimentationError> {
        let PopulationFilter {
            where_clause,
            params,
        } = population_filter(layer, status, created_since);
        let rows = self.driver.query(
            &format!(
                "SELECT id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, \
                 noise_band, prediction, budget, status, created_at, max_runs, linked_goal_id, rubrics, \
                 design_spec, eval_set_size, eval_set_unit, continues_experiment_id, \
                 expected_progress_interval_days, block_reason \
                 FROM experiments WHERE {where_clause} ORDER BY created_at DESC LIMIT {limit}"
            ),
            &params,
        )?;
        rows.iter().map(experiment_from_row).collect()
    }

    /// Query compact experiment summaries, newest first (EX-17 item 4).
    /// Reads only the summary columns, leaving large declaration blobs to
    /// `lineage_read`.
    pub fn population_summaries(
        &self,
        layer: Option<&str>,
        status: Option<&str>,
        created_since: Option<&str>,
        limit: u32,
    ) -> Result<Vec<ExperimentSummary>, ExperimentationError> {
        let PopulationFilter {
            where_clause,
            params,
        } = population_filter(layer, status, created_since);
        let rows = self.driver.query(
            &format!(
                "SELECT id, hypothesis, layer, status, created_at, max_runs, prediction, linked_goal_id, \
                 continues_experiment_id, expected_progress_interval_days, block_reason \
                 FROM experiments WHERE {where_clause} ORDER BY created_at DESC LIMIT {limit}",
            ),
            &params,
        )?;
        rows.iter()
            .map(|row| {
                Ok(ExperimentSummary {
                    id: row.get_str(0)?.to_string(),
                    hypothesis: row.get_str(1)?.to_string(),
                    layer: row.get_str(2)?.to_string(),
                    status: experiment_status(row, 3)?,
                    created_at: row.get_str(4)?.to_string(),
                    max_runs: required_int(row, 5)?,
                    prediction: row.get_json(6)?,
                    linked_goal_id: optional_text(row, 7),
                    continues_experiment_id: optional_text(row, 8),
                    expected_progress_interval_days: optional_int(row, 9)?,
                    block_reason: optional_block_reason(row, 10)?,
                })
            })
            .collect()
    }

    // ── Shared read model and evaluator reliability (read-only) ─────────

    /// Load one experiment and every record reliability and lineage project.
    ///
    /// The returned model is the single read seam for both surfaces. Its
    /// module is crate-private; callers use the store method and the model's
    /// projection methods rather than treating it as a second registry API.
    pub fn read_model(
        &self,
        experiment_id: &str,
    ) -> Result<ExperimentReadModel, ExperimentationError> {
        let experiment = self.experiment_by_id(experiment_id)?;
        let seal = self.seal_for_experiment(experiment_id)?;
        let variants = self.variants_for_experiment(experiment_id)?;
        let fitness = self.fitness_for_experiment(experiment_id)?;
        let final_evaluations = self.final_evaluations_for_experiment(experiment_id)?;
        let dispatch_runs = self.dispatch_run_count(experiment_id)?;
        let selections = self.selections_for_experiment(experiment_id)?;
        let prior_outcomes = self.prior_outcome_view(&experiment)?;
        ExperimentReadModel::from_parts(
            experiment,
            seal,
            variants,
            fitness,
            final_evaluations,
            dispatch_runs,
            selections,
            prior_outcomes,
        )
    }

    /// Assess one experiment with the default provisional settings.
    pub fn reliability_for_experiment(
        &self,
        experiment_id: &str,
    ) -> Result<ReliabilityAssessment, ExperimentationError> {
        self.reliability_for_experiment_with_settings(experiment_id, ReliabilitySettings::default())
    }

    /// Assess one experiment with explicit settings from its read model.
    /// Reads never write and never reject the experiment.
    pub fn reliability_for_experiment_with_settings(
        &self,
        experiment_id: &str,
        settings: ReliabilitySettings,
    ) -> Result<ReliabilityAssessment, ExperimentationError> {
        let model = self.read_model(experiment_id)?;
        Ok(model.reliability(settings))
    }

    /// Reliability's bounded prior-outcome view: newest 200 experiments in
    /// the same layer, excluding the experiment being assessed.
    fn prior_outcome_view(
        &self,
        experiment: &ExperimentRecord,
    ) -> Result<PriorOutcomeView, ExperimentationError> {
        let mut view = PriorOutcomeView::empty();
        for prior in self.population(
            Some(&experiment.layer),
            None,
            None,
            PriorOutcomeView::POPULATION_BOUND as u32,
        )? {
            if prior.id == experiment.id {
                continue;
            }
            view.prior_experiments += 1;
            for selection in self.selections_for_experiment(&prior.id)? {
                let classification = classify_selection_fossil(
                    selection.scientific_outcome,
                    &selection.reject_reasons,
                );
                if classification.measurement_void {
                    view.prior_measurement_voids += 1;
                }
                if classification.no_headroom {
                    view.prior_no_headroom += 1;
                }
            }
        }
        Ok(view)
    }

    // ── Regulation health (§P8.9 step 1) ────────────────────────────────

    /// The Layer-A afferent view: every experiment with its recorded-run
    /// total (fitness records plus final evaluations plus dispatch receipts,
    /// the same sum the budget refusal uses) against its ceiling. The bridge
    /// source feeds this to the cybernetics loop's
    /// `ExperimentationHealthSensor`.
    pub fn health_snapshot(&self) -> Result<ExperimentationHealthSnapshot, ExperimentationError> {
        let rows = self.driver.query(
            "SELECT e.id, e.status, e.created_at, e.max_runs, \
             (SELECT COALESCE(SUM(f.run_count), 0) FROM fitness_records f \
               WHERE f.experiment_id = e.id) \
             + (SELECT COALESCE(SUM(v.run_count), 0) FROM final_evaluations v \
               WHERE v.experiment_id = e.id) \
             + (SELECT COALESCE(SUM(d.run_count), 0) FROM dispatch_receipts d \
               WHERE d.experiment_id = e.id) AS recorded_runs, \
             MAX( \
               e.created_at, \
               COALESCE((SELECT MAX(vr.created_at) FROM variants vr \
                 WHERE vr.experiment_id = e.id), e.created_at), \
               COALESCE((SELECT MAX(s.created_at) FROM seals s \
                 WHERE s.experiment_id = e.id), e.created_at), \
               COALESCE((SELECT MAX(f.created_at) FROM fitness_records f \
                 WHERE f.experiment_id = e.id), e.created_at), \
               COALESCE((SELECT MAX(v.created_at) FROM final_evaluations v \
                 WHERE v.experiment_id = e.id), e.created_at), \
               COALESCE((SELECT MAX(d.created_at) FROM dispatch_receipts d \
                 WHERE d.experiment_id = e.id), e.created_at) \
             ) AS last_activity_at, \
             e.expected_progress_interval_days, \
             e.block_reason \
             FROM experiments e ORDER BY e.created_at DESC",
            &[],
        )?;
        let experiments = rows
            .iter()
            .map(|row| {
                Ok(ExperimentHealth {
                    id: row.get_str(0)?.to_string(),
                    status: experiment_status(row, 1)?,
                    created_at: row.get_str(2)?.to_string(),
                    max_runs: required_int(row, 3)?,
                    recorded_runs: required_int(row, 4)?,
                    last_activity_at: row.get_str(5)?.to_string(),
                    expected_progress_interval_days: optional_int(row, 6)?,
                    block_reason: optional_block_reason(row, 7)?,
                })
            })
            .collect::<Result<Vec<_>, ExperimentationError>>()?;
        Ok(ExperimentationHealthSnapshot { experiments })
    }
}

#[cfg(test)]
mod tests;
