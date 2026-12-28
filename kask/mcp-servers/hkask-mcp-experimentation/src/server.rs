//! Experimentation MCP server — the experiment registry (repair plan §P8).
//!
//! One server owns the durable record of experiments: declaration
//! with a pre-registered prediction, variant registration with lineage,
//! fitness records (caller-asserted report refs, stored not verified),
//! selection fossils, lineage reads, and population queries. The registry is the single record path —
//! superseded retention mechanisms are deleted in the same change that
//! lands this server, never run alongside it (§P8.7-Q5).
//!
//! What reaches a model: the editor forwards a tool description only up to
//! its first sentence within 200 bytes (`build_request_tools`), and forwards
//! the input schema whole. So each description leads with one complete
//! sentence, and every rule a caller must follow is stated on the parameter
//! it constrains. `descriptions_lead_with_a_complete_sentence` pins the first.

use std::sync::Arc;

use hkask_mcp_server::server::{McpToolError, execute_tool};
use hkask_types::McpErrorKind;
use hkask_types::template::LLMParameters;
use hkask_types::tool_schema::optional_string_enum;
use hkask_types::{AnyJsonValue, ChatMessage, InferenceError};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_handler, tool_router};
use schemars::{JsonSchema, json_schema};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use hkask_experimentation::store::{
    DispatchReservation, DispatchReservationOutcome, ExperimentationStore,
};
use hkask_experimentation::types::{
    DispatchTokenUsage, DisqualifierOutcome, ExperimentStatus, ExperimentationError, FitnessKind,
    LAYERS, Prediction, ResolutionToken, Rubric, ScientificHeadroom, ScientificOutcome,
    VARIANT_ROLE_CHALLENGER, VARIANT_ROLES, validate_design_spec, validate_rubrics,
};

hkask_mcp_server::mcp_server!(
    pub struct ExperimentationServer {
        pub store: Arc<ExperimentationStore>,
        pub reliability_settings: hkask_experimentation::reliability::ReliabilitySettings,
    } = crate::ontology::annotate;
);

/// Classify [`ExperimentationError`] for MCP dispatch under the canonical
/// contract: a caller-named record that does not exist is `not_found`; input
/// that is malformed or outside a closed set is `invalid_argument`; a request
/// the registry's current state refuses is `failed_precondition`; a store
/// fault is `internal`.
pub fn map_experimentation_error(error: ExperimentationError) -> McpToolError {
    match error {
        ExperimentationError::ExperimentNotFound(_)
        | ExperimentationError::ContinuationNotFound(_)
        | ExperimentationError::VariantNotFound(_)
        | ExperimentationError::ArtifactNotFound(_)
        | ExperimentationError::DispatchNotFound(_) => McpToolError::not_found(error.to_string()),
        ExperimentationError::VariantNotInExperiment(..)
        | ExperimentationError::UnknownLayer(_)
        | ExperimentationError::BlankOptional(_)
        | ExperimentationError::ConfidenceOutOfRange(_)
        | ExperimentationError::BudgetMissingMaxRuns(_)
        | ExperimentationError::InvalidExpectedProgressInterval(_)
        | ExperimentationError::RunCountInvalid(_)
        | ExperimentationError::UnknownVerdict(_)
        | ExperimentationError::SelectedWithoutVariant
        | ExperimentationError::RejectedWithoutReasons
        | ExperimentationError::Empty(_)
        | ExperimentationError::BadTimestamp(_)
        | ExperimentationError::RubricsRequired
        | ExperimentationError::RubricsMissingKind(_)
        | ExperimentationError::UnknownRubricKind(_)
        | ExperimentationError::UnknownRubricAuthority(_)
        | ExperimentationError::InvalidDisqualifierAuthority(..)
        | ExperimentationError::UnknownDisqualifierOutcome(_)
        | ExperimentationError::DuplicateDisqualifierOutcome(_)
        | ExperimentationError::DuplicateRubricId(_)
        | ExperimentationError::RubricIdInvalid(_)
        | ExperimentationError::UnknownVariantRole(_)
        | ExperimentationError::AblationWithoutParent
        | ExperimentationError::UnknownScientificOutcome(_)
        | ExperimentationError::SelectionResolutionConflict(_)
        | ExperimentationError::DesignSpecInvalid(_)
        | ExperimentationError::EvalSetSizeInvalid(_)
        | ExperimentationError::ExperimentKeyDiffers(_)
        | ExperimentationError::VariantKeyDiffers(_)
        | ExperimentationError::SealAttestationConflict
        | ExperimentationError::ScientificHeadroomIncomplete
        | ExperimentationError::SealBaselineMismatch(..)
        | ExperimentationError::SealMismatch(..)
        | ExperimentationError::SealPassRateInvalid(_)
        | ExperimentationError::RunRefsNotDisjoint(_) => {
            McpToolError::invalid_argument(error.to_string())
        }
        ExperimentationError::ExperimentResolved(_)
        | ExperimentationError::DispatchDigestConflict(..)
        | ExperimentationError::DispatchDigestMismatch { .. }
        | ExperimentationError::DispatchRequiresBaseline(_)
        | ExperimentationError::DuplicateBaseline(..)
        | ExperimentationError::BudgetExhausted(..)
        | ExperimentationError::AlreadySealed(..)
        | ExperimentationError::ExperimentNotSealed(_)
        | ExperimentationError::ConfirmationRequiresSeal
        | ExperimentationError::SealCitationMissing(..)
        | ExperimentationError::NoHeadroom(_)
        | ExperimentationError::SealFitnessMissing
        | ExperimentationError::DisqualifierOutcomeMissing(_)
        | ExperimentationError::DisqualifierTriggered(_)
        | ExperimentationError::DisqualifierEvidenceMissing(_)
        | ExperimentationError::AffirmativeSelectionMissingReview
        | ExperimentationError::SelectionWithoutEvidence(_) => {
            McpToolError::new(McpErrorKind::FailedPrecondition, error.to_string())
        }
        ExperimentationError::Database(_)
        | ExperimentationError::Serialization(_)
        | ExperimentationError::InvalidStoredSelection(_) => {
            McpToolError::internal(error.to_string())
        }
    }
}

/// Reject empty/whitespace-only required string fields as invalid_argument.
fn require_non_empty(label: &'static str, value: &str) -> Result<(), McpToolError> {
    if value.trim().is_empty() {
        return Err(map_experimentation_error(ExperimentationError::Empty(
            label,
        )));
    }
    Ok(())
}

/// An optional id or key is omitted or meaningful, never blank: a blank
/// replay key would bind every later blank-keyed call to one record, and a
/// blank id would be stored as a reference to nothing.
fn reject_blank(label: &'static str, value: Option<&str>) -> Result<(), McpToolError> {
    if value.is_some_and(|text| text.trim().is_empty()) {
        return Err(map_experimentation_error(
            ExperimentationError::BlankOptional(label),
        ));
    }
    Ok(())
}

fn require_runs(runs: &[String], run_count: u64) -> Result<(), McpToolError> {
    if runs.is_empty() || runs.iter().any(|run| run.trim().is_empty()) {
        return Err(map_experimentation_error(ExperimentationError::Empty(
            "runs",
        )));
    }
    if run_count == 0 || run_count > i64::MAX as u64 {
        return Err(map_experimentation_error(
            ExperimentationError::RunCountInvalid(run_count),
        ));
    }
    Ok(())
}

/// The exact destination a dispatch will use: the editor IPC socket when
/// configured, otherwise the provider route for the requested model.
fn dispatch_destination(model: &str) -> String {
    let socket = std::env::var("HKASK_INFERENCE_SOCKET").ok();
    let config = hkask_inference::InferenceConfig::from_env();
    dispatch_destination_with(model, socket.as_deref(), &config)
}

fn dispatch_destination_with(
    model: &str,
    socket: Option<&str>,
    config: &hkask_inference::InferenceConfig,
) -> String {
    if let Some(path) = socket.filter(|path| !path.trim().is_empty()) {
        return format!("ipc://{path}");
    }
    config.chat_completions_destination(model)
}

/// The server's dispatch envelope. The digest binds exactly these bytes:
/// destination, model, messages, sampling parameters, and run count.
///
/// This is the server-issued approval contract, not a portable canonical-JSON
/// format: a caller returns the digest produced by `dry_run`; it does not
/// rebuild the digest from request data. Field insertion order is therefore
/// part of the contract. Do not sort keys or otherwise normalize the envelope
/// without intentionally changing every outstanding approval and receipt.
fn dispatch_body(
    destination: &str,
    model: &str,
    messages: &[DispatchMessage],
    temperature: f32,
    top_p: f32,
    run_count: u64,
) -> serde_json::Value {
    let messages = messages
        .iter()
        .map(|message| {
            serde_json::json!({
                "role": message.role,
                "content": message.content,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "destination": destination,
        "model": model,
        "messages": messages,
        "parameters": {
            "temperature": temperature,
            "top_p": top_p,
        },
        "run_count": run_count,
    })
}

/// Hash the exact serialized envelope bytes; no key sorting or normalization.
fn request_digest(body: &serde_json::Value) -> Result<String, McpToolError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| McpToolError::internal(format!("serialize dispatch envelope: {error}")))?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    Ok(format!("{:x}", hasher.finalize()))
}

fn validate_dispatch_messages(messages: &[DispatchMessage]) -> Result<(), McpToolError> {
    if messages.is_empty() {
        return Err(map_experimentation_error(ExperimentationError::Empty(
            "messages",
        )));
    }
    for message in messages {
        if !matches!(message.role.as_str(), "system" | "user" | "assistant") {
            return Err(McpToolError::invalid_argument(format!(
                "message role must be system, user, or assistant; got {:?}",
                message.role
            )));
        }
        if message.content.trim().is_empty() {
            return Err(map_experimentation_error(ExperimentationError::Empty(
                "message content",
            )));
        }
    }
    Ok(())
}

// ── Closed vocabularies in the input schema ─────────────────────────
//
// The fields stay strings (the handler names the valid values when it
// refuses one); the schema enumerates the same constants so a caller reads
// the set before calling.

fn layer_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    json_schema!({"type": "string", "enum": LAYERS})
}

fn optional_layer_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(LAYERS)
}

fn optional_role_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(VARIANT_ROLES)
}

fn optional_verdict_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(ResolutionToken::LEGACY_VERDICTS)
}

fn optional_outcome_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(ScientificOutcome::ALL_STRS)
}

// ── Request types ───────────────────────────────────────────────────
//
// Every request refuses unknown fields: a misspelled optional parameter is
// an error the caller sees, not a silently applied default.

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExperimentProposeRequest {
    /// The falsifiable hypothesis the experiment tests.
    pub hypothesis: String,
    /// The artifact layer under experiment.
    #[schemars(schema_with = "layer_schema")]
    pub layer: String,
    /// References to the artifacts under experiment. At least one, none blank.
    pub genotype_refs: Vec<String>,
    /// The eval-set declaration: the fixed tasks and any feedback/selection
    /// split. Sealed.
    pub eval_set: AnyJsonValue,
    /// The fitness function: its name and how it is computed. Sealed.
    pub fitness_fn: String,
    /// The band within which score differences count as ties, for example
    /// {"cost_band_pct": 10}. Sealed.
    pub noise_band: AnyJsonValue,
    /// The rubric bundle: at least one `metric` rubric and at least one
    /// `implementation` or `grounded_report` rubric, with unique ids. Sealed.
    pub rubrics: Vec<Rubric>,
    /// The prediction, declared before any measurement.
    pub prediction: Prediction,
    /// The budget declaration, a JSON object. It must carry `max_runs`, a
    /// positive integer: the ceiling on the summed run_count of all fitness
    /// records and final evaluations. A record past it is refused.
    pub budget: AnyJsonValue,
    /// The id of a kanban goal linked to this experiment. Stored and
    /// returned; the server does not read the goal.
    pub linked_goal_id: Option<String>,
    /// The earlier experiment this revised inquiry continues. Distinct from
    /// `experiment_key` replay: the parent must exist, keeps its own state,
    /// and this metadata does not enter the seal fingerprint.
    pub continues_experiment_id: Option<String>,
    /// Expected maximum days between recorded progress events (variant, seal,
    /// fitness, final evaluation, dispatch) before the regulation health
    /// sensor flags this experiment as stuck. Omit to keep the default (7d).
    pub expected_progress_interval_days: Option<u64>,
    /// Declared operational block reason (`operator_decision`,
    /// `resource_budget`, or `external_dependency`). Blocked running
    /// experiments are excluded from the stuck count and surfaced separately
    /// as decision/resource queue depth.
    pub block_reason: Option<hkask_experimentation::types::ExperimentBlockReason>,
    /// A scientific design: a JSON object with a non-empty `spec_version`
    /// string. Sealed. Omit when the experiment has no separate design.
    pub design_spec: Option<AnyJsonValue>,
    /// Replay key: a retry with the same key and the same declaration
    /// returns the existing experiment; a different declaration under the
    /// same key is refused.
    pub experiment_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VariantRegisterRequest {
    pub experiment_id: String,
    /// The variant's configuration: its content or a descriptor of it.
    pub genotype_config: AnyJsonValue,
    /// The variant this one derives from, in the same experiment. Required
    /// for an ablation.
    pub parent_variant_id: Option<String>,
    /// The variant's role; challenger when omitted. One baseline per
    /// experiment.
    #[serde(default)]
    #[schemars(schema_with = "optional_role_schema")]
    pub role: Option<String>,
    /// Replay key, unique within the experiment: a retry with the same key
    /// and the same variant returns the existing one; a different variant
    /// under the same key is refused.
    pub variant_key: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExperimentSealRequest {
    pub experiment_id: String,
    /// The baseline-role variant, with at least one fitness record.
    pub baseline_variant_id: String,
    /// The baseline's measured pass rate, in [0, 1). A rate of 1.0 is
    /// refused: the eval set cannot discriminate. Supply exactly one of this
    /// and `scientific_headroom`.
    pub baseline_pass_rate: Option<f64>,
    /// The attestation for a design with no meaningful binary pass rate.
    /// Supply exactly one of this and `baseline_pass_rate`.
    pub scientific_headroom: Option<ScientificHeadroom>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FitnessRecordRequest {
    pub experiment_id: String,
    pub variant_id: String,
    /// Report references, at least one, none blank. The caller asserts they
    /// name real reports; the server stores them and does not open them. A
    /// reference a final evaluation already used is refused.
    pub runs: Vec<String>,
    /// The number of runs those reports cover, at least 1. Counted against
    /// `budget.max_runs`; a record that would pass the ceiling is refused.
    pub run_count: u64,
    /// Per-objective scores computed from those runs.
    pub scores: AnyJsonValue,
    /// The experiment's seal id. Required once the experiment is sealed;
    /// omitted before, when only the baseline variant may record.
    pub seal_id: Option<String>,
    /// Optional explicit assumptions declared alongside this fitness record
    /// (Notes on Architectural Grounding, Implication 18: turns silent
    /// guesses into checkable provenance). Blank entries are rejected.
    #[serde(default)]
    pub declared_assumptions: Vec<String>,
    /// Post-seal measurement kind: `admission` (default) or `confirmation`.
    /// The server derives baseline and held-out stages; neither is accepted
    /// here. Confirmation requires the experiment's seal.
    #[serde(default)]
    pub kind: Option<FitnessKind>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinalEvaluationRecordRequest {
    pub experiment_id: String,
    pub variant_id: String,
    /// Report references for the held-out runs: at least one, none blank,
    /// none repeated, and none present in any earlier fitness record or
    /// final evaluation of the experiment. An overlap is refused, naming it.
    pub runs: Vec<String>,
    /// The number of runs those reports cover, at least 1. Counted against
    /// `budget.max_runs` together with every fitness record.
    pub run_count: u64,
    /// Per-objective scores computed from those runs.
    pub scores: AnyJsonValue,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectionRecordRequest {
    pub experiment_id: String,
    /// The verdict. Supply exactly one of this and `scientific_outcome`.
    #[serde(default)]
    #[schemars(schema_with = "optional_verdict_schema")]
    pub verdict: Option<String>,
    /// The chosen variant, in this experiment. Required when verdict is
    /// selected.
    pub selected_variant_id: Option<String>,
    /// Why the experiment was rejected, no entry blank. At least one when
    /// verdict or scientific_outcome is rejected.
    #[serde(default)]
    pub reject_reasons: Vec<String>,
    /// The review record that decided the selection. Required (non-empty) on
    /// every affirmative resolution (`selected`, `corroborated`,
    /// `evidence_of_practical_equivalence`); optional for rejections and
    /// void/inconclusive outcomes.
    pub algedonic_reference: Option<String>,
    /// The outcome of a scientific design. Supply exactly one of this and
    /// `verdict`.
    #[serde(default)]
    #[schemars(schema_with = "optional_outcome_schema")]
    pub scientific_outcome: Option<String>,
    /// Recorded outcomes for declared `kind: disqualifier` rubrics. Required on
    /// affirmative resolutions (`selected`, `corroborated`,
    /// `evidence_of_practical_equivalence`) whenever the experiment declares
    /// disqualifier rubrics; every item must carry a non-empty `evidence_ref`
    /// and any triggered disqualifier voids selection.
    #[serde(default)]
    pub rubric_outcomes: Vec<DisqualifierOutcome>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchMessage {
    /// Message role: `system`, `user`, or `assistant`.
    pub role: String,
    /// Message content.
    pub content: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExperimentDispatchRequest {
    pub experiment_id: String,
    pub variant_id: String,
    /// Caller-defined step identity, unique within the variant. Replaying the
    /// same step returns the existing receipt without spending budget twice.
    pub step_id: String,
    /// Provider-prefixed model id (e.g. `OpenRouter/...`).
    pub model: String,
    /// The exact message array to send. The server injects no workspace,
    /// memory, tools, or answer-key text.
    pub messages: Vec<DispatchMessage>,
    /// Sampling temperature; defaults to the inference parameter default.
    pub temperature: Option<f32>,
    /// Nucleus sampling top-p; defaults to the inference parameter default.
    pub top_p: Option<f32>,
    /// Runs this step spends against `budget.max_runs` (default 1).
    pub run_count: Option<u64>,
    /// Preview only: return the destination, body, and digest without
    /// reserving budget or sending.
    #[serde(default)]
    pub dry_run: bool,
    /// The digest returned by a dry_run preview. Required to execute; the
    /// server re-computes it and refuses a mismatch.
    pub approved_digest: Option<String>,
    /// Operator-supplied offline reply. When present, no model is called and
    /// the receipt records `mode: scripted` with this text.
    pub scripted_reply: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DispatchReceiptReadRequest {
    /// The experiment the step belongs to.
    pub experiment_id: String,
    /// The variant the step belongs to.
    pub variant_id: String,
    /// The caller-defined step identity.
    pub step_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineageReadRequest {
    /// An experiment id or a variant id.
    pub artifact_ref: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PopulationQueryRequest {
    /// Only experiments on this layer.
    #[serde(default)]
    #[schemars(schema_with = "optional_layer_schema")]
    pub layer: Option<String>,
    /// Only experiments in this status.
    pub status: Option<ExperimentStatus>,
    /// Only experiments created at or after this RFC 3339 instant, in any
    /// UTC offset.
    pub created_since: Option<String>,
    /// How many experiments to return: 50 when omitted; a value outside
    /// 1-200 is moved to the nearer bound.
    pub limit: Option<u32>,
}

// ── Tool router ─────────────────────────────────────────────────────

#[tool_router(router = experimentation_router, vis = "pub")]
impl ExperimentationServer {
    #[tool(
        description = "Declare an experiment before any measurement: hypothesis, layer, eval contract, prediction and run budget. Returns the record with status proposed. The declaration is immutable: no tool edits it. A retry under the same experiment_key returns the existing record; a different declaration under that key is refused. continues_experiment_id links a revised inquiry to an earlier experiment without copying its state; it is not a replay key and does not enter the seal fingerprint."
    )]
    pub async fn experiment_propose(
        &self,
        Parameters(ExperimentProposeRequest {
            hypothesis,
            layer,
            genotype_refs,
            eval_set,
            fitness_fn,
            noise_band,
            rubrics,
            prediction,
            budget,
            linked_goal_id,
            continues_experiment_id,
            expected_progress_interval_days,
            block_reason,
            design_spec,
            experiment_key,
        }): Parameters<ExperimentProposeRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "experiment_propose", async {
            require_non_empty("hypothesis", &hypothesis)?;
            if !LAYERS.contains(&layer.as_str()) {
                return Err(map_experimentation_error(
                    ExperimentationError::UnknownLayer(layer),
                ));
            }
            if genotype_refs.is_empty() || genotype_refs.iter().any(|r| r.trim().is_empty()) {
                return Err(map_experimentation_error(ExperimentationError::Empty(
                    "genotype_refs",
                )));
            }
            require_non_empty("fitness_fn", &fitness_fn)?;
            require_non_empty("prediction.claim", &prediction.claim)?;
            if !(0.0..=1.0).contains(&prediction.confidence) {
                return Err(map_experimentation_error(
                    ExperimentationError::ConfidenceOutOfRange(prediction.confidence),
                ));
            }
            reject_blank("linked_goal_id", linked_goal_id.as_deref())?;
            reject_blank(
                "continues_experiment_id",
                continues_experiment_id.as_deref(),
            )?;
            reject_blank("experiment_key", experiment_key.as_deref())?;
            validate_rubrics(&rubrics).map_err(map_experimentation_error)?;
            let design_spec_value = design_spec.map(|value| value.0);
            validate_design_spec(design_spec_value.as_ref()).map_err(map_experimentation_error)?;
            // The declared budget must carry a machine-readable run ceiling.
            let max_runs = budget
                .get("max_runs")
                .and_then(serde_json::Value::as_u64)
                .filter(|value| *value > 0 && *value <= i64::MAX as u64)
                .ok_or_else(|| {
                    map_experimentation_error(ExperimentationError::BudgetMissingMaxRuns(
                        budget.to_string(),
                    ))
                })?;
            let record = self
                .store
                .propose_experiment(hkask_experimentation::store::ExperimentProposal {
                    hypothesis: &hypothesis,
                    layer: &layer,
                    genotype_refs: &genotype_refs,
                    eval_set: &eval_set,
                    fitness_fn: &fitness_fn,
                    noise_band: &noise_band,
                    rubrics: &rubrics,
                    prediction: &prediction,
                    budget: &budget,
                    max_runs,
                    linked_goal_id: linked_goal_id.as_deref(),
                    continues_experiment_id: continues_experiment_id.as_deref(),
                    expected_progress_interval_days,
                    block_reason,
                    experiment_key: experiment_key.as_deref(),
                    design_spec: design_spec_value.as_ref(),
                })
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({ "status": "proposed", "experiment": record }))
        })
        .await
    }

    #[tool(
        description = "Register one variant of an experiment, with its role and optional parent. The first variant moves the experiment from proposed to running. One baseline per experiment; an ablation names its parent. A retry under the same variant_key returns the existing variant; a different variant under that key is refused. A resolved experiment accepts no new variant."
    )]
    pub async fn variant_register(
        &self,
        Parameters(VariantRegisterRequest {
            experiment_id,
            genotype_config,
            parent_variant_id,
            role,
            variant_key,
        }): Parameters<VariantRegisterRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "variant_register", async {
            require_non_empty("experiment_id", &experiment_id)?;
            reject_blank("parent_variant_id", parent_variant_id.as_deref())?;
            reject_blank("variant_key", variant_key.as_deref())?;
            let role = role.unwrap_or_else(|| VARIANT_ROLE_CHALLENGER.to_string());
            let record = self
                .store
                .register_variant(
                    &experiment_id,
                    &genotype_config,
                    parent_variant_id.as_deref(),
                    &role,
                    variant_key.as_deref(),
                )
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({ "status": "registered", "variant": record }))
        })
        .await
    }

    #[tool(
        description = "Seal an experiment after its baseline is measured: store a SHA-256 fingerprint of the declared eval contract and one headroom attestation. Requires a baseline-role variant with recorded fitness. Before the seal only the baseline records fitness; after it every fitness record cites the seal. One seal per experiment, permanent: an identical retry returns it, a different one is refused. The fingerprint covers eval_set, fitness_fn, noise_band, rubrics and design_spec exactly as declared, object key order included."
    )]
    pub async fn experiment_seal(
        &self,
        Parameters(ExperimentSealRequest {
            experiment_id,
            baseline_variant_id,
            baseline_pass_rate,
            scientific_headroom,
        }): Parameters<ExperimentSealRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "experiment_seal", async {
            require_non_empty("experiment_id", &experiment_id)?;
            require_non_empty("baseline_variant_id", &baseline_variant_id)?;
            let record = self
                .store
                .seal_experiment(
                    &experiment_id,
                    &baseline_variant_id,
                    baseline_pass_rate,
                    scientific_headroom.as_ref(),
                )
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({ "status": "sealed", "seal": record }))
        })
        .await
    }

    #[tool(
        description = "Record measured fitness for one variant: report references, the number of runs they cover, and scores. The references are the caller's assertion: the server stores them and does not open or verify the reports. A record that would take the experiment past budget.max_runs is refused. Records are immutable. A resolved experiment accepts none. Pre-seal baseline fitness derives stage baseline; post-seal fitness derives admission or confirmation from kind; final evaluations are held_out."
    )]
    pub async fn fitness_record(
        &self,
        Parameters(FitnessRecordRequest {
            experiment_id,
            variant_id,
            runs,
            run_count,
            scores,
            seal_id,
            declared_assumptions,
            kind,
        }): Parameters<FitnessRecordRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "fitness_record", async {
            require_non_empty("experiment_id", &experiment_id)?;
            require_non_empty("variant_id", &variant_id)?;
            require_runs(&runs, run_count)?;
            reject_blank("seal_id", seal_id.as_deref())?;
            let record = self
                .store
                .record_fitness(
                    &experiment_id,
                    &variant_id,
                    &runs,
                    run_count,
                    &scores,
                    seal_id.as_deref(),
                    &declared_assumptions,
                    kind.unwrap_or_default(),
                )
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({ "status": "recorded", "fitness": record }))
        })
        .await
    }

    #[tool(
        description = "Record the final evaluation of one variant on runs held out from every earlier record of the experiment. Requires a sealed experiment. The server compares run references only: a reference that appears in an earlier fitness record or final evaluation is refused, and a later fitness record may not reuse one. The references are the caller's assertion, as in fitness_record."
    )]
    pub async fn final_evaluation_record(
        &self,
        Parameters(FinalEvaluationRecordRequest {
            experiment_id,
            variant_id,
            runs,
            run_count,
            scores,
        }): Parameters<FinalEvaluationRecordRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "final_evaluation_record", async {
            require_non_empty("experiment_id", &experiment_id)?;
            require_non_empty("variant_id", &variant_id)?;
            require_runs(&runs, run_count)?;
            let record = self
                .store
                .record_final_evaluation(&experiment_id, &variant_id, &runs, run_count, &scores)
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({ "status": "recorded", "final_evaluation": record }))
        })
        .await
    }

    #[tool(
        description = "Resolve an experiment with exactly one of verdict (selected or rejected) or scientific_outcome. The first selection resolves the experiment permanently; a second is refused. A scientific outcome is stored in scientific_outcome, never as a verdict value. Affirmative resolutions (selected, corroborated, evidence_of_practical_equivalence) require a non-empty algedonic_reference naming the human review record — the registry records the review, it does not replace it. The server stores the resolution and computes no score from it."
    )]
    pub async fn selection_record(
        &self,
        Parameters(SelectionRecordRequest {
            experiment_id,
            verdict,
            selected_variant_id,
            reject_reasons,
            algedonic_reference,
            scientific_outcome,
            rubric_outcomes,
        }): Parameters<SelectionRecordRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "selection_record", async {
            require_non_empty("experiment_id", &experiment_id)?;
            reject_blank("selected_variant_id", selected_variant_id.as_deref())?;
            reject_blank("algedonic_reference", algedonic_reference.as_deref())?;
            // Exactly one resolution, never a default. Parse the field it arrived
            // in into the typed token; the store cannot represent a
            // mismatched verdict/outcome pair.
            let resolution = match (&verdict, &scientific_outcome) {
                (Some(verdict), None) => match verdict.parse::<ResolutionToken>() {
                    Ok(token @ (ResolutionToken::Selected | ResolutionToken::Rejected)) => token,
                    _ => {
                        return Err(map_experimentation_error(
                            ExperimentationError::UnknownVerdict(verdict.clone()),
                        ));
                    }
                },
                (None, Some(outcome)) => {
                    let parsed = outcome.parse::<ScientificOutcome>().map_err(|_| {
                        map_experimentation_error(ExperimentationError::UnknownScientificOutcome(
                            outcome.clone(),
                        ))
                    })?;
                    ResolutionToken::Scientific(parsed)
                }
                (Some(_), Some(_)) => {
                    return Err(map_experimentation_error(
                        ExperimentationError::SelectionResolutionConflict("both"),
                    ));
                }
                (None, None) => {
                    return Err(map_experimentation_error(
                        ExperimentationError::SelectionResolutionConflict("neither"),
                    ));
                }
            };
            let (record, experiment) = self
                .store
                .record_selection_with_outcomes(
                    &experiment_id,
                    resolution,
                    selected_variant_id.as_deref(),
                    &reject_reasons,
                    algedonic_reference.as_deref(),
                    &rubric_outcomes,
                )
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({
                "status": "resolved",
                "selection": record,
                "experiment": experiment,
            }))
        })
        .await
    }

    #[tool(
        description = "Read one experiment's whole record by experiment id or variant id. Returns the experiment, its seal, and every fitness record, final evaluation and selection; with an experiment id also all variants, with a variant id that variant's ancestry, oldest parent first. Resolved and rejected experiments stay readable. The deterministic review block summarizes contract, budget, per-variant stage counts, caller-asserted evidence, and resolution without ranking a winner. review.budget.recorded_runs is the dispatch-inclusive enforcement total, with fitness_final_runs and dispatch_runs exposed separately and remaining_runs measured against the same ceiling."
    )]
    pub async fn lineage_read(
        &self,
        Parameters(LineageReadRequest { artifact_ref }): Parameters<LineageReadRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "lineage_read", async {
            require_non_empty("artifact_ref", &artifact_ref)?;
            let store = &self.store;
            // A variant id is tried first; the two id spaces are disjoint.
            let (kind, experiment_id, members) = match store.variant_by_id(&artifact_ref) {
                Ok(variant) => (
                    "variant",
                    variant.experiment_id,
                    store.variant_ancestry(&artifact_ref),
                ),
                Err(ExperimentationError::VariantNotFound(_)) => (
                    "experiment",
                    artifact_ref.clone(),
                    store.variants_for_experiment(&artifact_ref),
                ),
                Err(error) => return Err(map_experimentation_error(error)),
            };
            let model = store.read_model(&experiment_id).map_err(|error| {
                map_experimentation_error(match error {
                    ExperimentationError::ExperimentNotFound(_) => {
                        ExperimentationError::ArtifactNotFound(artifact_ref.clone())
                    }
                    other => other,
                })
            })?;
            let members = members.map_err(map_experimentation_error)?;
            let reliability = model.reliability(self.reliability_settings);
            let review = model.review();
            let mut body = serde_json::json!({
                "kind": kind,
                "experiment": model.experiment,
                "seal": model.seal,
                "fitness": model.fitness,
                "final_evaluations": model.final_evaluations,
                "selections": model.selections,
                "reliability": reliability,
                "review": review,
            });
            let members_key = if kind == "variant" {
                "ancestry"
            } else {
                "variants"
            };
            body[members_key] = serde_json::json!(members);
            Ok(body)
        })
        .await
    }

    #[tool(
        description = "List experiments, newest first, with optional layer, status and created_since filters. Returns compact summaries (id, hypothesis, layer, status, created_at, max_runs, prediction, optional linked_goal_id), 50 by default and at most 200; use lineage_read for the full declaration, variants, records and resolution."
    )]
    pub async fn population_query(
        &self,
        Parameters(PopulationQueryRequest {
            layer,
            status,
            created_since,
            limit,
        }): Parameters<PopulationQueryRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "population_query", async {
            if let Some(value) = &layer {
                if !LAYERS.contains(&value.as_str()) {
                    return Err(map_experimentation_error(
                        ExperimentationError::UnknownLayer(value.clone()),
                    ));
                }
            }
            // Stored timestamps are UTC text and the filter compares text, so
            // the instant is rewritten in UTC first: the same instant written
            // at another offset must select the same rows.
            let created_since = created_since
                .map(|value| {
                    chrono::DateTime::parse_from_rfc3339(&value)
                        .map(|instant| instant.with_timezone(&chrono::Utc).to_rfc3339())
                        .map_err(|_| {
                            map_experimentation_error(ExperimentationError::BadTimestamp(value))
                        })
                })
                .transpose()?;
            let limit = limit.unwrap_or(50).clamp(1, 200);
            let experiments = self
                .store
                .population_summaries(
                    layer.as_deref(),
                    status.map(ExperimentStatus::as_str),
                    created_since.as_deref(),
                    limit,
                )
                .map_err(map_experimentation_error)?;
            let mut blocked_queue_depth: std::collections::BTreeMap<String, usize> =
                std::collections::BTreeMap::new();
            for summary in &experiments {
                if summary.status == ExperimentStatus::Running
                    && let Some(reason) = summary.block_reason
                {
                    *blocked_queue_depth
                        .entry(reason.as_str().to_string())
                        .or_insert(0) += 1;
                }
            }
            Ok(serde_json::json!({
                "count": experiments.len(),
                "blocked_queue_depth": blocked_queue_depth,
                "experiments": experiments,
            }))
        })
        .await
    }

    #[tool(
        description = "Preview or execute one bounded explicit-message inference step for a registered experiment variant. dry_run returns the exact destination, request body, and SHA-256 digest without reserving budget or sending. To execute, pass that digest as approved_digest: the server re-computes it, reserves run_count against budget.max_runs, dispatches the approved bytes through the inference port, and stores a durable receipt. Replaying the same experiment/variant/step returns the existing receipt without spending twice; a different digest is refused. Pre-seal, only the baseline variant may dispatch. scripted_reply records an operator-supplied offline reply (mode=scripted) instead of calling a model. Receipts carry prompt_tokens, completion_tokens, total_tokens, and usage_reported; usage_reported=false means the provider did not report usage and the token fields stay null, never zero-filled."
    )]
    pub async fn experiment_dispatch(
        &self,
        Parameters(request): Parameters<ExperimentDispatchRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "experiment_dispatch", async {
            require_non_empty("experiment_id", &request.experiment_id)?;
            require_non_empty("variant_id", &request.variant_id)?;
            require_non_empty("step_id", &request.step_id)?;
            require_non_empty("model", &request.model)?;
            reject_blank("approved_digest", request.approved_digest.as_deref())?;
            reject_blank("scripted_reply", request.scripted_reply.as_deref())?;
            validate_dispatch_messages(&request.messages)?;
            let run_count = request.run_count.unwrap_or(1);
            if run_count == 0 || run_count > i64::MAX as u64 {
                return Err(map_experimentation_error(
                    ExperimentationError::RunCountInvalid(run_count),
                ));
            }
            let experiment = self
                .store
                .experiment_by_id(&request.experiment_id)
                .map_err(map_experimentation_error)?;
            let variant = self
                .store
                .variant_by_id(&request.variant_id)
                .map_err(map_experimentation_error)?;
            if variant.experiment_id != request.experiment_id {
                return Err(map_experimentation_error(
                    ExperimentationError::VariantNotInExperiment(
                        request.variant_id.clone(),
                        request.experiment_id.clone(),
                    ),
                ));
            }
            let defaults = LLMParameters::default();
            let temperature = request.temperature.unwrap_or(defaults.temperature);
            let top_p = request.top_p.unwrap_or(defaults.top_p);
            let destination = dispatch_destination(&request.model);
            let body = dispatch_body(
                &destination,
                &request.model,
                &request.messages,
                temperature,
                top_p,
                run_count,
            );
            let digest = request_digest(&body)?;
            let existing = self
                .store
                .dispatch_receipt_by_step(
                    &request.experiment_id,
                    &request.variant_id,
                    &request.step_id,
                )
                .map_err(map_experimentation_error)?;

            if request.dry_run {
                let preview = self
                    .store
                    .preview_dispatch_admission(
                        &experiment,
                        &variant,
                        existing.as_ref(),
                        &digest,
                        run_count,
                    )
                    .map_err(map_experimentation_error)?;
                return Ok(serde_json::json!({
                    "dry_run": true,
                    "request_digest": digest,
                    "destination": destination,
                    "requested_model": request.model,
                    "body": body,
                    "run_count": run_count,
                    "dispatch_allowed": preview.dispatch_allowed,
                    "budget": {
                        "max_runs": experiment.max_runs,
                        "used_runs": preview.used_runs,
                        "remaining_runs": preview.remaining_runs,
                    },
                    "existing_receipt": existing,
                }));
            }

            let approved = request.approved_digest.as_deref().ok_or_else(|| {
                McpToolError::invalid_argument(
                    "approved_digest is required to execute a dispatch; call with dry_run first",
                )
            })?;
            if approved != digest {
                return Err(map_experimentation_error(
                    ExperimentationError::DispatchDigestMismatch {
                        approved: approved.to_string(),
                        computed: digest,
                    },
                ));
            }
            let mode = if request.scripted_reply.is_some() {
                "scripted"
            } else {
                "live"
            };
            let outcome = self
                .store
                .reserve_dispatch(DispatchReservation {
                    experiment_id: &request.experiment_id,
                    variant_id: &request.variant_id,
                    step_id: &request.step_id,
                    request_digest: &digest,
                    destination: &destination,
                    requested_model: &request.model,
                    mode,
                    run_count,
                })
                .map_err(map_experimentation_error)?;
            let receipt = match outcome {
                DispatchReservationOutcome::Existing(existing) => {
                    if existing.request_digest != digest {
                        return Err(map_experimentation_error(
                            ExperimentationError::DispatchDigestConflict(
                                request.experiment_id.clone(),
                                request.variant_id.clone(),
                                request.step_id.clone(),
                            ),
                        ));
                    }
                    return Ok(serde_json::json!({
                        "replayed": true,
                        "receipt": existing,
                    }));
                }
                DispatchReservationOutcome::Reserved(receipt) => receipt,
            };

            let (status, reported_model, result_text, error, usage) =
                if let Some(scripted) = request.scripted_reply {
                    (
                        "success",
                        Some("scripted".to_string()),
                        Some(scripted),
                        None,
                        None,
                    )
                } else {
                    let port = hkask_inference::resolve_inference_port();
                    let messages = request
                        .messages
                        .iter()
                        .map(|message| ChatMessage {
                            role: message.role.clone(),
                            content: message.content.clone(),
                        })
                        .collect::<Vec<_>>();
                    let parameters = LLMParameters {
                        temperature,
                        top_p,
                        ..LLMParameters::default()
                    };
                    match port
                        .generate_with_messages(&messages, &parameters, Some(&request.model), None)
                        .await
                    {
                        Ok(result) => {
                            // The provider's own report is the only source of
                            // token counts. `reported=false` stays absent,
                            // never zero-filled.
                            let usage = result.usage.reported.then_some(DispatchTokenUsage {
                                prompt_tokens: result.usage.prompt_tokens,
                                completion_tokens: result.usage.completion_tokens,
                                total_tokens: result.usage.total_tokens,
                            });
                            (
                                "success",
                                Some(result.model),
                                Some(result.text),
                                None,
                                usage,
                            )
                        }
                        Err(error) => {
                            let status = match &error {
                                InferenceError::Timeout(_) | InferenceError::Connection(_) => {
                                    "uncertain"
                                }
                                _ => "failure",
                            };
                            (status, None, None, Some(error.to_string()), None)
                        }
                    }
                };
            let receipt = self
                .store
                .complete_dispatch(
                    &receipt.id,
                    status,
                    reported_model.as_deref(),
                    result_text.as_deref(),
                    error.as_deref(),
                    usage,
                )
                .map_err(map_experimentation_error)?;
            Ok(serde_json::json!({
                "replayed": false,
                "receipt": receipt,
            }))
        })
        .await
    }

    #[tool(
        description = "Read the server-owned dispatch receipt for one experiment/variant/step. It returns the approved request digest, destination, requested and reported model, mode, status, result or error, run_count, and prompt/completion/total token usage with usage_reported. Use it to inspect a dispatched step before scoring; usage_reported=false means the token fields are absent, not zero."
    )]
    pub async fn experiment_dispatch_receipt(
        &self,
        Parameters(DispatchReceiptReadRequest {
            experiment_id,
            variant_id,
            step_id,
        }): Parameters<DispatchReceiptReadRequest>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "experiment_dispatch_receipt", async {
            require_non_empty("experiment_id", &experiment_id)?;
            require_non_empty("variant_id", &variant_id)?;
            require_non_empty("step_id", &step_id)?;
            let receipt = self
                .store
                .dispatch_receipt_by_step(&experiment_id, &variant_id, &step_id)
                .map_err(map_experimentation_error)?
                .ok_or_else(|| {
                    McpToolError::not_found(format!(
                        "no dispatch receipt for {experiment_id}/{variant_id}/{step_id}"
                    ))
                })?;
            Ok(serde_json::json!({ "receipt": receipt }))
        })
        .await
    }
}

#[tool_handler(router = Self::experimentation_router())]
impl rmcp::ServerHandler for ExperimentationServer {}

/// Credential requirements declared by `run()` at server startup.
pub fn credential_requirements() -> Vec<hkask_mcp_server::CredentialRequirement> {
    vec![hkask_mcp_server::db_passphrase_requirement_with(
        "SQLCipher encryption passphrase for the experiment registry — the server refuses to start without it (the registry is the record of record from day one; no legacy-import path)",
    )]
}

/// Start the server: the registry lives in the per-agent experimentation database
/// under the hKask data dir (`HKASK_EXPERIMENTATION_DB` overrides the path), opened
/// through the canonical passphrase chain — a missing `HKASK_DB_PASSPHRASE`
/// fails startup visibly, never as an empty-key open.
pub async fn run() -> Result<(), hkask_mcp_server::McpError> {
    // One registry per process: every opener of the experiment registry
    // shares one pool.
    let database_registry = hkask_storage::DatabaseRegistry::new();
    let reliability_settings = hkask_experimentation::reliability::ReliabilitySettings::from_env()
        .map_err(|error| {
            hkask_mcp_server::McpError::Infrastructure(hkask_types::InfrastructureError::Io(
                format!("reliability settings: {error}"),
            ))
        })?;
    hkask_mcp_server::run_server(
        "hkask-mcp-experimentation",
        env!("CARGO_PKG_VERSION"),
        |ctx: hkask_mcp_server::ServerContext| {
            let registry_path = hkask_experimentation::registry_path();
            let db_path = registry_path.to_string_lossy().to_string();
            // The shared server-database bootstrap (dual-axis review Batch
            // C, migration 3 of 3): the parent self-heal, the 2-tier
            // passphrase chain, open, the pool, and the labeled
            // driver — absorbed into hkask-mcp-server. Startup failures
            // map to Infrastructure — visible and named, never a silent
            // empty-key open.
            let infrastructure = |message: String| {
                hkask_mcp_server::McpError::Infrastructure(hkask_types::InfrastructureError::Io(
                    message,
                ))
            };
            let server_db =
                hkask_mcp_server::open_server_db(&database_registry, &db_path, &ctx.credentials)
                    .map_err(|error| infrastructure(error.to_string()))?;
            let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
                Arc::clone(&server_db.driver);
            let store =
                Arc::new(ExperimentationStore::with_driver(driver).map_err(|error| {
                    infrastructure(format!("experimentation store init: {error}"))
                })?);
            Ok(ExperimentationServer::new(
                ctx.webid,
                store,
                reliability_settings,
            ))
        },
        credential_requirements(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::{DispatchMessage, dispatch_body, dispatch_destination_with, request_digest};
    use hkask_inference::InferenceConfig;

    #[test]
    fn dispatch_digest_binds_the_server_constructed_byte_order() {
        let messages = [DispatchMessage {
            role: "user".to_string(),
            content: "Reply with A".to_string(),
        }];
        let body = dispatch_body(
            "https://openrouter.example/api/v1/chat/completions",
            "OpenRouter/test-model",
            &messages,
            0.6,
            0.85,
            1,
        );
        let object = body.as_object().expect("dispatch envelope object");
        assert_eq!(
            object.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "destination",
                "model",
                "messages",
                "parameters",
                "run_count"
            ]
        );
        assert_eq!(
            object["parameters"]
                .as_object()
                .expect("parameters object")
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["temperature", "top_p"]
        );
        assert_eq!(
            object["messages"][0]
                .as_object()
                .expect("message object")
                .keys()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["role", "content"]
        );

        let reordered = serde_json::json!({
            "run_count": 1,
            "parameters": {"top_p": 0.85, "temperature": 0.6},
            "messages": [{"content": "Reply with A", "role": "user"}],
            "model": "OpenRouter/test-model",
            "destination": "https://openrouter.example/api/v1/chat/completions",
        });
        assert_ne!(
            request_digest(&body).expect("body digest"),
            request_digest(&reordered).expect("reordered digest")
        );
    }

    #[test]
    fn provider_prefixes_are_ascii_case_insensitive() {
        let config = InferenceConfig::default();
        let openrouter = format!("{}/chat/completions", config.openrouter_base_url);
        for model in [
            "OpenRouter/test",
            "openrouter/test",
            "OPENROUTER/test",
            "OpEnRoUtEr/test",
        ] {
            assert_eq!(config.chat_completions_destination(model), openrouter);
        }

        let ollama = format!("{}/chat/completions", config.ollama_base_url);
        for model in ["ollama/test", "OLLAMA/test", "Ollama/test"] {
            assert_eq!(config.chat_completions_destination(model), ollama);
        }

        for model in ["RunPod/test", "runpod/test", "RUNPOD/test"] {
            assert_eq!(
                config.chat_completions_destination(model),
                format!("runpod://{model}")
            );
        }
    }

    #[test]
    fn unknown_prefixes_and_socket_precedence_are_unchanged() {
        let mut config = InferenceConfig::default();
        assert_eq!(
            config.chat_completions_destination("unknown/test"),
            format!("{}/chat/completions", config.openrouter_base_url)
        );

        config.default_provider = hkask_inference::ProviderId::Runpod;
        assert_eq!(
            config.chat_completions_destination("unknown/test"),
            "runpod://unknown/test"
        );

        assert_eq!(
            dispatch_destination_with("ollama/test", Some("/tmp/inference.sock"), &config),
            "ipc:///tmp/inference.sock"
        );
        assert_eq!(
            dispatch_destination_with("ollama/test", Some("   "), &config),
            format!("{}/chat/completions", config.ollama_base_url)
        );
    }
}
