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

use hkask_storage::database::driver::DatabaseDriver;
use hkask_storage::database::types::DbError;
use hkask_storage::database::value::{DbRow, DbValue};
use sha2::{Digest, Sha256};

/// Maximum variant-ancestry walk before a parent cycle is suspected.
const MAX_VARIANT_ANCESTRY: usize = 128;

/// Column order for every `dispatch_receipts` read.
const DISPATCH_COLUMNS: &str = "id, experiment_id, variant_id, step_id, request_digest, \
     destination, requested_model, mode, status, reported_model, result_text, error, run_count, \
     created_at, prompt_tokens, completion_tokens, total_tokens, usage_reported";

use crate::read_model::{ExperimentReadModel, PriorOutcomeView};
use crate::reliability::{ReliabilityAssessment, ReliabilitySettings, classify_selection_fossil};
use crate::types::{
    DispatchReceipt, DispatchTokenUsage, DisqualifierOutcome, ExperimentHealth, ExperimentRecord,
    ExperimentStatus, ExperimentSummary, ExperimentationError, ExperimentationHealthSnapshot,
    FinalEvaluationRecord, FitnessKind, FitnessRecord, MeasurementStage, Prediction,
    RUBRIC_KIND_DISQUALIFIER, ResolutionToken, Rubric, ScientificHeadroom, ScientificOutcome,
    SealRecord, SelectionRecord, VARIANT_ROLE_ABLATION, VARIANT_ROLE_BASELINE, VARIANT_ROLES,
    VariantRecord, validate_eval_set_size,
};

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
                 continues_experiment_id TEXT \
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
        let fitness_cols = driver.query("PRAGMA table_info(fitness_records)", &[])?;
        let has_assumptions = fitness_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("declared_assumptions"));
        if !has_assumptions {
            driver.execute(
                "ALTER TABLE fitness_records ADD COLUMN declared_assumptions TEXT NOT NULL DEFAULT '[]'",
                &[],
            )?;
        }
        let has_stage = fitness_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("stage"));
        if !has_stage {
            driver.execute("ALTER TABLE fitness_records ADD COLUMN stage TEXT", &[])?;
        }
        let selection_cols = driver.query("PRAGMA table_info(selection_records)", &[])?;
        let has_rubric_outcomes = selection_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("rubric_outcomes"));
        if !has_rubric_outcomes {
            driver.execute(
                "ALTER TABLE selection_records ADD COLUMN rubric_outcomes TEXT NOT NULL DEFAULT '[]'",
                &[],
            )?;
        }
        // Task 52a39301: additive guarded columns for the verified eval-set
        // size/unit. Existing rows stay NULL (unknown); there is no backfill
        // and no inference from the heterogeneous eval_set payload.
        let experiment_cols = driver.query("PRAGMA table_info(experiments)", &[])?;
        if !experiment_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("eval_set_size"))
        {
            driver.execute(
                "ALTER TABLE experiments ADD COLUMN eval_set_size INTEGER",
                &[],
            )?;
        }
        if !experiment_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("eval_set_unit"))
        {
            driver.execute("ALTER TABLE experiments ADD COLUMN eval_set_unit TEXT", &[])?;
        }
        if !experiment_cols
            .iter()
            .any(|row| row.get_str(1).ok() == Some("continues_experiment_id"))
        {
            driver.execute(
                "ALTER TABLE experiments ADD COLUMN continues_experiment_id TEXT",
                &[],
            )?;
        }
        // Additive dispatch-usage columns. Existing rows stay NULL/false:
        // absence is not zero, and no token counts are backfilled.
        let dispatch_cols = driver.query("PRAGMA table_info(dispatch_receipts)", &[])?;
        for (name, ddl) in [
            (
                "prompt_tokens",
                "ALTER TABLE dispatch_receipts ADD COLUMN prompt_tokens INTEGER",
            ),
            (
                "completion_tokens",
                "ALTER TABLE dispatch_receipts ADD COLUMN completion_tokens INTEGER",
            ),
            (
                "total_tokens",
                "ALTER TABLE dispatch_receipts ADD COLUMN total_tokens INTEGER",
            ),
            (
                "usage_reported",
                "ALTER TABLE dispatch_receipts ADD COLUMN usage_reported INTEGER NOT NULL DEFAULT 0",
            ),
        ] {
            if !dispatch_cols
                .iter()
                .any(|row| row.get_str(1).ok() == Some(name))
            {
                driver.execute(ddl, &[])?;
            }
        }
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
            experiment_key,
            design_spec,
        } = proposal;
        if continues_experiment_id.is_some_and(|parent| parent.trim().is_empty()) {
            return Err(ExperimentationError::BlankOptional(
                "continues_experiment_id",
            ));
        }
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
              continues_experiment_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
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
             design_spec, eval_set_size, eval_set_unit, continues_experiment_id \
             FROM experiments WHERE id = ?1",
            &[DbValue::Text(id.to_string())],
        )?;
        row.map(|row| experiment_from_row(&row))
            .transpose()?
            .ok_or_else(|| ExperimentationError::ExperimentNotFound(id.to_string()))
    }

    fn experiment_by_key(&self, key: &str) -> Result<ExperimentRecord, ExperimentationError> {
        let row = self.driver.query_optional(
            "SELECT id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, \
             noise_band, prediction, budget, status, created_at, max_runs, linked_goal_id, rubrics, \
             design_spec, eval_set_size, eval_set_unit, continues_experiment_id \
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
            // Fitness records, final evaluations, and dispatch receipts spend the
            // same budget. Omitting dispatch_receipts let a reservation
            // consume the ceiling and a baseline record still land.
            let recorded = tx
                .query_optional(
                    "SELECT COALESCE((SELECT SUM(run_count) FROM fitness_records \
                       WHERE experiment_id = ?1), 0) + COALESCE((SELECT SUM(run_count) \
                       FROM final_evaluations WHERE experiment_id = ?1), 0) \
                       + COALESCE((SELECT SUM(run_count) FROM dispatch_receipts \
                       WHERE experiment_id = ?1), 0)",
                    &experiment,
                )?
                .map(|row| row.get_int(0))
                .transpose()?
                .unwrap_or(0);
            let recorded = u64::try_from(recorded)
                .map_err(|_| DbError::Database("negative recorded run total".to_string()))?;
            let would_be_total = recorded.checked_add(write.run_count);
            if would_be_total.is_none_or(|total| total > write.ceiling) {
                refusal = Some(ExperimentationError::BudgetExhausted(
                    write.experiment_id.to_string(),
                    would_be_total.unwrap_or(u64::MAX),
                    write.ceiling,
                ));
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
        let row = self.driver.query_optional(
            "SELECT COALESCE((SELECT SUM(run_count) FROM fitness_records \
               WHERE experiment_id = ?1), 0) + COALESCE((SELECT SUM(run_count) \
               FROM final_evaluations WHERE experiment_id = ?1), 0) + \
               COALESCE((SELECT SUM(run_count) FROM dispatch_receipts \
               WHERE experiment_id = ?1), 0)",
            &[DbValue::Text(experiment_id.to_string())],
        )?;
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
        if experiment.status == ExperimentStatus::Resolved {
            return Err(ExperimentationError::ExperimentResolved(
                request.experiment_id.to_string(),
            ));
        }
        let variant = self.variant_by_id(request.variant_id)?;
        if variant.experiment_id != request.experiment_id {
            return Err(ExperimentationError::VariantNotInExperiment(
                request.variant_id.to_string(),
                request.experiment_id.to_string(),
            ));
        }
        if self.seal_for_experiment(request.experiment_id)?.is_none()
            && variant.role != VARIANT_ROLE_BASELINE
        {
            return Err(ExperimentationError::DispatchRequiresBaseline(
                request.experiment_id.to_string(),
            ));
        }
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
            let status = tx
                .query_optional(
                    "SELECT status FROM experiments WHERE id = ?1",
                    &experiment_param,
                )?
                .map(|row| row.get_str(0).map(str::to_string))
                .transpose()?;
            if status.as_deref() == Some(ExperimentStatus::Resolved.as_str()) {
                refusal = Some(ExperimentationError::ExperimentResolved(
                    request.experiment_id.to_string(),
                ));
                return Err(DbError::Database("dispatch refused".to_string()));
            }
            let seal = tx.query_optional(
                "SELECT id FROM seals WHERE experiment_id = ?1",
                &experiment_param,
            )?;
            if seal.is_none() && variant.role != VARIANT_ROLE_BASELINE {
                refusal = Some(ExperimentationError::DispatchRequiresBaseline(
                    request.experiment_id.to_string(),
                ));
                return Err(DbError::Database("dispatch refused".to_string()));
            }
            let recorded = tx
                .query_optional(
                    "SELECT COALESCE((SELECT SUM(run_count) FROM fitness_records \
                       WHERE experiment_id = ?1), 0) + COALESCE((SELECT SUM(run_count) \
                       FROM final_evaluations WHERE experiment_id = ?1), 0) + \
                       COALESCE((SELECT SUM(run_count) FROM dispatch_receipts \
                       WHERE experiment_id = ?1), 0)",
                    &experiment_param,
                )?
                .map(|row| row.get_int(0))
                .transpose()?
                .unwrap_or(0);
            let recorded = u64::try_from(recorded)
                .map_err(|_| DbError::Database("negative recorded run total".to_string()))?;
            let would_be_total = recorded.checked_add(request.run_count);
            if would_be_total.is_none_or(|total| total > experiment.max_runs) {
                refusal = Some(ExperimentationError::BudgetExhausted(
                    request.experiment_id.to_string(),
                    would_be_total.unwrap_or(u64::MAX),
                    experiment.max_runs,
                ));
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
        // Q4: the algedonic review is the single selection surface. An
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
                 design_spec, eval_set_size, eval_set_unit, continues_experiment_id \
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
                 continues_experiment_id \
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
               COALESCE((SELECT MAX(f.created_at) FROM fitness_records f \
                 WHERE f.experiment_id = e.id), e.created_at), \
               COALESCE((SELECT MAX(v.created_at) FROM final_evaluations v \
                 WHERE v.experiment_id = e.id), e.created_at) \
             ) AS last_activity_at \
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
                })
            })
            .collect::<Result<Vec<_>, ExperimentationError>>()?;
        Ok(ExperimentationHealthSnapshot { experiments })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        Prediction, RUBRIC_KIND_GROUNDED_REPORT, RUBRIC_KIND_IMPLEMENTATION, RUBRIC_KIND_METRIC,
        Rubric, RubricVerification, ScientificHeadroom, ScientificOutcome, VARIANT_ROLE_ABLATION,
        VARIANT_ROLE_BASELINE, VARIANT_ROLE_CHALLENGER, validate_rubrics,
    };
    use hkask_storage::database::sqlite::SqliteDriver;

    fn store() -> ExperimentationStore {
        ExperimentationStore::with_driver(SqliteDriver::in_memory_driver())
            .expect("in-memory driver store")
    }

    fn json<T: serde::Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).expect("serialize read-model comparison")
    }

    fn assert_read_model_matches_store(store: &ExperimentationStore, experiment_id: &str) {
        let model = store.read_model(experiment_id).expect("read model");
        assert_eq!(
            json(&model.experiment),
            json(&store.experiment_by_id(experiment_id).expect("experiment"))
        );
        assert_eq!(
            json(&model.seal),
            json(&store.seal_for_experiment(experiment_id).expect("seal"))
        );
        assert_eq!(
            json(&model.variants),
            json(
                &store
                    .variants_for_experiment(experiment_id)
                    .expect("variants")
            )
        );
        assert_eq!(
            json(&model.fitness),
            json(
                &store
                    .fitness_for_experiment(experiment_id)
                    .expect("fitness")
            )
        );
        assert_eq!(
            json(&model.final_evaluations),
            json(
                &store
                    .final_evaluations_for_experiment(experiment_id)
                    .expect("final evaluations")
            )
        );
        assert_eq!(
            json(&model.selections),
            json(
                &store
                    .selections_for_experiment(experiment_id)
                    .expect("selections")
            )
        );
    }

    /// A valid rubric bundle (P1): one metric rubric verified by a recorded
    /// harness report, one implementation rubric verified by a contains
    /// check — the rubric verification vocabulary.
    fn rubrics() -> Vec<Rubric> {
        vec![
            Rubric {
                id: "pass_rate_threshold".to_string(),
                description: "evaluator pass rate on the fixed set reaches 0.8".to_string(),
                kind: RUBRIC_KIND_METRIC.to_string(),
                verification: RubricVerification::ReportRef {
                    harness: "eval_harness".to_string(),
                },
                authority: None,
            },
            Rubric {
                id: "uses_lisp_gate".to_string(),
                description: "the skill routes its gate through lisp_eval".to_string(),
                kind: RUBRIC_KIND_IMPLEMENTATION.to_string(),
                verification: RubricVerification::Contains {
                    spec: "lisp_eval".to_string(),
                },
                authority: None,
            },
        ]
    }

    fn propose(store: &ExperimentationStore, layer: &str, key: Option<&str>) -> ExperimentRecord {
        propose_with(store, layer, key, None, 18)
    }

    fn propose_with(
        store: &ExperimentationStore,
        layer: &str,
        key: Option<&str>,
        continues_experiment_id: Option<&str>,
        max_runs: u64,
    ) -> ExperimentRecord {
        try_propose_with(store, layer, key, continues_experiment_id, max_runs).expect("propose")
    }

    fn try_propose_with(
        store: &ExperimentationStore,
        layer: &str,
        key: Option<&str>,
        continues_experiment_id: Option<&str>,
        max_runs: u64,
    ) -> Result<ExperimentRecord, ExperimentationError> {
        store.propose_experiment(ExperimentProposal {
            hypothesis: "Variant B beats the baseline on the fixed task set",
            layer,
            genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
            eval_set: &serde_json::json!({"task_set": "fixed-5", "pin_suites": ["lisp_eval_tool"]}),
            fitness_fn: "evaluator pass rate on the fixed set",
            noise_band: &serde_json::json!({"cost_band_pct": 10}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "variant B wins".to_string(),
                confidence: 0.7,
            },
            budget: &serde_json::json!({"energy_budget": "one eval run", "max_runs": max_runs}),
            max_runs,
            linked_goal_id: None,
            continues_experiment_id,
            experiment_key: key,
            design_spec: None,
        })
    }

    fn variant(
        store: &ExperimentationStore,
        experiment_id: &str,
        name: &str,
        parent: Option<&str>,
        key: Option<&str>,
    ) -> VariantRecord {
        variant_role(
            store,
            experiment_id,
            name,
            parent,
            key,
            VARIANT_ROLE_CHALLENGER,
        )
    }

    /// Register a variant with an explicit role (P4) — the default helper
    /// above registers challengers, matching the server's default.
    fn variant_role(
        store: &ExperimentationStore,
        experiment_id: &str,
        name: &str,
        parent: Option<&str>,
        key: Option<&str>,
        role: &str,
    ) -> VariantRecord {
        store
            .register_variant(
                experiment_id,
                &serde_json::json!({"name": name}),
                parent,
                role,
                key,
            )
            .expect("variant")
    }

    #[test]
    fn lifecycle_propose_register_fitness_select() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        assert_eq!(experiment.status, ExperimentStatus::Proposed);

        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        assert_eq!(baseline.experiment_id, experiment.id);
        // First variant moves the experiment to running.
        assert_eq!(
            store
                .experiment_by_id(&experiment.id)
                .expect("reload")
                .status,
            ExperimentStatus::Running
        );

        let challenger = variant(
            &store,
            &experiment.id,
            "challenger",
            Some(&baseline.id),
            None,
        );
        // The baseline measures, then the seal freezes the contract (P2) —
        // the challenger's fitness cites the seal.
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline harness report".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal");
        let fitness = store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["eval_harness run 42".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.8, "total_tokens": 1200}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("fitness");
        assert_eq!(fitness.variant_id, challenger.id);
        assert_eq!(fitness.run_count, 3);
        assert_eq!(fitness.seal_id.as_deref(), Some(seal.id.as_str()));
        assert_eq!(fitness.runs, vec!["eval_harness run 42".to_string()]);

        let (selection, updated) = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&challenger.id),
                &[],
                Some("algedonic 2026-09-30#1"),
                &[],
            )
            .expect("selection");
        assert_eq!(selection.verdict, ResolutionToken::Selected);
        assert_eq!(
            selection.selected_variant_id.as_deref(),
            Some(challenger.id.as_str())
        );
        assert_eq!(updated.status, ExperimentStatus::Resolved);

        // Resolved experiments refuse further work.
        let error = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({}),
                None,
                VARIANT_ROLE_CHALLENGER,
                None,
            )
            .expect_err("resolved refuses variants");
        assert!(matches!(error, ExperimentationError::ExperimentResolved(_)));
        let error = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Rejected,
                None,
                &["late".into()],
                None,
                &[],
            )
            .expect_err("resolved refuses re-selection");
        assert!(matches!(error, ExperimentationError::ExperimentResolved(_)));
    }

    #[test]
    fn read_model_matches_individual_store_reads_for_empty_and_resolved_experiments() {
        let store = store();
        let empty = propose(&store, "skill", None);
        assert_read_model_matches_store(&store, &empty.id);
        let empty_model = store.read_model(&empty.id).expect("empty read model");
        assert_eq!(
            empty_model.budget,
            crate::read_model::BudgetTotals {
                max_runs: 18,
                recorded_runs: 0,
                fitness_final_runs: 0,
                dispatch_runs: 0,
                remaining_runs: 18,
            }
        );
        assert_eq!(empty_model.prior_outcomes.prior_experiments, 0);

        let resolved = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &resolved.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &resolved.id,
                &baseline.id,
                &["baseline report".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&resolved.id, &baseline.id, Some(0.6), None)
            .expect("seal");
        store
            .record_final_evaluation(
                &resolved.id,
                &baseline.id,
                &["held-out report".to_string()],
                2,
                &serde_json::json!({"pass_rate": 0.55}),
            )
            .expect("final evaluation");
        store
            .record_selection_with_outcomes(
                &resolved.id,
                ResolutionToken::Rejected,
                None,
                &["no headroom: baseline saturated".to_string()],
                None,
                &[],
            )
            .expect("resolve");
        assert_read_model_matches_store(&store, &resolved.id);
        let resolved_model = store.read_model(&resolved.id).expect("resolved read model");
        assert_eq!(resolved_model.experiment.status, ExperimentStatus::Resolved);
        assert_eq!(
            resolved_model.seal.as_ref().map(|s| s.id.as_str()),
            Some(seal.id.as_str())
        );
        assert_eq!(
            resolved_model.budget,
            crate::read_model::BudgetTotals {
                max_runs: 18,
                recorded_runs: 5,
                fitness_final_runs: 5,
                dispatch_runs: 0,
                remaining_runs: 13,
            }
        );
        assert_eq!(resolved_model.prior_outcomes.prior_experiments, 1);
        assert_eq!(resolved_model.prior_outcomes.prior_no_headroom, 0);

        let observer = propose(&store, "skill", None);
        let observer_model = store.read_model(&observer.id).expect("observer read model");
        assert_eq!(observer_model.prior_outcomes.prior_experiments, 2);
        assert_eq!(observer_model.prior_outcomes.prior_no_headroom, 1);
    }

    #[test]
    fn continuation_links_running_and_resolved_parents_without_copying_state() {
        let store = store();
        let running = propose(&store, "skill", None);
        variant(&store, &running.id, "challenger", None, None);
        assert_eq!(
            store.experiment_by_id(&running.id).expect("running").status,
            ExperimentStatus::Running
        );
        let running_child = propose_with(&store, "skill", None, Some(&running.id), 7);
        assert_eq!(
            running_child.continues_experiment_id.as_deref(),
            Some(running.id.as_str())
        );
        assert_eq!(running_child.status, ExperimentStatus::Proposed);
        assert_eq!(running_child.max_runs, 7);
        assert_eq!(
            store.experiment_by_id(&running.id).expect("parent").status,
            ExperimentStatus::Running,
            "continuation does not mutate the running parent"
        );
        assert!(
            store
                .variants_for_experiment(&running_child.id)
                .expect("variants")
                .is_empty()
        );
        assert!(
            store
                .seal_for_experiment(&running_child.id)
                .expect("seal")
                .is_none()
        );
        assert!(
            store
                .fitness_for_experiment(&running_child.id)
                .expect("fitness")
                .is_empty()
        );
        assert!(
            store
                .final_evaluations_for_experiment(&running_child.id)
                .expect("final evaluations")
                .is_empty()
        );
        assert!(
            store
                .selections_for_experiment(&running_child.id)
                .expect("selections")
                .is_empty()
        );

        let resolved = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &resolved.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &resolved.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&resolved.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        store
            .record_selection_with_outcomes(
                &resolved.id,
                ResolutionToken::Rejected,
                None,
                &["no effect".to_string()],
                None,
                &[],
            )
            .expect("resolve parent");
        let resolved_child = propose_with(&store, "skill", None, Some(&resolved.id), 9);
        assert_eq!(
            resolved_child.continues_experiment_id.as_deref(),
            Some(resolved.id.as_str())
        );
        assert_eq!(resolved_child.status, ExperimentStatus::Proposed);
        assert_eq!(resolved_child.max_runs, 9);
        assert_eq!(
            store.experiment_by_id(&resolved.id).expect("parent").status,
            ExperimentStatus::Resolved
        );
        assert!(
            store
                .variants_for_experiment(&resolved_child.id)
                .expect("variants")
                .is_empty()
        );
        assert!(
            store
                .seal_for_experiment(&resolved_child.id)
                .expect("seal")
                .is_none()
        );
        assert!(
            store
                .fitness_for_experiment(&resolved_child.id)
                .expect("fitness")
                .is_empty()
        );
        assert!(
            store
                .final_evaluations_for_experiment(&resolved_child.id)
                .expect("final evaluations")
                .is_empty()
        );
        assert!(
            store
                .selections_for_experiment(&resolved_child.id)
                .expect("selections")
                .is_empty()
        );
    }

    #[test]
    fn continuation_requires_an_existing_nonblank_parent() {
        let store = store();
        let missing = try_propose_with(&store, "skill", None, Some("exp_missing"), 18)
            .expect_err("missing parent is refused");
        assert!(matches!(
            missing,
            ExperimentationError::ContinuationNotFound(ref id) if id == "exp_missing"
        ));
        let blank = try_propose_with(&store, "skill", None, Some("   "), 18)
            .expect_err("blank parent is refused");
        assert!(matches!(
            blank,
            ExperimentationError::BlankOptional("continues_experiment_id")
        ));
        assert_eq!(
            store
                .population(None, None, None, 50)
                .expect("population")
                .len(),
            0
        );
    }

    #[test]
    fn continuation_replay_converges_and_refuses_changed_or_self_parent() {
        let store = store();
        let first_parent = propose(&store, "skill", None);
        let second_parent = propose(&store, "prompt_template", None);
        let first = propose_with(
            &store,
            "skill",
            Some("continued-key"),
            Some(&first_parent.id),
            18,
        );
        let replay = propose_with(
            &store,
            "skill",
            Some("continued-key"),
            Some(&first_parent.id),
            18,
        );
        assert_eq!(replay.id, first.id);
        let changed = try_propose_with(
            &store,
            "skill",
            Some("continued-key"),
            Some(&second_parent.id),
            18,
        )
        .expect_err("changed continuation is refused");
        assert!(matches!(
            changed,
            ExperimentationError::ExperimentKeyDiffers(_)
        ));
        let removed = try_propose_with(&store, "skill", Some("continued-key"), None, 18)
            .expect_err("removed continuation is refused");
        assert!(matches!(
            removed,
            ExperimentationError::ExperimentKeyDiffers(_)
        ));
        let self_parent =
            try_propose_with(&store, "skill", Some("continued-key"), Some(&first.id), 18)
                .expect_err("self-referential replay is refused");
        assert!(matches!(
            self_parent,
            ExperimentationError::ExperimentKeyDiffers(_)
        ));
    }

    #[test]
    fn continuation_does_not_change_the_seal_fingerprint() {
        let store = store();
        let parent = propose(&store, "skill", None);
        let plain = propose_with(&store, "skill", None, None, 18);
        let continued = propose_with(&store, "skill", None, Some(&parent.id), 18);
        let seal = |experiment: &ExperimentRecord| {
            let baseline = variant_role(
                &store,
                &experiment.id,
                "baseline",
                None,
                Some("baseline"),
                VARIANT_ROLE_BASELINE,
            );
            store
                .record_fitness(
                    &experiment.id,
                    &baseline.id,
                    &["baseline report".to_string()],
                    1,
                    &serde_json::json!({"pass_rate": 0.5}),
                    None,
                    &[],
                    FitnessKind::Admission,
                )
                .expect("baseline fitness");
            store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
                .expect("seal")
        };
        let plain_seal = seal(&plain);
        let continued_seal = seal(&continued);
        assert_eq!(plain_seal.fingerprint, continued_seal.fingerprint);
    }

    #[test]
    fn review_snapshot_represents_empty_unsealed_and_budget_boundaries() {
        let store = store();
        let empty = propose(&store, "skill", None);
        let empty_review = store.read_model(&empty.id).expect("read model").review();
        assert_eq!(empty_review.experiment_id, empty.id);
        assert_eq!(empty_review.status, ExperimentStatus::Proposed);
        assert!(!empty_review.contract.sealed);
        assert_eq!(empty_review.contract.fingerprint, None);
        assert_eq!(
            empty_review.budget,
            crate::review::BudgetReview {
                max_runs: 18,
                recorded_runs: 0,
                fitness_final_runs: 0,
                dispatch_runs: 0,
                remaining_runs: 18,
            }
        );
        assert!(empty_review.variants.is_empty());
        assert!(empty_review.evidence.evaluator_report_refs.is_empty());
        assert!(empty_review.evidence.declared_assumptions.is_empty());
        assert!(empty_review.resolution.is_none());

        let bounded = propose_with(&store, "skill", None, None, 3);
        let baseline = variant_role(
            &store,
            &bounded.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &bounded.id,
                &baseline.id,
                &["r1".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &["declared but unverified".to_string()],
                FitnessKind::Admission,
            )
            .expect("baseline at budget");
        let review = store.read_model(&bounded.id).expect("read model").review();
        assert_eq!(review.status, ExperimentStatus::Running);
        assert!(!review.contract.sealed);
        assert_eq!(
            review.budget,
            crate::review::BudgetReview {
                max_runs: 3,
                recorded_runs: 3,
                fitness_final_runs: 3,
                dispatch_runs: 0,
                remaining_runs: 0,
            }
        );
        assert_eq!(review.variants.len(), 1);
        assert_eq!(review.variants[0].role, VARIANT_ROLE_BASELINE);
        assert_eq!(
            review.variants[0].stage_counts,
            crate::review::StageCounts {
                baseline: 1,
                admission: 0,
                confirmation: 0,
                held_out: 0,
            }
        );
        assert_eq!(
            review.evidence.evaluator_report_refs,
            vec!["r1".to_string()]
        );
        assert_eq!(
            review.evidence.declared_assumptions,
            vec!["declared but unverified".to_string()]
        );
        let error = store
            .record_fitness(
                &bounded.id,
                &baseline.id,
                &["r2".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("budget is exhausted");
        assert!(matches!(
            error,
            ExperimentationError::BudgetExhausted(_, 4, 3)
        ));
    }

    #[test]
    fn review_snapshot_reports_resolved_contract_evidence_and_resolution() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 10);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["base-1".to_string()],
                2,
                &serde_json::json!({"score": 1}),
                None,
                &["baseline assumption".to_string()],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["admission-1".to_string()],
                3,
                &serde_json::json!({"score": 1}),
                Some(&seal.id),
                &["challenger assumption".to_string()],
                FitnessKind::Admission,
            )
            .expect("admission");
        store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["confirmation-1".to_string()],
                1,
                &serde_json::json!({"score": 1}),
                Some(&seal.id),
                &[],
                FitnessKind::Confirmation,
            )
            .expect("confirmation");
        store
            .record_final_evaluation(
                &experiment.id,
                &challenger.id,
                &["held-out-1".to_string()],
                2,
                &serde_json::json!({"score": 1}),
            )
            .expect("held-out");
        store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&challenger.id),
                &[],
                Some("algedonic review card 7"),
                &[],
            )
            .expect("selection");

        let review = store
            .read_model(&experiment.id)
            .expect("read model")
            .review();
        assert_eq!(review.status, ExperimentStatus::Resolved);
        assert!(review.contract.sealed);
        assert_eq!(review.contract.seal_id.as_deref(), Some(seal.id.as_str()));
        assert_eq!(
            review.contract.fingerprint.as_deref(),
            Some(seal.fingerprint.as_str())
        );
        assert_eq!(review.contract.baseline_pass_rate, Some(0.5));
        assert_eq!(review.budget.max_runs, 10);
        assert_eq!(review.budget.recorded_runs, 8);
        assert_eq!(review.budget.remaining_runs, 2);
        let baseline_review = review
            .variants
            .iter()
            .find(|variant| variant.variant_id == baseline.id)
            .expect("baseline review");
        assert_eq!(
            baseline_review.stage_counts,
            crate::review::StageCounts {
                baseline: 1,
                admission: 0,
                confirmation: 0,
                held_out: 0,
            }
        );
        let challenger_review = review
            .variants
            .iter()
            .find(|variant| variant.variant_id == challenger.id)
            .expect("challenger review");
        assert_eq!(
            challenger_review.stage_counts,
            crate::review::StageCounts {
                baseline: 0,
                admission: 1,
                confirmation: 1,
                held_out: 1,
            }
        );
        assert_eq!(
            challenger_review.latest_scores,
            Some(serde_json::json!({"score": 1}))
        );
        assert_eq!(
            review.evidence.evaluator_report_refs,
            vec![
                "admission-1".to_string(),
                "base-1".to_string(),
                "confirmation-1".to_string(),
                "held-out-1".to_string(),
            ]
        );
        assert_eq!(
            review.evidence.declared_assumptions,
            vec![
                "baseline assumption".to_string(),
                "challenger assumption".to_string(),
            ]
        );
        let resolution = review.resolution.as_ref().expect("resolution");
        assert_eq!(resolution.verdict, ResolutionToken::Selected);
        assert_eq!(
            resolution.selected_variant_id.as_deref(),
            Some(challenger.id.as_str())
        );
        assert_eq!(
            resolution.algedonic_reference.as_deref(),
            Some("algedonic review card 7")
        );
    }

    #[test]
    fn review_snapshot_is_deterministic_and_does_not_rank_or_recommend() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let model = store.read_model(&experiment.id).expect("read model");
        let first = model.review();
        let second = model.review();
        assert_eq!(first, second);
        let value = serde_json::to_value(&first).expect("review JSON");
        for forbidden in ["winner", "recommended", "adoption", "rank"] {
            assert!(
                value.get(forbidden).is_none(),
                "review must not carry {forbidden}: {value}"
            );
        }
        assert_eq!(
            store
                .read_model(&experiment.id)
                .expect("read model")
                .review(),
            first,
            "a read-only projection leaves the registry unchanged"
        );
    }

    #[test]
    fn measurement_stages_are_derived_from_seal_state_and_kind() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        let baseline_fit = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        assert_eq!(baseline_fit.stage, MeasurementStage::Baseline);
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        let admission = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["admission report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.7}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("admission fitness");
        assert_eq!(admission.stage, MeasurementStage::Admission);
        let confirmation = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["confirmation report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.75}),
                Some(&seal.id),
                &[],
                FitnessKind::Confirmation,
            )
            .expect("confirmation fitness");
        assert_eq!(confirmation.stage, MeasurementStage::Confirmation);
        let held_out = store
            .record_final_evaluation(
                &experiment.id,
                &baseline.id,
                &["held-out report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.72}),
            )
            .expect("final evaluation");
        assert_eq!(held_out.stage, MeasurementStage::HeldOut);

        let loaded = store
            .fitness_for_experiment(&experiment.id)
            .expect("fitness readback");
        let stage = |id: &str| {
            loaded
                .iter()
                .find(|record| record.id == id)
                .map(|record| record.stage)
                .expect("stored stage")
        };
        assert_eq!(stage(&baseline_fit.id), MeasurementStage::Baseline);
        assert_eq!(stage(&admission.id), MeasurementStage::Admission);
        assert_eq!(stage(&confirmation.id), MeasurementStage::Confirmation);
        assert_eq!(
            store
                .final_evaluations_for_experiment(&experiment.id)
                .expect("final evaluation readback")[0]
                .stage,
            MeasurementStage::HeldOut
        );

        // Simulate legacy rows: the reader derives their stage from the seal
        // citation and leaves the stored column NULL (no fabricated backfill).
        for id in [&baseline_fit.id, &admission.id] {
            store
                .driver
                .execute(
                    "UPDATE fitness_records SET stage = NULL WHERE id = ?1",
                    &[DbValue::Text(id.clone())],
                )
                .expect("simulate legacy row");
        }
        let legacy = store
            .fitness_for_experiment(&experiment.id)
            .expect("legacy readback");
        let legacy_stage = |id: &str| {
            legacy
                .iter()
                .find(|record| record.id == id)
                .map(|record| record.stage)
                .expect("legacy stage")
        };
        assert_eq!(legacy_stage(&baseline_fit.id), MeasurementStage::Baseline);
        assert_eq!(legacy_stage(&admission.id), MeasurementStage::Admission);
        for id in [&baseline_fit.id, &admission.id] {
            let row = store
                .driver
                .query_optional(
                    "SELECT stage FROM fitness_records WHERE id = ?1",
                    &[DbValue::Text(id.clone())],
                )
                .expect("raw stage")
                .expect("row");
            assert!(row.get_str(0).is_err(), "legacy stage remains unbackfilled");
        }
    }

    #[test]
    fn confirmation_fitness_requires_a_seal_and_leaves_no_record() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        let error = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["confirmation report".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Confirmation,
            )
            .expect_err("pre-seal confirmation is refused");
        assert!(matches!(
            error,
            ExperimentationError::ConfirmationRequiresSeal
        ));
        assert!(
            store
                .fitness_for_experiment(&experiment.id)
                .expect("fitness")
                .is_empty(),
            "the refused confirmation leaves no stored row"
        );
    }

    #[test]
    fn experiment_key_converges_replays() {
        let store = store();
        let first = propose(&store, "skill", Some("key-1"));
        let second = propose(&store, "skill", Some("key-1"));
        assert_eq!(
            first.id, second.id,
            "a retried propose with the same key must converge, not duplicate"
        );
    }

    /// A DIFFERENT payload under a converged experiment_key is a typed
    /// refusal (dual-axis review Q3): the caller must learn its revision
    /// was not recorded — never receive the stale record in silence.
    #[test]
    fn experiment_key_refuses_a_different_payload() {
        let store = store();
        let first = propose(&store, "skill", Some("key-1"));
        let error = store
            .propose_experiment(ExperimentProposal {
                hypothesis: "A DIFFERENT hypothesis under the same key",
                layer: "skill",
                genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
                eval_set: &serde_json::json!({"task_set": "fixed-5", "pin_suites": ["lisp_eval_tool"]}),
                fitness_fn: "evaluator pass rate on the fixed set",
                noise_band: &serde_json::json!({"cost_band_pct": 10}),
                rubrics: &rubrics(),
                prediction: &Prediction {
                    claim: "variant B wins".to_string(),
                    confidence: 0.7,
                },
                budget: &serde_json::json!({"energy_budget": "one eval run", "max_runs": 18}),
                max_runs: 18,
                linked_goal_id: None,
                continues_experiment_id: None,
                experiment_key: Some("key-1"),
                design_spec: None,
            })
            .expect_err("a different payload under a converged key is refused");
        assert!(
            matches!(error, ExperimentationError::ExperimentKeyDiffers(_)),
            "got: {error:?}"
        );
        assert_eq!(
            store
                .experiment_by_key("key-1")
                .expect("original intact")
                .id,
            first.id,
            "the refusal leaves the stored record untouched"
        );
    }

    #[test]
    fn variant_key_converges_within_an_experiment() {
        let store = store();
        let experiment = propose(&store, "prompt_template", None);
        let first = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
        let second = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
        assert_eq!(
            first.id, second.id,
            "a retried register with the same key must converge, not duplicate"
        );
    }

    /// A DIFFERENT variant payload under a converged variant_key is a typed
    /// refusal (dual-axis review Q3) — same rule as the propose path.
    #[test]
    fn variant_key_refuses_a_different_payload() {
        let store = store();
        let experiment = propose(&store, "prompt_template", None);
        let first = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
        let error = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"name": "a different genotype"}),
                None,
                VARIANT_ROLE_CHALLENGER,
                Some("v1-key"),
            )
            .expect_err("a different payload under a converged key is refused");
        assert!(
            matches!(error, ExperimentationError::VariantKeyDiffers(_)),
            "got: {error:?}"
        );
        assert_eq!(
            store
                .variant_by_key(&experiment.id, "v1-key")
                .expect("lookup")
                .expect("original intact")
                .id,
            first.id
        );
    }

    #[test]
    fn parent_must_belong_to_the_same_experiment() {
        let store = store();
        let first = propose(&store, "skill", None);
        let second = propose(&store, "skill", None);
        let parent = variant(&store, &first.id, "parent", None, None);
        let error = store
            .register_variant(
                &second.id,
                &serde_json::json!({"name": "orphan"}),
                Some(&parent.id),
                VARIANT_ROLE_CHALLENGER,
                None,
            )
            .expect_err("cross-experiment parent");
        assert!(matches!(
            error,
            ExperimentationError::VariantNotInExperiment(_, _)
        ));
    }

    #[test]
    fn selection_verdict_validation() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        variant(&store, &experiment.id, "challenger", None, None);
        let error = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                None,
                &[],
                None,
                &[],
            )
            .expect_err("selected without a variant");
        assert!(matches!(
            error,
            ExperimentationError::SelectedWithoutVariant
        ));
        let error = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Rejected,
                None,
                &[],
                None,
                &[],
            )
            .expect_err("rejected without reasons");
        assert!(matches!(
            error,
            ExperimentationError::RejectedWithoutReasons
        ));
        // The closed vocabulary is parsed at the tool boundary; an unknown
        // token cannot reach the store as a typed resolution.
        assert!("maybe".parse::<ResolutionToken>().is_err());
        // A valid rejected selection still resolves the experiment.
        let (record, updated) = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Rejected,
                None,
                &["no variant beat the noise band".to_string()],
                None,
                &[],
            )
            .expect("rejected selection");
        assert_eq!(record.verdict, ResolutionToken::Rejected);
        assert_eq!(updated.status, ExperimentStatus::Resolved);
    }

    #[test]
    fn affirmative_selection_preconditions_are_enforced_by_the_store() {
        let store = store();
        let unsealed = propose(&store, "skill", None);
        let unsealed_variant = variant(&store, &unsealed.id, "challenger", None, None);
        for resolution in [
            ResolutionToken::Scientific(ScientificOutcome::Corroborated),
            ResolutionToken::Scientific(ScientificOutcome::Equivalence),
            ResolutionToken::Selected,
        ] {
            let selected = resolution
                .requires_selected_variant()
                .then_some(unsealed_variant.id.as_str());
            let error = store
                .record_selection_with_outcomes(
                    &unsealed.id,
                    resolution,
                    selected,
                    &[],
                    Some("algedonic test"),
                    &[],
                )
                .expect_err("unsealed affirmative resolution is refused");
            assert!(
                matches!(error, ExperimentationError::ExperimentNotSealed(_)),
                "{resolution:?}: {error:?}"
            );
        }

        // A seal attests baseline fitness even when that row records zero
        // runs, so the store's evidence check is reachable without MCP's
        // positive-run-count validation.
        let zero = propose(&store, "skill", None);
        let zero_baseline = variant_role(
            &store,
            &zero.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &zero.id,
                &zero_baseline.id,
                &["zero-run report".to_string()],
                0,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("zero-run baseline record");
        store
            .seal_experiment(&zero.id, &zero_baseline.id, Some(0.5), None)
            .expect("seal");
        let error = store
            .record_selection_with_outcomes(
                &zero.id,
                ResolutionToken::Scientific(ScientificOutcome::Corroborated),
                None,
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect_err("zero recorded evaluations are refused");
        assert_eq!(
            error.to_string(),
            format!(
                "cannot record affirmative scientific_outcome on experiment '{}' with zero recorded evaluations",
                zero.id
            )
        );
        assert!(matches!(
            error,
            ExperimentationError::SelectionWithoutEvidence(_)
        ));

        let sealed = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &sealed.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &sealed.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&sealed.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        let challenger = variant(&store, &sealed.id, "challenger", None, None);
        let error = store
            .record_selection_with_outcomes(
                &sealed.id,
                ResolutionToken::Selected,
                Some(&challenger.id),
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect_err("an unmeasured selected variant is refused");
        assert_eq!(
            error.to_string(),
            format!(
                "cannot select variant '{}' with zero recorded fitness or final-evaluation runs",
                challenger.id
            )
        );
        assert!(matches!(
            error,
            ExperimentationError::SelectionWithoutEvidence(_)
        ));
        // Measurement under the seal makes the same selection valid.
        store
            .record_fitness(
                &sealed.id,
                &challenger.id,
                &["challenger report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.8}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("challenger fitness");
        let (_, resolved) = store
            .record_selection_with_outcomes(
                &sealed.id,
                ResolutionToken::Selected,
                Some(&challenger.id),
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect("measured selection");
        assert_eq!(resolved.status, ExperimentStatus::Resolved);
    }

    #[test]
    fn non_affirmative_and_void_outcomes_resolve_unsealed_experiments_in_the_store() {
        let cases = [
            (ResolutionToken::Rejected, true),
            (
                ResolutionToken::Scientific(ScientificOutcome::Rejected),
                true,
            ),
            (
                ResolutionToken::Scientific(ScientificOutcome::Inconclusive),
                false,
            ),
            (
                ResolutionToken::Scientific(ScientificOutcome::MeasurementVoid),
                false,
            ),
            (
                ResolutionToken::Scientific(ScientificOutcome::DesignVoid),
                false,
            ),
        ];
        for (resolution, needs_reason) in cases {
            let store = store();
            let experiment = propose(&store, "skill", None);
            let reasons = needs_reason
                .then(|| vec!["falsified before measurement".to_string()])
                .unwrap_or_default();
            let (_, resolved) = store
                .record_selection_with_outcomes(
                    &experiment.id,
                    resolution,
                    None,
                    &reasons,
                    None,
                    &[],
                )
                .expect("non-affirmative resolution stays open on an unsealed experiment");
            assert_eq!(resolved.status, ExperimentStatus::Resolved);
        }
    }

    #[test]
    fn ancestry_walks_parents_oldest_first() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let v1 = variant(&store, &experiment.id, "v1", None, None);
        let v2 = variant(&store, &experiment.id, "v2", Some(&v1.id), None);
        let v3 = variant(&store, &experiment.id, "v3", Some(&v2.id), None);
        let ancestry = store.variant_ancestry(&v3.id).expect("ancestry");
        let ids: Vec<&str> = ancestry.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, vec![v1.id.as_str(), v2.id.as_str(), v3.id.as_str()]);
    }

    #[test]
    fn population_filters_by_layer_and_status() {
        let store = store();
        let skill = propose(&store, "skill", None);
        let template = propose(&store, "prompt_template", None);
        let all = store.population(None, None, None, 50).expect("all");
        assert_eq!(all.len(), 2);
        let skills = store
            .population(Some("skill"), None, None, 50)
            .expect("skills");
        assert_eq!(skills.len(), 1);
        assert_eq!(skills[0].id, skill.id);
        // Registering a variant moves the template experiment to running.
        variant(&store, &template.id, "v1", None, None);
        let running = store
            .population(
                Some("prompt_template"),
                Some(ExperimentStatus::Running.as_str()),
                None,
                50,
            )
            .expect("running");
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].id, template.id);
        let proposed = store
            .population(
                Some("skill"),
                Some(ExperimentStatus::Proposed.as_str()),
                None,
                50,
            )
            .expect("proposed");
        assert_eq!(proposed.len(), 1);
        assert_eq!(proposed[0].id, skill.id);
    }

    #[test]
    fn budget_refusal_at_the_boundary() {
        let store = store();
        let experiment = propose(&store, "skill", None); // max_runs = 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        // 9 recorded: 9/18 — fine.
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r1".to_string()],
                9,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("first half");
        // 9 more: exactly at the ceiling (18) — allowed (§P8.9 step 2: the
        // refusal is for records that would EXCEED the ceiling).
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r2".to_string()],
                9,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("at ceiling");
        // One more run would make 19 > 18 — typed refusal naming the
        // experiment, the would-be total, and the declared ceiling.
        let error = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r3".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("over ceiling");
        assert!(
            matches!(&error, ExperimentationError::BudgetExhausted(id, would_record, ceiling)
                if id == &experiment.id && *would_record == 19 && *ceiling == 18),
            "unexpected error: {error}"
        );
    }

    /// A-1: a max_runs above the i64 storage range must be rejected at the
    /// store boundary — an unchecked `as i64` cast wraps it negative, and a
    /// negative ceiling reads as an unspent budget forever (the budget
    /// refusal and the stuck-running sensor fail together). The defensive
    /// db_int floor rejects it even when a caller skips tool-boundary
    /// validation.
    #[test]
    fn oversized_max_runs_is_rejected_never_wrapped() {
        let store = store();
        let oversized = i64::MAX as u64 + 1; // 9223372036854775808 — wraps to i64::MIN
        let error = store
            .propose_experiment(ExperimentProposal {
                hypothesis: "Hypothesis",
                layer: "skill",
                genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
                eval_set: &serde_json::json!({"task_set": "fixed-5"}),
                fitness_fn: "evaluator pass rate on the fixed set",
                noise_band: &serde_json::json!({"cost_band_pct": 10}),
                rubrics: &rubrics(),
                prediction: &Prediction {
                    claim: "variant B wins".to_string(),
                    confidence: 0.7,
                },
                budget: &serde_json::json!({"max_runs": 18}),
                max_runs: oversized,
                linked_goal_id: None,
                continues_experiment_id: None,
                experiment_key: None,
                design_spec: None,
            })
            .expect_err("oversized max_runs rejected, never wrapped");
        assert!(
            matches!(&error, ExperimentationError::Serialization(_)),
            "unexpected error: {error}"
        );
        // No partially-inserted experiment row survives the refusal — the
        // ceiling column never carries a wrapped value.
        let population = store.population(None, None, None, 50).expect("population");
        assert!(population.is_empty(), "no residue behind the refusal");
    }

    /// A-1: the fitness-record defensive floor — an oversized run_count is
    /// rejected before the write, and the budget refusal it produces names
    /// the true recorded total, not an undercounted one.
    #[test]
    fn oversized_run_count_is_rejected_never_wrapped() {
        let store = store();
        let experiment = propose(&store, "skill", None); // max_runs = 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        let oversized = i64::MAX as u64 + 1;
        let error = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r1".to_string()],
                oversized,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("oversized run_count rejected, never wrapped");
        assert!(
            matches!(&error, ExperimentationError::Serialization(_)),
            "unexpected error: {error}"
        );
        // No partially-inserted fitness row survives behind the error.
        let fitness = store
            .fitness_for_experiment(&experiment.id)
            .expect("fitness list");
        assert!(fitness.is_empty(), "no residue behind the refusal");
    }

    /// A-1: the fitness budget predicate counts fitness records AND final
    /// evaluations — both consume the same declared budget (§P8.9 step 2),
    /// so a final evaluation followed by a fitness record cannot
    /// undercount and slip past the ceiling.
    #[test]
    fn fitness_budget_counts_final_evaluations_too() {
        let store = store();
        let experiment = propose(&store, "skill", None); // max_runs = 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        // Baseline fitness is required before a seal (SealFitnessMissing).
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r0".to_string()],
                3,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        // Seal so a final evaluation is possible.
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        // Final evaluation consumes 12 more of the 18-run budget.
        store
            .record_final_evaluation(
                &experiment.id,
                &baseline.id,
                &["fev1".to_string()],
                12,
                &serde_json::json!({}),
            )
            .expect("final evaluation");
        // A subsequent post-seal fitness record of 9 would total 3 + 12 + 9
        // = 24 > 18 — the OLD fitness predicate counted only fitness_records
        // (3) and let 3 + 9 = 12 through; the repaired predicate counts both
        // tables and refuses it.
        let error = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r1".to_string()],
                9,
                &serde_json::json!({}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect_err("fitness after final evaluation must count both");
        assert!(
            matches!(&error, ExperimentationError::BudgetExhausted(id, would_record, ceiling)
                if id == &experiment.id && *would_record == 24 && *ceiling == 18),
            "unexpected error: {error}"
        );
    }

    /// The snapshot's recorded-run total is the sum the budget refusal uses:
    /// fitness records plus final evaluations. Counting fitness alone left an
    /// experiment whose last runs were a final evaluation reading as under
    /// budget, so the stuck sensor never saw it (mcp-tool-review EX-01).
    #[test]
    fn health_snapshot_counts_final_evaluations_toward_recorded_runs() {
        let store = store();
        let experiment = propose(&store, "skill", None); // ceiling 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r1".to_string()],
                9,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        let snapshot = store.health_snapshot().expect("snapshot");
        assert_eq!(snapshot.experiments[0].recorded_runs, 9);
        assert!(
            snapshot.stuck_running(7).is_empty(),
            "9 of 18 runs recorded: not stuck"
        );

        store
            .record_final_evaluation(
                &experiment.id,
                &baseline.id,
                &["held-out".to_string()],
                9,
                &serde_json::json!({}),
            )
            .expect("final evaluation to the ceiling");
        let snapshot = store.health_snapshot().expect("snapshot");
        let row = &snapshot.experiments[0];
        assert_eq!(row.id, experiment.id);
        assert_eq!(row.max_runs, 18);
        assert_eq!(row.recorded_runs, 18, "fitness 9 + final evaluation 9");
        assert_eq!(
            snapshot.stuck_running(7),
            vec![experiment.id.clone()],
            "the whole budget is recorded with no selection: stuck"
        );

        store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&baseline.id),
                &[],
                Some("card 1"),
                &[],
            )
            .expect("selection");
        let snapshot = store.health_snapshot().expect("snapshot");
        assert_eq!(snapshot.experiments[0].status, ExperimentStatus::Resolved);
        assert!(snapshot.stuck_running(7).is_empty(), "resolved: not stuck");
    }

    /// D-3's stale set point measures inactivity, not age: an experiment
    /// created long ago but with a recent fitness record is still
    /// progressing and must not read as stuck.
    #[test]
    fn health_snapshot_staleness_uses_last_activity_not_creation() {
        let store = store();
        let experiment = propose(&store, "skill", None); // ceiling 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        let old = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
        store
            .driver
            .execute(
                "UPDATE experiments SET created_at = ?1 WHERE id = ?2",
                &[DbValue::Text(old), DbValue::Text(experiment.id.clone())],
            )
            .expect("age the experiment");
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r1".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("fitness");
        let snapshot = store.health_snapshot().expect("snapshot");
        assert!(
            snapshot.stuck_running(7).is_empty(),
            "recent activity keeps a long-running experiment healthy"
        );
    }

    #[test]
    fn snapshot_stuck_rules() {
        use crate::types::{ExperimentHealth, ExperimentationHealthSnapshot};
        let old = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
        let fresh = chrono::Utc::now().to_rfc3339();
        let row = |id: &str,
                   status: ExperimentStatus,
                   created_at: &str,
                   last_activity_at: &str,
                   recorded_runs: u64| {
            ExperimentHealth {
                id: id.to_string(),
                status,
                created_at: created_at.to_string(),
                last_activity_at: last_activity_at.to_string(),
                max_runs: 18,
                recorded_runs,
            }
        };
        let snapshot = ExperimentationHealthSnapshot {
            experiments: vec![
                // Running, no activity for 30 days: stuck on inactivity (D-3).
                row("exp_stale", ExperimentStatus::Running, &old, &old, 3),
                // Running, created 30 days ago but active today: healthy —
                // the stale rule reads last activity, not creation.
                row("exp_active_old", ExperimentStatus::Running, &old, &fresh, 3),
                // Running, fresh, whole budget recorded: stuck on spend.
                row("exp_spent", ExperimentStatus::Running, &fresh, &fresh, 18),
                // Running, fresh, under budget: healthy.
                row("exp_healthy", ExperimentStatus::Running, &fresh, &fresh, 3),
                // Proposed and old: the queue is not the running set.
                row("exp_queued", ExperimentStatus::Proposed, &old, &old, 0),
                // Resolved, old, budget spent: never stuck.
                row("exp_done", ExperimentStatus::Resolved, &old, &old, 18),
                // Running with an unreadable activity timestamp: reads as stuck.
                row(
                    "exp_bad_stamp",
                    ExperimentStatus::Running,
                    &fresh,
                    "not a timestamp",
                    0,
                ),
            ],
        };
        assert_eq!(
            snapshot.stuck_running(7),
            vec![
                "exp_stale".to_string(),
                "exp_spent".to_string(),
                "exp_bad_stamp".to_string()
            ]
        );
    }

    /// mcp-tool-review EX-15: the one-baseline rule and the proposed ->
    /// running flip hold under concurrent registration. The status check,
    /// the baseline check, the insert and the flip are one write
    /// transaction; before, they were four separate statements on pooled
    /// connections. Runs on a multi-connection file-backed pool, like the
    /// selection race below.
    #[test]
    fn concurrent_baseline_registrations_record_exactly_one_baseline() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("experimentation-baseline-race.db");
        let db_path = db_path.to_string_lossy().to_string();
        let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
        let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
        let experiment = propose(&store, "skill", None);

        let (winners, losers) = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for index in 0..6 {
                let store = Arc::clone(&store);
                let experiment_id = experiment.id.clone();
                handles.push(scope.spawn(move || {
                    store.register_variant(
                        &experiment_id,
                        &serde_json::json!({"name": format!("baseline-{index}")}),
                        None,
                        VARIANT_ROLE_BASELINE,
                        None,
                    )
                }));
            }
            let mut winners = 0;
            let mut losers = 0;
            for handle in handles {
                match handle.join().expect("registration thread") {
                    Ok(_) => winners += 1,
                    Err(ExperimentationError::DuplicateBaseline(..)) => losers += 1,
                    Err(other) => panic!("unexpected error: {other}"),
                }
            }
            (winners, losers)
        });
        assert_eq!(winners, 1, "exactly one baseline registers");
        assert_eq!(losers, 5, "the others are refused as a second baseline");
        let variants = store
            .variants_for_experiment(&experiment.id)
            .expect("variants");
        assert_eq!(variants.len(), 1, "exactly one variant row");
        assert_eq!(
            store
                .experiment_by_id(&experiment.id)
                .expect("reload")
                .status,
            ExperimentStatus::Running
        );
    }

    /// mcp-tool-review EX-15: the held-out rule holds under concurrent
    /// final evaluations. Measured before the fix (2026-11-12, this test, 40
    /// runs on the file-backed pool): in 6 runs, 2 or 3 of 8 concurrent final
    /// evaluations citing the SAME run ref were all accepted, because the
    /// overlap check and the insert were separate statements. They are now
    /// one write transaction.
    #[test]
    fn concurrent_final_evaluations_never_share_a_run_ref() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("experimentation-ref-race.db");
        let db_path = db_path.to_string_lossy().to_string();
        let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
        let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
        let experiment = propose(&store, "skill", None); // ceiling 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["base".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");

        let winners = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..8 {
                let store = Arc::clone(&store);
                let experiment_id = experiment.id.clone();
                let variant_id = baseline.id.clone();
                handles.push(scope.spawn(move || {
                    store.record_final_evaluation(
                        &experiment_id,
                        &variant_id,
                        &["held-out".to_string()],
                        1,
                        &serde_json::json!({}),
                    )
                }));
            }
            let mut winners = 0;
            for handle in handles {
                match handle.join().expect("final evaluation thread") {
                    Ok(_) => winners += 1,
                    Err(ExperimentationError::RunRefsNotDisjoint(_)) => {}
                    Err(other) => panic!("unexpected error: {other}"),
                }
            }
            winners
        });
        assert_eq!(winners, 1, "exactly one final evaluation takes the ref");
        assert_eq!(
            store
                .final_evaluations_for_experiment(&experiment.id)
                .expect("final evaluations")
                .len(),
            1
        );
    }

    /// mcp-tool-review EX-15: a seal accounts for every baseline record
    /// written before it. Each fitness record of the baseline either is
    /// listed in the seal's `baseline_fitness_ids` or cites the seal.
    /// Measured before the fix (2026-11-12, this test, 300 runs on the
    /// file-backed pool): 253 runs left 1 to 8 baseline records with no
    /// seal_id outside the seal's evidence, because the seal read the
    /// baseline's records and inserted itself in separate statements. Both
    /// are now one write transaction.
    #[test]
    fn a_seal_accounts_for_every_baseline_record_written_before_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("experimentation-seal-race.db");
        let db_path = db_path.to_string_lossy().to_string();
        let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
        let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
        let experiment = propose(&store, "skill", None); // ceiling 18
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["base-0".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("first baseline fitness");

        std::thread::scope(|scope| {
            let mut recorders = Vec::new();
            for index in 1..=8 {
                let store = Arc::clone(&store);
                let experiment_id = experiment.id.clone();
                let variant_id = baseline.id.clone();
                recorders.push(scope.spawn(move || {
                    store.record_fitness(
                        &experiment_id,
                        &variant_id,
                        &[format!("base-{index}")],
                        1,
                        &serde_json::json!({}),
                        None,
                        &[],
                        FitnessKind::Admission,
                    )
                }));
            }
            let sealer = {
                let store = Arc::clone(&store);
                let experiment_id = experiment.id.clone();
                let variant_id = baseline.id.clone();
                scope.spawn(move || {
                    store.seal_experiment(&experiment_id, &variant_id, Some(0.5), None)
                })
            };
            for recorder in recorders {
                match recorder.join().expect("recorder thread") {
                    Ok(_) | Err(ExperimentationError::SealCitationMissing(..)) => {}
                    Err(other) => panic!("unexpected error: {other}"),
                }
            }
            sealer
                .join()
                .expect("sealer thread")
                .expect("the seal lands");
        });

        let seal = store
            .seal_for_experiment(&experiment.id)
            .expect("seal read")
            .expect("sealed");
        let uncited = store
            .fitness_for_experiment(&experiment.id)
            .expect("baseline fitness")
            .into_iter()
            .filter(|record| record.variant_id == baseline.id && record.seal_id.is_none())
            .filter(|record| !seal.baseline_fitness_ids.contains(&record.id))
            .count();
        assert_eq!(
            uncited, 0,
            "a baseline record with no seal_id is missing from the seal's evidence"
        );
    }

    /// The §P8.9 follow-up (2026-10-01): concurrent selections on one
    /// experiment record exactly one fossil. The insert and the conditional
    /// resolve are ONE transaction; a loser's UPDATE sees the winner's
    /// committed status, rolls back its insert, and surfaces
    /// `ExperimentResolved` — never a double-recorded verdict. Runs on a
    /// multi-connection file-backed pool (the in-memory helper is
    /// max_size(1) and serializes at the pool, which cannot reproduce the
    /// race).
    #[test]
    fn concurrent_selections_record_exactly_one_fossil() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("experimentation-race.db");
        let db_path = db_path.to_string_lossy().to_string();
        let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
        let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));

        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        let variant = variant(&store, &experiment.id, "challenger", None, None);
        store
            .record_fitness(
                &experiment.id,
                &variant.id,
                &["challenger report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.8}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("challenger fitness");

        let (winners, losers) = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                let store = Arc::clone(&store);
                let experiment_id = experiment.id.clone();
                let variant_id = variant.id.clone();
                handles.push(scope.spawn(move || {
                    store.record_selection_with_outcomes(
                        &experiment_id,
                        ResolutionToken::Selected,
                        Some(&variant_id),
                        &[],
                        Some("algedonic test"),
                        &[],
                    )
                }));
            }
            let mut winners = 0;
            let mut losers = 0;
            for handle in handles {
                match handle.join().expect("selection thread") {
                    Ok(_) => winners += 1,
                    Err(ExperimentationError::ExperimentResolved(_)) => losers += 1,
                    Err(other) => panic!("unexpected error: {other}"),
                }
            }
            (winners, losers)
        });
        assert_eq!(winners, 1, "exactly one selection records");
        assert_eq!(losers, 3, "the losers surface ExperimentResolved");
        let selections = store
            .selections_for_experiment(&experiment.id)
            .expect("selections");
        assert_eq!(selections.len(), 1, "exactly one fossil row");
        assert_eq!(
            store
                .experiment_by_id(&experiment.id)
                .expect("reload")
                .status,
            ExperimentStatus::Resolved
        );
    }

    #[test]
    fn rubric_bundle_round_trips_on_the_declaration() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        assert_eq!(experiment.rubrics.len(), 2);
        assert_eq!(experiment.rubrics[0].id, "pass_rate_threshold");
        assert_eq!(experiment.rubrics[0].kind, RUBRIC_KIND_METRIC);
        assert_eq!(experiment.rubrics[1].kind, RUBRIC_KIND_IMPLEMENTATION);
    }

    #[test]
    fn rubric_validation_rejects_missing_kinds_duplicates_and_bad_ids() {
        let metric = || Rubric {
            id: "pass_rate".to_string(),
            description: "pass rate reaches threshold".to_string(),
            kind: RUBRIC_KIND_METRIC.to_string(),
            verification: RubricVerification::ReportRef {
                harness: "eval_harness".to_string(),
            },
            authority: None,
        };
        let implementation = || Rubric {
            id: "uses_gate".to_string(),
            description: "routes the gate through lisp_eval".to_string(),
            kind: RUBRIC_KIND_IMPLEMENTATION.to_string(),
            verification: RubricVerification::Contains {
                spec: "lisp_eval".to_string(),
            },
            authority: None,
        };
        // Empty bundle.
        assert!(matches!(
            validate_rubrics(&[]),
            Err(ExperimentationError::RubricsRequired)
        ));
        // Missing the metric rubric.
        assert!(matches!(
            validate_rubrics(&[implementation()]),
            Err(ExperimentationError::RubricsMissingKind(kind)) if kind == "metric"
        ));
        // Missing the implementation/grounded_report rubric.
        assert!(matches!(
            validate_rubrics(&[metric()]),
            Err(ExperimentationError::RubricsMissingKind(_))
        ));
        // Duplicate ids.
        let duplicate = vec![
            metric(),
            Rubric {
                id: "pass_rate".to_string(),
                description: "duplicate id".to_string(),
                kind: RUBRIC_KIND_GROUNDED_REPORT.to_string(),
                verification: RubricVerification::ReportRef {
                    harness: "eval_harness".to_string(),
                },
                authority: None,
            },
        ];
        assert!(matches!(
            validate_rubrics(&duplicate),
            Err(ExperimentationError::DuplicateRubricId(_))
        ));
        // Unknown kind.
        let unknown = vec![
            Rubric {
                id: "a".to_string(),
                description: "d".to_string(),
                kind: "vibe".to_string(),
                verification: RubricVerification::Contains {
                    spec: "x".to_string(),
                },
                authority: None,
            },
            implementation(),
        ];
        assert!(matches!(
            validate_rubrics(&unknown),
            Err(ExperimentationError::UnknownRubricKind(_))
        ));
        // Non-snake-case id.
        let bad_id = vec![
            Rubric {
                id: "PassRate".to_string(),
                ..metric()
            },
            implementation(),
        ];
        assert!(matches!(
            validate_rubrics(&bad_id),
            Err(ExperimentationError::RubricIdInvalid(_))
        ));
        // A valid bundle passes.
        assert!(validate_rubrics(&[metric(), implementation()]).is_ok());
    }

    #[test]
    fn variant_roles_are_enforced_one_baseline_and_parented_ablations() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        assert_eq!(baseline.role, VARIANT_ROLE_BASELINE);

        // Exactly one baseline — the refusal names the existing one.
        let error = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"name": "second baseline"}),
                None,
                VARIANT_ROLE_BASELINE,
                None,
            )
            .expect_err("second baseline refused");
        assert!(matches!(
            &error,
            ExperimentationError::DuplicateBaseline(id, existing)
                if id == &experiment.id && existing == &baseline.id
        ));

        // An ablation names its parent — the component it ablates.
        let error = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"name": "orphan ablation"}),
                None,
                VARIANT_ROLE_ABLATION,
                None,
            )
            .expect_err("unparented ablation refused");
        assert!(matches!(error, ExperimentationError::AblationWithoutParent));
        let ablation = variant_role(
            &store,
            &experiment.id,
            "no gate",
            Some(&baseline.id),
            None,
            VARIANT_ROLE_ABLATION,
        );
        assert_eq!(ablation.role, VARIANT_ROLE_ABLATION);
        assert_eq!(
            ablation.parent_variant_id.as_deref(),
            Some(baseline.id.as_str())
        );

        // Unknown roles are refused.
        let error = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"name": "vibe"}),
                None,
                "vibe",
                None,
            )
            .expect_err("unknown role refused");
        assert!(matches!(error, ExperimentationError::UnknownVariantRole(_)));

        // The default path registers a challenger.
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        assert_eq!(challenger.role, VARIANT_ROLE_CHALLENGER);
    }

    #[test]
    fn scientific_hypothesis_layer_round_trips() {
        // D2 (operator ruling 2026-10-15): the registry is the general lab
        // notebook — a scientific-hypothesis experiment declares and
        // queries like any other layer.
        let store = store();
        let experiment = propose(&store, "scientific_hypothesis", None);
        assert_eq!(experiment.layer, "scientific_hypothesis");
        let hypotheses = store
            .population(Some("scientific_hypothesis"), None, None, 50)
            .expect("population");
        assert_eq!(hypotheses.len(), 1);
        assert_eq!(hypotheses[0].id, experiment.id);
    }

    #[test]
    fn seal_freezes_the_contract_and_gates_challengers() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );

        // Pre-seal, a challenger cannot record fitness.
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        let error = store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["r".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("pre-seal challenger fitness refused");
        assert!(matches!(
            error,
            ExperimentationError::ExperimentNotSealed(_)
        ));

        // The baseline measures, then the seal freezes the contract.
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline run".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal");
        assert_eq!(seal.baseline_variant_id, baseline.id);
        assert_eq!(seal.baseline_fitness_ids.len(), 1);
        assert_eq!(seal.fingerprint.len(), 64, "SHA-256 hex");

        // An identical retried seal converges on the existing record.
        let retried = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("replay converges");
        assert_eq!(retried.id, seal.id);

        // A different seal attempt is a typed refusal.
        let error = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.7), None)
            .expect_err("different seal refused");
        assert!(matches!(error, ExperimentationError::AlreadySealed(_, _)));

        // Post-seal, challenger fitness cites the seal.
        let fitness = store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["challenger run".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.8}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("post-seal challenger fitness");
        assert_eq!(fitness.seal_id.as_deref(), Some(seal.id.as_str()));

        // Without the citation, post-seal fitness is refused.
        let error = store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["r".to_string()],
                1,
                &serde_json::json!({}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("missing citation refused");
        assert!(matches!(
            error,
            ExperimentationError::SealCitationMissing(_, _)
        ));

        // A wrong citation is refused.
        let error = store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["r".to_string()],
                1,
                &serde_json::json!({}),
                Some("seal_other"),
                &[],
                FitnessKind::Admission,
            )
            .expect_err("wrong seal refused");
        assert!(matches!(error, ExperimentationError::SealMismatch(_, _)));
    }

    #[test]
    fn seal_headroom_and_baseline_role_are_enforced() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r".to_string()],
                1,
                &serde_json::json!({"pass_rate": 1.0}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("saturated baseline fitness");

        // A saturated baseline is the no-headroom void condition (§5 Q6).
        let error = store
            .seal_experiment(&experiment.id, &baseline.id, Some(1.0), None)
            .expect_err("saturation refused");
        assert!(matches!(
            error,
            ExperimentationError::NoHeadroom(rate) if rate == 1.0
        ));

        // An out-of-range rate is invalid input.
        let error = store
            .seal_experiment(&experiment.id, &baseline.id, Some(1.5), None)
            .expect_err("out-of-range rate refused");
        assert!(matches!(
            error,
            ExperimentationError::SealPassRateInvalid(_)
        ));

        // The seal's variant must carry the baseline role.
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        let error = store
            .seal_experiment(&experiment.id, &challenger.id, Some(0.6), None)
            .expect_err("non-baseline seal refused");
        assert!(matches!(
            error,
            ExperimentationError::SealBaselineMismatch(_, _)
        ));

        // An unmeasured baseline cannot seal.
        let fresh = propose(&store, "skill", None);
        let fresh_baseline = variant_role(
            &store,
            &fresh.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        let error = store
            .seal_experiment(&fresh.id, &fresh_baseline.id, Some(0.6), None)
            .expect_err("unmeasured baseline refused");
        assert!(matches!(error, ExperimentationError::SealFitnessMissing));
    }

    #[test]
    fn seal_fingerprint_is_deterministic_over_the_contract() {
        let store = store();
        let seal_baseline = |experiment: &ExperimentRecord| -> SealRecord {
            let baseline = variant_role(
                &store,
                &experiment.id,
                "baseline",
                None,
                None,
                VARIANT_ROLE_BASELINE,
            );
            store
                .record_fitness(
                    &experiment.id,
                    &baseline.id,
                    &["r".to_string()],
                    1,
                    &serde_json::json!({"pass_rate": 0.5}),
                    None,
                    &[],
                    FitnessKind::Admission,
                )
                .expect("baseline fitness");
            store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
                .expect("seal")
        };
        // Identical declarations seal to identical fingerprints.
        let first = propose(&store, "skill", None);
        let second = propose(&store, "skill", None);
        let first_seal = seal_baseline(&first);
        let second_seal = seal_baseline(&second);
        assert_eq!(first_seal.fingerprint, second_seal.fingerprint);

        // A different contract seals to a different fingerprint.
        let third = store
            .propose_experiment(ExperimentProposal {
                hypothesis: "Different contract",
                layer: "skill",
                genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
                eval_set: &serde_json::json!({"task_set": "fixed-5"}),
                fitness_fn: "evaluator pass rate on the fixed set",
                noise_band: &serde_json::json!({"cost_band_pct": 20}),
                rubrics: &rubrics(),
                prediction: &Prediction {
                    claim: "c".to_string(),
                    confidence: 0.7,
                },
                budget: &serde_json::json!({"max_runs": 18}),
                max_runs: 18,
                linked_goal_id: None,
                continues_experiment_id: None,
                experiment_key: None,
                design_spec: None,
            })
            .expect("propose");
        let third_seal = seal_baseline(&third);
        assert_ne!(first_seal.fingerprint, third_seal.fingerprint);
    }

    #[test]
    fn final_evaluation_requires_seal_disjointness_and_budget() {
        let store = store();
        let experiment = propose(&store, "skill", None); // max_runs = 18

        // No seal — the final evaluation requires one (P3).
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        let error = store
            .record_final_evaluation(
                &experiment.id,
                &baseline.id,
                &["r".to_string()],
                1,
                &serde_json::json!({}),
            )
            .expect_err("unsealed final evaluation refused");
        assert!(matches!(
            error,
            ExperimentationError::ExperimentNotSealed(_)
        ));

        // The sealed flow: baseline (3 runs) + seal + challenger (3 runs).
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["b1".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal");
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["c1".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.8}),
                Some(&seal.id),
                &[],
                FitnessKind::Admission,
            )
            .expect("challenger fitness");

        // A reused run ref is a typed refusal naming the overlap.
        let error = store
            .record_final_evaluation(
                &experiment.id,
                &challenger.id,
                &["c1".to_string()],
                3,
                &serde_json::json!({}),
            )
            .expect_err("overlapping refs refused");
        assert!(matches!(
            error,
            ExperimentationError::RunRefsNotDisjoint(overlap) if overlap == vec!["c1".to_string()]
        ));

        // A disjoint selection set records under the seal and the budget.
        let final_eval = store
            .record_final_evaluation(
                &experiment.id,
                &challenger.id,
                &["f1".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.85}),
            )
            .expect("final evaluation");
        assert_eq!(final_eval.seal_id, seal.id);
        assert_eq!(final_eval.variant_id, challenger.id);
        let readback = store
            .final_evaluations_for_experiment(&experiment.id)
            .expect("readback");
        assert_eq!(readback.len(), 1);
        assert_eq!(readback[0].id, final_eval.id);

        // The budget counts fitness + final evaluations: 9 recorded, a
        // 10-run final evaluation would make 19 > 18 — typed refusal.
        let error = store
            .record_final_evaluation(
                &experiment.id,
                &challenger.id,
                &["f2".to_string()],
                10,
                &serde_json::json!({}),
            )
            .expect_err("over ceiling refused");
        assert!(matches!(
            error,
            ExperimentationError::BudgetExhausted(id, would, ceiling)
                if id == experiment.id && would == 19 && ceiling == 18
        ));
    }

    // ── Scientific-design evolution (task `f1a90cd2`) ────────────────────

    /// Propose an experiment carrying a typed `DesignSpec` — the scientific
    /// declaration the artifact-only `propose` helper cannot express.
    fn propose_design(
        store: &ExperimentationStore,
        design_spec: &serde_json::Value,
    ) -> ExperimentRecord {
        store
            .propose_experiment(ExperimentProposal {
                hypothesis: "Carrier exposure versus targeting dominates ADC efficacy",
                layer: "scientific_hypothesis",
                genotype_refs: &["experimental-design/design-spec-v1".to_string()],
                eval_set: &serde_json::json!({"schema": "experimental-design-registry-adapter-v1"}),
                fitness_fn: "primary interaction confidence width relative to the ratified margin",
                noise_band: &serde_json::json!({"tie_rule": "within the practical margin"}),
                rubrics: &rubrics(),
                prediction: &Prediction {
                    claim: "targeting contributes a practically meaningful advantage".to_string(),
                    confidence: 0.6,
                },
                budget: &serde_json::json!({"max_runs": 24}),
                max_runs: 24,
                linked_goal_id: None,
                continues_experiment_id: None,
                experiment_key: None,
                design_spec: Some(design_spec),
            })
            .expect("propose with design")
    }

    fn design_spec(stopping: &str) -> serde_json::Value {
        serde_json::json!({
            "spec_version": "design-spec-v1",
            "spec_id": "adc-factorial-v1",
            "design_family": "blocked_factorial",
            "stopping": stopping,
        })
    }

    /// Register the baseline arm and record its fitness — the pre-seal
    /// preamble every seal test needs.
    fn baseline_with_fitness(
        store: &ExperimentationStore,
        experiment_id: &str,
        pass_rate: f64,
    ) -> VariantRecord {
        let baseline = variant_role(
            store,
            experiment_id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                experiment_id,
                &baseline.id,
                &["baseline report".to_string()],
                2,
                &serde_json::json!({"pass_rate": pass_rate}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        baseline
    }

    /// Criterion 1: a typed, versioned `design_spec` is stored and read back
    /// through the record; a legacy eval_set-only declaration carries `None`.
    #[test]
    fn design_spec_is_stored_and_read_back() {
        let store = store();
        let with_design = propose_design(&store, &design_spec("fixed: all branches once"));
        assert_eq!(
            with_design
                .design_spec
                .as_ref()
                .and_then(|v| v.get("spec_id")),
            Some(&serde_json::json!("adc-factorial-v1")),
        );
        let readback = store.experiment_by_id(&with_design.id).expect("readback");
        assert!(readback.design_spec.is_some());

        // Legacy artifact declaration: no design_spec.
        let legacy = propose(&store, "skill", None);
        assert!(legacy.design_spec.is_none());
    }

    /// The store persists whatever design object it is handed — the
    /// version check is a tool-boundary contract (`validate_design_spec`,
    /// pinned in `tool_behavior.rs`), matching the `validate_rubrics` split.
    /// This pins the store half: an arbitrary object round-trips.
    #[test]
    fn store_round_trips_the_design_object_verbatim() {
        let store = store();
        let design = serde_json::json!({"spec_version": "design-spec-v1", "nested": {"a": 1}});
        let experiment = propose_design(&store, &design);
        assert_eq!(experiment.design_spec.as_ref(), Some(&design));
    }

    /// Criterion 1 (fingerprint): changing only the DesignSpec yields a
    /// different seal fingerprint — post-seal design drift is refused, not
    /// silently reused.
    #[test]
    fn design_spec_joins_the_seal_fingerprint() {
        let store = store();
        let seal_for = |stopping: &str| -> SealRecord {
            let experiment = propose_design(&store, &design_spec(stopping));
            let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
            store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
                .expect("seal")
        };
        let fixed = seal_for("fixed: all branches once");
        let sequential = seal_for("sequential: stop at 3 matches");
        assert_ne!(fixed.fingerprint, sequential.fingerprint);

        // A design-less legacy seal fingerprints stably (design_spec → null).
        let legacy = propose(&store, "skill", None);
        let legacy_baseline = baseline_with_fitness(&store, &legacy.id, 0.6);
        let a = store
            .seal_experiment(&legacy.id, &legacy_baseline.id, Some(0.6), None)
            .expect("legacy seal");
        assert!(a.baseline_pass_rate == Some(0.6));
        assert!(a.scientific_headroom.is_none());
    }

    /// A retried headroom seal converges only on the IDENTICAL attestation
    /// (dual-axis review H6): a different scientific_headroom under the
    /// same seal is a different attempt — AlreadySealed, never a silent
    /// convergence.
    #[test]
    fn a_headroom_seal_refuses_a_different_headroom_on_replay() {
        let store = store();
        let experiment = propose_design(&store, &design_spec("fixed"));
        let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
        let headroom = ScientificHeadroom {
            design_family: "single_arm".to_string(),
            criterion: "the single-arm interval width is below the ratified margin".to_string(),
            evidence: vec!["power simulation report".to_string()],
        };
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
            .expect("headroom seal");

        // An identical retry converges on the existing record.
        let retried = store
            .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
            .expect("identical replay converges");
        assert_eq!(retried.id, seal.id);

        // A different headroom attestation is a different attempt.
        let different = ScientificHeadroom {
            design_family: "single_arm".to_string(),
            criterion: "A DIFFERENT criterion under the same seal".to_string(),
            evidence: vec!["power simulation report".to_string()],
        };
        let error = store
            .seal_experiment(&experiment.id, &baseline.id, None, Some(&different))
            .expect_err("different headroom refused");
        assert!(matches!(error, ExperimentationError::AlreadySealed(_, _)));
    }

    /// Criterion 2: a design-family seal attests `scientific_headroom` with no
    /// baseline pass rate; supplying both or neither is a typed refusal.
    /// Covers the single-arm and observational-estimation design families.
    #[test]
    fn scientific_headroom_replaces_the_pass_rate() {
        let store = store();
        for family in ["single_arm", "observational_estimation"] {
            let experiment = propose_design(&store, &design_spec("fixed"));
            let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
            let headroom = ScientificHeadroom {
                design_family: family.to_string(),
                criterion: "the estimate interval width is below the ratified margin".to_string(),
                evidence: vec!["power simulation report".to_string()],
            };
            let seal = store
                .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
                .expect("headroom seal");
            assert!(seal.baseline_pass_rate.is_none());
            assert_eq!(
                seal.scientific_headroom
                    .as_ref()
                    .map(|h| h.design_family.as_str()),
                Some(family)
            );
        }

        let headroom = ScientificHeadroom {
            design_family: "single_arm".to_string(),
            criterion: "the single-arm interval width is below the ratified margin".to_string(),
            evidence: vec!["power simulation report".to_string()],
        };

        // Both supplied → typed refusal.
        let both = propose_design(&store, &design_spec("fixed"));
        let both_baseline = baseline_with_fitness(&store, &both.id, 0.6);
        let error = store
            .seal_experiment(&both.id, &both_baseline.id, Some(0.6), Some(&headroom))
            .expect_err("both attestations refused");
        assert!(matches!(
            error,
            ExperimentationError::SealAttestationConflict
        ));

        // Neither supplied → typed refusal.
        let neither = propose_design(&store, &design_spec("fixed"));
        let neither_baseline = baseline_with_fitness(&store, &neither.id, 0.6);
        let error = store
            .seal_experiment(&neither.id, &neither_baseline.id, None, None)
            .expect_err("no attestation refused");
        assert!(matches!(
            error,
            ExperimentationError::SealAttestationConflict
        ));
    }

    /// Every scientific outcome is stored on its own field under its own
    /// name, with no variant required; only `rejected` needs a reason.
    #[test]
    fn every_scientific_outcome_is_stored_as_itself() {
        for outcome in ScientificOutcome::ALL {
            let store = store();
            let experiment = propose_design(&store, &design_spec("fixed"));
            let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
            store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
                .expect("seal");
            let reasons: Vec<String> = if *outcome == ScientificOutcome::Rejected {
                vec!["no variant beat the margin".to_string()]
            } else {
                Vec::new()
            };
            let (selection, resolved) = store
                .record_selection_with_outcomes(
                    &experiment.id,
                    ResolutionToken::Scientific(*outcome),
                    None,
                    &reasons,
                    Some("algedonic test"),
                    &[],
                )
                .expect("selection");
            assert_eq!(selection.scientific_outcome, Some(*outcome));
            assert_eq!(selection.verdict, ResolutionToken::Scientific(*outcome));
            assert_eq!(resolved.status, ExperimentStatus::Resolved);
        }
    }

    /// Criterion 3 (vocabulary): the typed resolution parses only its closed
    /// vocabularies. An unknown token is a parse failure at the tool boundary,
    /// and a scientific outcome is never renamed selected/rejected.
    #[test]
    fn scientific_outcome_vocabulary_is_closed() {
        assert!("proved".parse::<ScientificOutcome>().is_err());
        assert!("proved".parse::<ResolutionToken>().is_err());
        assert_eq!(
            "rejected".parse::<ScientificOutcome>(),
            Ok(ScientificOutcome::Rejected)
        );
        assert_eq!(
            "inconclusive".parse::<ResolutionToken>(),
            Ok(ResolutionToken::Scientific(ScientificOutcome::Inconclusive))
        );
        assert_eq!(
            "selected".parse::<ResolutionToken>(),
            Ok(ResolutionToken::Selected)
        );
    }

    /// Criterion 4 (legacy): a legacy artifact experiment still seals with a
    /// pass rate and resolves selected/rejected — the scientific vocabulary
    /// is additive, never a replacement.
    #[test]
    fn legacy_artifact_experiments_are_unchanged() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = baseline_with_fitness(&store, &experiment.id, 0.5);
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("legacy seal");
        assert_eq!(seal.baseline_pass_rate, Some(0.5));
        let (selection, updated) = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&baseline.id),
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect("legacy selection");
        assert_eq!(selection.verdict, ResolutionToken::Selected);
        assert!(selection.scientific_outcome.is_none());
        assert_eq!(updated.status, ExperimentStatus::Resolved);
    }

    /// EX-17 item 3 pin: `max_runs` is stored in its dedicated column only,
    /// stripped from the stored `budget` JSON (while preserving all other
    /// budget keys), and legacy rows that still carry `max_runs` inside
    /// `budget` converge on identical replay.
    #[test]
    fn budget_json_does_not_duplicate_max_runs_and_legacy_rows_still_replay() {
        let store = store();
        let created = propose(&store, "skill", Some("ex17-key"));
        assert_eq!(created.max_runs, 18);
        assert!(
            created.budget.get("max_runs").is_none(),
            "stored budget JSON must not duplicate max_runs: {}",
            created.budget
        );
        assert_eq!(created.budget["energy_budget"], "one eval run");

        // Replaying with the original caller payload (including max_runs)
        // converges onto the existing experiment.
        let replayed = propose(&store, "skill", Some("ex17-key"));
        assert_eq!(replayed.id, created.id);

        // Simulate a legacy row whose `budget` JSON still carries `max_runs`:
        // replay must still converge and read `max_runs` from the column.
        store
            .driver
            .execute(
                "UPDATE experiments SET budget = ?1 WHERE id = ?2",
                &[
                    DbValue::Text(r#"{"energy_budget":"one eval run","max_runs":18}"#.to_string()),
                    DbValue::Text(created.id.clone()),
                ],
            )
            .expect("simulate legacy row");
        let legacy_replayed = propose(&store, "skill", Some("ex17-key"));
        assert_eq!(legacy_replayed.id, created.id);
        assert_eq!(legacy_replayed.max_runs, 18);
    }

    /// EX-17 item 4 pin: `population_summaries` returns compact rows without
    /// large declaration blobs.
    #[test]
    fn population_summaries_returns_compact_fields() {
        let store = store();
        let created = propose(&store, "skill", None);
        let summaries = store
            .population_summaries(Some("skill"), None, None, 10)
            .expect("summaries");
        assert_eq!(summaries.len(), 1);
        let summary = &summaries[0];
        assert_eq!(summary.id, created.id);
        assert_eq!(summary.hypothesis, created.hypothesis);
        assert_eq!(summary.layer, "skill");
        assert_eq!(summary.status, ExperimentStatus::Proposed);
        assert_eq!(summary.max_runs, 18);
        assert_eq!(summary.prediction.confidence, 0.7);
        let json = serde_json::to_value(summary).expect("serialize summary");
        for omitted in [
            "eval_set",
            "rubrics",
            "genotype_refs",
            "noise_band",
            "budget",
            "design_spec",
            "fitness_fn",
        ] {
            assert!(
                json.get(omitted).is_none(),
                "summary must omit heavy field {omitted}"
            );
        }
    }

    #[test]
    fn disqualifier_and_pinned_authority_validate_and_reject_unknown() {
        use crate::types::{
            RUBRIC_AUTHORITIES, RUBRIC_AUTHORITY_DETERMINISTIC, RUBRIC_AUTHORITY_NAMED_HUMAN,
            RUBRIC_AUTHORITY_PINNED_AI_JUDGE, RUBRIC_KIND_DISQUALIFIER,
        };
        let bundle = vec![
            Rubric {
                id: "pass_rate".to_string(),
                description: "pass rate reaches threshold".to_string(),
                kind: RUBRIC_KIND_METRIC.to_string(),
                verification: RubricVerification::ReportRef {
                    harness: "eval_harness".to_string(),
                },
                authority: Some(RUBRIC_AUTHORITY_DETERMINISTIC.to_string()),
            },
            Rubric {
                id: "grounded_report_ok".to_string(),
                description: "blinded report passes rubric".to_string(),
                kind: RUBRIC_KIND_GROUNDED_REPORT.to_string(),
                verification: RubricVerification::ReportRef {
                    harness: "blinded_assessor".to_string(),
                },
                authority: Some(RUBRIC_AUTHORITY_PINNED_AI_JUDGE.to_string()),
            },
            Rubric {
                id: "no_hardcoded_bypass".to_string(),
                description: "voids payout if agent hardcodes test outputs".to_string(),
                kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
                verification: RubricVerification::NotContains {
                    spec: "HARDCODED_BYPASS".to_string(),
                },
                authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.to_string()),
            },
        ];
        assert_eq!(RUBRIC_AUTHORITIES.len(), 3);
        assert!(validate_rubrics(&bundle).is_ok());

        let bad_auth = vec![
            Rubric {
                authority: Some("self_graded".to_string()),
                ..bundle[0].clone()
            },
            bundle[1].clone(),
        ];
        assert!(matches!(
            validate_rubrics(&bad_auth),
            Err(ExperimentationError::UnknownRubricAuthority(a)) if a == "self_graded"
        ));
    }

    #[test]
    fn fitness_declared_assumptions_round_trip_and_reject_blank() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let baseline = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"v": "base"}),
                None,
                VARIANT_ROLE_BASELINE,
                None,
            )
            .expect("baseline");
        let assumptions = vec![
            "assumes fixed OpenRouter embedding model".to_string(),
            "assumes single-tenant local SQLCipher store".to_string(),
        ];
        let recorded = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["run-1".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &assumptions,
                FitnessKind::Admission,
            )
            .expect("fitness with assumptions");
        assert_eq!(recorded.declared_assumptions, assumptions);

        let loaded = store
            .fitness_for_experiment(&experiment.id)
            .expect("load fitness");
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].declared_assumptions, assumptions);

        let blank_err = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["run-2".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &["  ".to_string()],
                FitnessKind::Admission,
            )
            .expect_err("blank assumption must be rejected");
        assert!(matches!(
            blank_err,
            ExperimentationError::Empty("declared_assumptions entry")
        ));
    }

    /// Loop-closure reopen/recovery check (testing-protocol.md §4):
    /// a full lifecycle (propose → variants → baseline fitness → seal →
    /// challenger fitness → final evaluation → selection fossil) written to a
    /// file-backed SQLite store must survive closing the pool and reopening a
    /// fresh store over the same file, preserving lineage, seal fingerprint,
    /// declared assumptions, budget accounting, and replay convergence.
    #[test]
    fn file_backed_store_reopens_with_full_lifecycle_state_intact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db_path = dir.path().join("experimentation-reopen.db");
        let db_path_str = db_path.to_string_lossy().to_string();

        let (
            experiment_id,
            baseline_id,
            challenger_id,
            ablation_id,
            seal_id,
            seal_fingerprint,
            final_eval_id,
            selection_id,
        ) = {
            let pool = SqliteDriver::file_pool(&db_path_str).expect("file pool 1");
            let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
                Arc::new(SqliteDriver::new_labeled(pool, db_path_str.as_str()));
            let store = ExperimentationStore::with_driver(driver).expect("store 1");

            let experiment = propose(&store, "skill", Some("reopen-key"));
            let baseline = store
                .register_variant(
                    &experiment.id,
                    &serde_json::json!({"v": "base"}),
                    None,
                    VARIANT_ROLE_BASELINE,
                    Some("base-key"),
                )
                .expect("baseline");
            let challenger = store
                .register_variant(
                    &experiment.id,
                    &serde_json::json!({"v": "challenger"}),
                    Some(&baseline.id),
                    VARIANT_ROLE_CHALLENGER,
                    Some("challenger-key"),
                )
                .expect("challenger");
            let ablation = store
                .register_variant(
                    &experiment.id,
                    &serde_json::json!({"v": "ablation"}),
                    Some(&challenger.id),
                    VARIANT_ROLE_ABLATION,
                    None,
                )
                .expect("ablation");

            store
                .record_fitness(
                    &experiment.id,
                    &baseline.id,
                    &["run-base-1".to_string()],
                    2,
                    &serde_json::json!({"pass_rate": 0.6}),
                    None,
                    &["fixed local eval harness".to_string()],
                    FitnessKind::Admission,
                )
                .expect("baseline fitness");

            let seal = store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
                .expect("seal");

            store
                .record_fitness(
                    &experiment.id,
                    &challenger.id,
                    &["run-chal-1".to_string()],
                    3,
                    &serde_json::json!({"pass_rate": 0.85}),
                    Some(&seal.id),
                    &["same eval harness as baseline".to_string()],
                    FitnessKind::Admission,
                )
                .expect("challenger fitness");

            let final_eval = store
                .record_final_evaluation(
                    &experiment.id,
                    &challenger.id,
                    &["held-out-1".to_string()],
                    4,
                    &serde_json::json!({"pass_rate": 0.88}),
                )
                .expect("final eval");

            let (selection, _) = store
                .record_selection_with_outcomes(
                    &experiment.id,
                    ResolutionToken::Selected,
                    Some(&challenger.id),
                    &[],
                    Some("algedonic-card-42"),
                    &[],
                )
                .expect("selection");

            (
                experiment.id,
                baseline.id,
                challenger.id,
                ablation.id,
                seal.id,
                seal.fingerprint,
                final_eval.id,
                selection.id,
            )
        };

        // Reopen the exact file from scratch in a fresh pool + store.
        let pool2 = SqliteDriver::file_pool(&db_path_str).expect("file pool 2");
        let driver2: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool2, db_path_str.as_str()));
        let reopened = ExperimentationStore::with_driver(driver2).expect("store 2");

        let loaded_exp = reopened
            .experiment_by_id(&experiment_id)
            .expect("experiment survives reopen");
        assert_eq!(loaded_exp.status, ExperimentStatus::Resolved);
        assert_eq!(loaded_exp.max_runs, 18);

        let variants = reopened
            .variants_for_experiment(&experiment_id)
            .expect("variants survive reopen");
        assert_eq!(variants.len(), 3);
        let ancestry = reopened
            .variant_ancestry(&ablation_id)
            .expect("ancestry survives reopen");
        let ancestry_ids: Vec<&str> = ancestry.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(
            ancestry_ids,
            vec![
                baseline_id.as_str(),
                challenger_id.as_str(),
                ablation_id.as_str()
            ]
        );

        let seal = reopened
            .seal_for_experiment(&experiment_id)
            .expect("seal query")
            .expect("seal survives reopen");
        assert_eq!(seal.id, seal_id);
        assert_eq!(seal.fingerprint, seal_fingerprint);
        assert_eq!(seal.baseline_fitness_ids.len(), 1);

        let fitness = reopened
            .fitness_for_experiment(&experiment_id)
            .expect("fitness survives reopen");
        assert_eq!(fitness.len(), 2);
        assert_eq!(
            fitness[0].declared_assumptions,
            vec!["fixed local eval harness".to_string()]
        );
        assert_eq!(
            fitness[1].declared_assumptions,
            vec!["same eval harness as baseline".to_string()]
        );

        let final_evals = reopened
            .final_evaluations_for_experiment(&experiment_id)
            .expect("final evals survive reopen");
        assert_eq!(final_evals.len(), 1);
        assert_eq!(final_evals[0].id, final_eval_id);
        assert_eq!(final_evals[0].run_count, 4);

        let selections = reopened
            .selections_for_experiment(&experiment_id)
            .expect("selection survives reopen");
        assert_eq!(selections.len(), 1);
        assert_eq!(selections[0].id, selection_id);
        assert_eq!(selections[0].verdict, ResolutionToken::Selected);
        assert_eq!(
            selections[0].selected_variant_id.as_deref(),
            Some(challenger_id.as_str())
        );
        assert_eq!(
            selections[0].algedonic_reference.as_deref(),
            Some("algedonic-card-42")
        );

        // Replay convergence still holds after reopen.
        let replayed = propose(&reopened, "skill", Some("reopen-key"));
        assert_eq!(replayed.id, experiment_id);
    }

    mod prop_tests {
        use super::*;
        use proptest::prelude::*;
        use std::collections::HashSet;

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(32))]

            /// Seal fingerprint determinism & sensitivity: identical contract
            /// declarations produce identical 64-hex SHA-256 fingerprints,
            /// while mutating `fitness_fn`, `eval_set`, or `noise_band`
            /// changes the fingerprint.
            #[test]
            fn seal_fingerprint_is_deterministic_and_sensitive_to_contract_fields(
                fitness_fn in "[a-z][a-z0-9 _-]{2,24}",
                eval_tag in "[a-z][a-z0-9_-]{1,16}",
                cost_band in 1u64..100,
                delta_band in 1u64..50,
            ) {
                let store = store();
                let make_and_seal = |f_fn: &str, e_tag: &str, band: u64| -> String {
                    let genotype = vec![".agents/skills/self-improvement/SKILL.md".to_string()];
                    let eval_set = serde_json::json!({ "task_set": e_tag });
                    let noise_band = serde_json::json!({ "cost_band_pct": band });
                    let rubrics = rubrics();
                    let prediction = Prediction {
                        claim: "variant wins".to_string(),
                        confidence: 0.7,
                    };
                    let budget = serde_json::json!({ "max_runs": 10 });
                    let exp = store
                        .propose_experiment(ExperimentProposal {
                            hypothesis: "test hypothesis",
                            layer: "skill",
                            genotype_refs: &genotype,
                            eval_set: &eval_set,
                            fitness_fn: f_fn,
                            noise_band: &noise_band,
                            rubrics: &rubrics,
                            prediction: &prediction,
                            budget: &budget,
                            max_runs: 10,
                            design_spec: None,
                            linked_goal_id: None,
                            continues_experiment_id: None,
                            experiment_key: None,
                        })
                        .expect("propose");
                    let base = baseline_with_fitness(&store, &exp.id, 0.5);
                    store
                        .seal_experiment(&exp.id, &base.id, Some(0.5), None)
                        .expect("seal")
                        .fingerprint
                };

                let fp1 = make_and_seal(&fitness_fn, &eval_tag, cost_band);
                let fp2 = make_and_seal(&fitness_fn, &eval_tag, cost_band);
                prop_assert_eq!(fp1.len(), 64);
                prop_assert_eq!(&fp1, &fp2);

                let fp_diff_fn = make_and_seal(&format!("{fitness_fn}_mut"), &eval_tag, cost_band);
                prop_assert_ne!(&fp1, &fp_diff_fn);

                let fp_diff_eval = make_and_seal(&fitness_fn, &format!("{eval_tag}_mut"), cost_band);
                prop_assert_ne!(&fp1, &fp_diff_eval);

                let fp_diff_band = make_and_seal(&fitness_fn, &eval_tag, cost_band + delta_band);
                prop_assert_ne!(&fp1, &fp_diff_band);
            }

            /// Budget conservation & run-ref disjointness across arbitrary
            /// post-seal sequences of fitness and final-evaluation records:
            /// 1. Stored total runs never exceed `max_runs`.
            /// 2. Any call that would exceed `max_runs` returns `BudgetExhausted`
            ///    and leaves stored run totals unchanged.
            /// 3. Every accepted `final_evaluation_record` uses run refs strictly
            ///    disjoint from all prior fitness and final-eval run refs, and
            ///    no subsequent `fitness_record` may reuse a final-eval run ref.
            #[test]
            fn budget_and_disjoint_run_refs_conserve_across_arbitrary_sequences(
                max_runs in 2u64..=16,
                ops in prop::collection::vec((any::<bool>(), 1u64..=5, 0u8..=7), 1..=12),
            ) {
                let store = store();
                let genotype = vec![".agents/skills/self-improvement/SKILL.md".to_string()];
                let eval_set = serde_json::json!({ "task_set": "fixed-5" });
                let noise_band = serde_json::json!({ "cost_band_pct": 10 });
                let rubrics = rubrics();
                let prediction = Prediction {
                    claim: "variant wins".to_string(),
                    confidence: 0.7,
                };
                let budget = serde_json::json!({ "max_runs": max_runs });
                let exp = store
                    .propose_experiment(ExperimentProposal {
                        hypothesis: "budget and disjointness invariant",
                        layer: "skill",
                        genotype_refs: &genotype,
                        eval_set: &eval_set,
                        fitness_fn: "pass_rate",
                        noise_band: &noise_band,
                        rubrics: &rubrics,
                        prediction: &prediction,
                        budget: &budget,
                        max_runs,
                        design_spec: None,
                        linked_goal_id: None,
                        continues_experiment_id: None,
                        experiment_key: None,
                    })
                    .expect("propose");
                let baseline = store
                    .register_variant(
                        &exp.id,
                        &serde_json::json!({"v": "base"}),
                        None,
                        VARIANT_ROLE_BASELINE,
                        None,
                    )
                    .expect("baseline");
                let challenger = store
                    .register_variant(
                        &exp.id,
                        &serde_json::json!({"v": "chal"}),
                        Some(&baseline.id),
                        VARIANT_ROLE_CHALLENGER,
                        None,
                    )
                    .expect("challenger");
                store
                    .record_fitness(
                        &exp.id,
                        &baseline.id,
                        &["ref-base".to_string()],
                        1,
                        &serde_json::json!({"pass_rate": 0.5}),
                        None,
                        &[],
                        FitnessKind::Admission,
                    )
                    .expect("baseline fitness");
                let seal = store
                    .seal_experiment(&exp.id, &baseline.id, Some(0.5), None)
                    .expect("seal");

                let mut used_runs: u64 = 1;
                let mut fitness_refs: HashSet<String> = HashSet::from(["ref-base".to_string()]);
                let mut final_refs: HashSet<String> = HashSet::new();

                for (is_final, run_count, ref_idx) in ops {
                    let run_ref = format!("ref-{ref_idx}");
                    let would_exceed = used_runs + run_count > max_runs;
                    if is_final {
                        let overlaps = fitness_refs.contains(&run_ref) || final_refs.contains(&run_ref);
                        let res = store.record_final_evaluation(
                            &exp.id,
                            &challenger.id,
                            std::slice::from_ref(&run_ref),
                            run_count,
                            &serde_json::json!({"pass_rate": 0.8}),
                        );
                        if overlaps {
                            prop_assert!(
                                matches!(res, Err(ExperimentationError::RunRefsNotDisjoint(_))),
                                "expected RunRefsNotDisjoint, got {res:?}"
                            );
                        } else if would_exceed {
                            prop_assert!(
                                matches!(res, Err(ExperimentationError::BudgetExhausted(..))),
                                "expected BudgetExhausted, got {res:?}"
                            );
                        } else {
                            prop_assert!(res.is_ok(), "unexpected error: {res:?}");
                            used_runs += run_count;
                            final_refs.insert(run_ref);
                        }
                    } else {
                        let overlaps_final = final_refs.contains(&run_ref);
                        let res = store.record_fitness(
                            &exp.id,
                            &challenger.id,
                            std::slice::from_ref(&run_ref),
                            run_count,
                            &serde_json::json!({"pass_rate": 0.7}),
                            Some(&seal.id),
                            &[],
                            FitnessKind::Admission,
                        );
                        if overlaps_final {
                            prop_assert!(
                                matches!(res, Err(ExperimentationError::RunRefsNotDisjoint(_))),
                                "expected RunRefsNotDisjoint, got {res:?}"
                            );
                        } else if would_exceed {
                            prop_assert!(
                                matches!(res, Err(ExperimentationError::BudgetExhausted(..))),
                                "expected BudgetExhausted, got {res:?}"
                            );
                        } else {
                            prop_assert!(res.is_ok(), "unexpected error: {res:?}");
                            used_runs += run_count;
                            fitness_refs.insert(run_ref);
                        }
                    }
                }

                let stored_fitness_runs: u64 = store
                    .fitness_for_experiment(&exp.id)
                    .expect("load fitness")
                    .iter()
                    .map(|r| r.run_count)
                    .sum();
                let stored_final_runs: u64 = store
                    .final_evaluations_for_experiment(&exp.id)
                    .expect("load final evals")
                    .iter()
                    .map(|r| r.run_count)
                    .sum();
                prop_assert_eq!(stored_fitness_runs + stored_final_runs, used_runs);
                prop_assert!(used_runs <= max_runs);
                prop_assert!(fitness_refs.is_disjoint(&final_refs));
            }
        }
    }

    #[test]
    fn reliability_readback_uses_typed_registry_fields() {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let assessment = store
            .reliability_for_experiment(&experiment.id)
            .expect("reliability readback");

        // No seal yet: binary headroom is unknown, and the layer has no
        // prior experiments. The test fixture's rubrics carry no
        // disqualifier, so that flag is present too.
        assert!(
            assessment
                .flags
                .contains(&crate::reliability::ReliabilityFlag::SparseHistory)
        );
        assert!(
            assessment
                .flags
                .contains(&crate::reliability::ReliabilityFlag::MissingDisqualifier)
        );
        assert!(
            !assessment
                .flags
                .contains(&crate::reliability::ReliabilityFlag::NoHeadroomRisk)
        );
        assert!(
            assessment
                .rationale
                .iter()
                .any(|line| line.contains("design-family seal"))
        );
    }

    fn resolve_rejected(
        store: &ExperimentationStore,
        layer: &str,
        reason: &str,
    ) -> ExperimentRecord {
        let experiment = propose(store, layer, None);
        store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Rejected,
                None,
                &[reason.to_string()],
                None,
                &[],
            )
            .expect("reject");
        experiment
    }

    #[test]
    fn reliability_features_normalize_selection_fossils() {
        let store = store();
        resolve_rejected(&store, "skill", "no-headroom (§5 Q6): baseline saturated");
        resolve_rejected(
            &store,
            "skill",
            "NO HEADROOM — the predeclared eval set does not discriminate",
        );
        resolve_rejected(&store, "skill", "No_Headroom: baseline at ceiling");
        resolve_rejected(
            &store,
            "skill",
            "drift-twin instrument: measurement-void for calibration purposes",
        );
        resolve_rejected(&store, "skill", "MEASUREMENT VOID — instrument unusable");
        resolve_rejected(&store, "skill", "tie within the declared 30pp noise band");
        let typed_void = propose(&store, "skill", None);
        store
            .record_selection_with_outcomes(
                &typed_void.id,
                ResolutionToken::Scientific(ScientificOutcome::MeasurementVoid),
                None,
                &[],
                None,
                &[],
            )
            .expect("typed measurement void");

        let probe = propose(&store, "skill", None);
        let features = store
            .read_model(&probe.id)
            .expect("read model")
            .reliability_features();
        assert_eq!(features.prior_experiments, 7);
        assert_eq!(
            features.prior_no_headroom, 3,
            "literal, upper-case/space, and underscore no-headroom fossils all count"
        );
        assert_eq!(
            features.prior_measurement_voids, 3,
            "two worded and one typed measurement-void fossil all count"
        );
    }

    fn propose_eval_set(
        store: &ExperimentationStore,
        eval_set: &serde_json::Value,
    ) -> Result<ExperimentRecord, ExperimentationError> {
        store.propose_experiment(ExperimentProposal {
            hypothesis: "eval-set declaration probe",
            layer: "skill",
            genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
            eval_set,
            fitness_fn: "evaluator pass rate",
            noise_band: &serde_json::json!({"cost_band_pct": 10}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "c".to_string(),
                confidence: 0.7,
            },
            budget: &serde_json::json!({"max_runs": 18}),
            max_runs: 18,
            linked_goal_id: None,
            continues_experiment_id: None,
            experiment_key: None,
            design_spec: None,
        })
    }

    #[test]
    fn eval_set_columns_are_added_to_a_legacy_schema() {
        let driver = SqliteDriver::in_memory_driver();
        driver
            .execute_batch(
                "CREATE TABLE experiments (\
                     id TEXT PRIMARY KEY, \
                     experiment_key TEXT UNIQUE, \
                     hypothesis TEXT NOT NULL, \
                     layer TEXT NOT NULL, \
                     genotype_refs TEXT NOT NULL, \
                     eval_set TEXT NOT NULL, \
                     fitness_fn TEXT NOT NULL, \
                     noise_band TEXT NOT NULL, \
                     prediction TEXT NOT NULL, \
                     budget TEXT NOT NULL, \
                     max_runs INTEGER NOT NULL, \
                     linked_goal_id TEXT, \
                     rubrics TEXT NOT NULL, \
                     design_spec TEXT, \
                     status TEXT NOT NULL, \
                     created_at TEXT NOT NULL \
                 );",
            )
            .expect("legacy schema");
        let store = ExperimentationStore::with_driver(driver).expect("guarded migration");
        store
            .driver
            .execute(
                "INSERT INTO experiments \
                 (id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, noise_band, \
                  prediction, budget, max_runs, rubrics, status, created_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                &[
                    DbValue::Text("exp_legacy".to_string()),
                    DbValue::Text("legacy declaration".to_string()),
                    DbValue::Text("skill".to_string()),
                    DbValue::Text("[]".to_string()),
                    DbValue::Text("{}".to_string()),
                    DbValue::Text("pass rate".to_string()),
                    DbValue::Text("{}".to_string()),
                    DbValue::Text("{\"claim\":\"c\",\"confidence\":0.5}".to_string()),
                    DbValue::Text("{}".to_string()),
                    DbValue::Integer(1),
                    DbValue::Text("[]".to_string()),
                    DbValue::Text(ExperimentStatus::Proposed.as_str().to_string()),
                    DbValue::Text("2026-01-01T00:00:00Z".to_string()),
                ],
            )
            .expect("legacy row");
        let record = store.experiment_by_id("exp_legacy").expect("read legacy");
        assert_eq!(record.eval_set_size, None);
        assert_eq!(record.eval_set_unit, None);
    }

    #[test]
    fn eval_set_size_is_verified_from_the_canonical_items_and_defaults_to_unknown() {
        let store = store();
        // Size omitted: the registry computes it from the canonical items.
        let computed = propose_eval_set(
            &store,
            &serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [{"id": "a"}, {"id": "b"}, {"id": "c"}]
            }),
        )
        .expect("computed");
        assert_eq!(computed.eval_set_size, Some(3));
        assert_eq!(computed.eval_set_unit.as_deref(), Some("task"));

        // Size present: verified against the items and round-tripped.
        let verified = propose_eval_set(
            &store,
            &serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [{"id": "a"}, {"id": "b"}],
                "eval_set_size": 2
            }),
        )
        .expect("verified");
        let reread = store.experiment_by_id(&verified.id).expect("reread");
        assert_eq!(reread.eval_set_size, Some(2));
        assert_eq!(reread.eval_set_unit.as_deref(), Some("task"));

        // No reserved keys: unknown, never inferred.
        let unknown =
            propose_eval_set(&store, &serde_json::json!({"task_set": "fixed-5"})).expect("unknown");
        assert_eq!(unknown.eval_set_size, None);
        assert_eq!(unknown.eval_set_unit, None);
    }

    #[test]
    fn eval_set_size_validation_refuses_bad_declarations() {
        let store = store();
        for eval_set in [
            // Declared size outside the canonical shape is never stored.
            serde_json::json!({"eval_set_size": 12, "eval_set_unit": "task"}),
            serde_json::json!({"eval_set_unit": "task"}),
            serde_json::json!({"eval_set_items": [1, 2]}),
            serde_json::json!({
                "eval_set_schema": "eval-set-v2",
                "eval_set_unit": "task",
                "eval_set_items": [1]
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_items": [1]
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "widgets",
                "eval_set_items": [1]
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": "two"
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": []
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2],
                "eval_set_size": 3
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2],
                "eval_set_size": 0
            }),
        ] {
            let error = propose_eval_set(&store, &eval_set).expect_err("refused");
            assert!(
                matches!(error, ExperimentationError::EvalSetSizeInvalid(_)),
                "{eval_set}"
            );
        }
    }

    #[test]
    fn eval_set_size_changes_the_seal_fingerprint() {
        let store = store();
        let seal_baseline = |experiment: &ExperimentRecord| -> SealRecord {
            let baseline = variant_role(
                &store,
                &experiment.id,
                "baseline",
                None,
                None,
                VARIANT_ROLE_BASELINE,
            );
            store
                .record_fitness(
                    &experiment.id,
                    &baseline.id,
                    &["r".to_string()],
                    1,
                    &serde_json::json!({"pass_rate": 0.5}),
                    None,
                    &[],
                    FitnessKind::Admission,
                )
                .expect("baseline fitness");
            store
                .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
                .expect("seal")
        };
        let small = propose_eval_set(
            &store,
            &serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2, 3, 4, 5]
            }),
        )
        .expect("small");
        let large = propose_eval_set(
            &store,
            &serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
            }),
        )
        .expect("large");
        assert_ne!(
            seal_baseline(&small).fingerprint,
            seal_baseline(&large).fingerprint,
            "the declared size lives in eval_set, so the seal fingerprint covers it"
        );
    }

    #[test]
    fn reliability_features_carry_verified_eval_set_size() {
        let store = store();
        let declared = propose_eval_set(
            &store,
            &serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
            }),
        )
        .expect("declared");
        assert_eq!(
            store
                .read_model(&declared.id)
                .expect("read model")
                .reliability_features()
                .eval_set_size,
            Some(12)
        );

        let unknown =
            propose_eval_set(&store, &serde_json::json!({"task_set": "fixed-5"})).expect("unknown");
        assert_eq!(
            store
                .read_model(&unknown.id)
                .expect("read model")
                .reliability_features()
                .eval_set_size,
            None
        );
    }

    #[test]
    fn dispatch_reservation_replays_and_spends_budget_once() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 2);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        let reservation = DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "step-1",
            request_digest: "digest-a",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 1,
        };

        let first = store.reserve_dispatch(reservation).expect("reserve");
        let receipt = match first {
            DispatchReservationOutcome::Reserved(receipt) => receipt,
            DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
        };
        assert_eq!(receipt.status, "reserved");
        assert_eq!(store.used_run_count(&experiment.id).expect("used"), 1);

        // Replaying the same step returns the existing receipt and spends nothing.
        let replay = store.reserve_dispatch(reservation).expect("replay");
        assert!(matches!(replay, DispatchReservationOutcome::Existing(_)));
        assert_eq!(store.used_run_count(&experiment.id).expect("used"), 1);

        // A second step that would exceed max_runs is refused.
        let over = store.reserve_dispatch(DispatchReservation {
            step_id: "step-2",
            run_count: 2,
            ..reservation
        });
        assert!(matches!(
            over,
            Err(ExperimentationError::BudgetExhausted(..))
        ));

        // Pre-seal, a challenger may not dispatch.
        let challenger = variant(&store, &experiment.id, "challenger", None, None);
        let refused = store.reserve_dispatch(DispatchReservation {
            variant_id: &challenger.id,
            step_id: "challenger-step",
            ..reservation
        });
        assert!(matches!(
            refused,
            Err(ExperimentationError::DispatchRequiresBaseline(_))
        ));

        let done = store
            .complete_dispatch(
                &receipt.id,
                "success",
                Some("scripted"),
                Some("A"),
                None,
                None,
            )
            .expect("complete");
        assert_eq!(done.status, "success");
        assert_eq!(done.result_text.as_deref(), Some("A"));
        let read = store
            .dispatch_receipt_by_step(&experiment.id, &baseline.id, "step-1")
            .expect("read")
            .expect("receipt present");
        assert_eq!(read.id, receipt.id);
    }

    #[test]
    fn dispatch_receipts_count_toward_the_fitness_budget() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 2);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .reserve_dispatch(DispatchReservation {
                experiment_id: &experiment.id,
                variant_id: &baseline.id,
                step_id: "step-1",
                request_digest: "digest-a",
                destination: "ipc:///tmp/test.sock",
                requested_model: "OpenRouter/test",
                mode: "scripted",
                run_count: 2,
            })
            .expect("reserve the whole budget");

        let error = store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect_err("a dispatch reservation spends the same budget");
        assert!(
            matches!(error, ExperimentationError::BudgetExhausted(..)),
            "{error:?}"
        );
    }

    #[test]
    fn review_budget_matches_enforcement_after_dispatch() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 10);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .reserve_dispatch(DispatchReservation {
                experiment_id: &experiment.id,
                variant_id: &baseline.id,
                step_id: "budget-step",
                request_digest: "digest-budget",
                destination: "ipc:///tmp/test.sock",
                requested_model: "OpenRouter/test",
                mode: "scripted",
                run_count: 2,
            })
            .expect("reserve dispatch");
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        assert_eq!(store.used_run_count(&experiment.id).expect("used"), 5);
        let model = store.read_model(&experiment.id).expect("read model");
        assert_eq!(model.budget.recorded_runs, 5);
        assert_eq!(model.budget.fitness_final_runs, 3);
        assert_eq!(model.budget.dispatch_runs, 2);
        assert_eq!(model.budget.remaining_runs, 5);
    }

    #[test]
    fn health_snapshot_counts_dispatch_runs_toward_the_ceiling() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 10);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .reserve_dispatch(DispatchReservation {
                experiment_id: &experiment.id,
                variant_id: &baseline.id,
                step_id: "health-step",
                request_digest: "digest-health",
                destination: "ipc:///tmp/test.sock",
                requested_model: "OpenRouter/test",
                mode: "scripted",
                run_count: 4,
            })
            .expect("reserve dispatch");
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                2,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        let snapshot = store.health_snapshot().expect("health snapshot");
        let row = snapshot
            .experiments
            .iter()
            .find(|row| row.id == experiment.id)
            .expect("experiment health row");
        assert_eq!(row.recorded_runs, 6);
    }

    #[test]
    fn dispatch_usage_round_trips_and_preserves_unreported() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 10);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        let reserved = store
            .reserve_dispatch(DispatchReservation {
                experiment_id: &experiment.id,
                variant_id: &baseline.id,
                step_id: "usage-step",
                request_digest: "digest-usage",
                destination: "ipc:///tmp/test.sock",
                requested_model: "OpenRouter/test",
                mode: "live",
                run_count: 1,
            })
            .expect("reserve usage step");
        let receipt = match reserved {
            DispatchReservationOutcome::Reserved(receipt) => receipt,
            DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
        };
        let done = store
            .complete_dispatch(
                &receipt.id,
                "success",
                Some("test-model"),
                Some("answer"),
                None,
                Some(DispatchTokenUsage {
                    prompt_tokens: 11,
                    completion_tokens: 7,
                    total_tokens: 18,
                }),
            )
            .expect("complete with reported usage");
        assert_eq!(done.prompt_tokens, Some(11));
        assert_eq!(done.completion_tokens, Some(7));
        assert_eq!(done.total_tokens, Some(18));
        assert!(done.usage_reported);

        let read = store
            .dispatch_receipt_by_step(&experiment.id, &baseline.id, "usage-step")
            .expect("read")
            .expect("receipt present");
        assert_eq!(read.prompt_tokens, Some(11));
        assert_eq!(read.completion_tokens, Some(7));
        assert_eq!(read.total_tokens, Some(18));
        assert!(read.usage_reported);
        let json = serde_json::to_value(&read).expect("receipt json");
        for key in [
            "prompt_tokens",
            "completion_tokens",
            "total_tokens",
            "usage_reported",
        ] {
            assert!(json.get(key).is_some(), "receipt JSON lacks {key}");
        }

        let reserved = store
            .reserve_dispatch(DispatchReservation {
                experiment_id: &experiment.id,
                variant_id: &baseline.id,
                step_id: "unreported-step",
                request_digest: "digest-unreported",
                destination: "ipc:///tmp/test.sock",
                requested_model: "OpenRouter/test",
                mode: "scripted",
                run_count: 1,
            })
            .expect("reserve unreported step");
        let receipt = match reserved {
            DispatchReservationOutcome::Reserved(receipt) => receipt,
            DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
        };
        let done = store
            .complete_dispatch(
                &receipt.id,
                "success",
                Some("scripted"),
                Some("answer"),
                None,
                None,
            )
            .expect("complete without usage");
        assert_eq!(done.prompt_tokens, None);
        assert_eq!(done.completion_tokens, None);
        assert_eq!(done.total_tokens, None);
        assert!(!done.usage_reported);
    }

    #[test]
    fn dispatch_usage_migration_preserves_unreported_legacy_rows() {
        let driver = SqliteDriver::in_memory_driver();
        driver
            .execute(
                "CREATE TABLE dispatch_receipts ( \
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
                     UNIQUE (experiment_id, variant_id, step_id) \
                 )",
                &[],
            )
            .expect("legacy dispatch schema");
        driver
            .execute(
                "INSERT INTO dispatch_receipts \
                 (id, experiment_id, variant_id, step_id, request_digest, destination, \
                  requested_model, mode, status, reported_model, result_text, error, \
                  run_count, created_at) \
                 VALUES ('legacy', 'exp', 'var', 'step', 'digest', 'ipc:///tmp/test.sock', \
                         'OpenRouter/test', 'live', 'success', 'model', 'answer', NULL, \
                         3, '2026-12-16T00:00:00+00:00')",
                &[],
            )
            .expect("legacy receipt");
        let store = ExperimentationStore::with_driver(driver).expect("migrated store");
        let receipt = store
            .dispatch_receipt_by_id("legacy")
            .expect("read legacy")
            .expect("legacy receipt present");
        assert_eq!(receipt.run_count, 3);
        assert_eq!(receipt.prompt_tokens, None);
        assert_eq!(receipt.completion_tokens, None);
        assert_eq!(receipt.total_tokens, None);
        assert!(!receipt.usage_reported);
    }

    #[test]
    fn seal_after_resolution_is_refused() {
        let store = store();
        let experiment = propose_with(&store, "skill", None, None, 10);
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal");
        store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&baseline.id),
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect("resolve");

        let error = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect_err("a resolved experiment cannot be sealed again");
        assert!(
            matches!(error, ExperimentationError::ExperimentResolved(_)),
            "{error:?}"
        );
    }
}
