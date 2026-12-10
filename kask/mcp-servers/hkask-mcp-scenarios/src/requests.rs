use hkask_types::AnyJsonValue;
use hkask_types::tool_schema::optional_string_enum;
use schemars::{JsonSchema, json_schema};
use serde::Deserialize;

use crate::types::{EarlyWarningIndicator, Perspective, ScenarioEvent, SubQuestion};

// ── Closed vocabularies ─────────────────────────────────────────────────────
// One list per vocabulary: the schema enumerates it and the refusal names it.

pub(crate) const TIME_HORIZONS: &[&str] = &["tactical", "strategic", "long_term"];
pub(crate) const SCENARIO_TYPES: &[&str] = &[
    "company_update",
    "company_analysis",
    "emerging_economic",
    "economic_potential",
];
pub(crate) const MATCH_CONFIDENCES: &[&str] = &["high", "medium", "low"];

fn time_horizon_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(TIME_HORIZONS)
}

fn scenario_type_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(SCENARIO_TYPES)
}

fn match_confidences_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    json_schema!({"anyOf": [
        {"type": "array", "items": {"anyOf": [{"type": "string", "enum": MATCH_CONFIDENCES}, {"type": "null"}]}},
        {"type": "null"}
    ]})
}

fn use_case_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    optional_string_enum(&[
        "strategic_decision",
        "investment_thesis",
        "monitoring_dashboard",
        "landscape_exploration",
        "contingency_planning",
    ])
}

fn default_true() -> bool {
    true
}

fn default_unknown_role() -> String {
    "unknown".to_string()
}

/// One stakeholder answer: a bare role string, or the full object the
/// framing conversation may produce.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum StakeholderAnswer {
    Role(String),
    Detailed(StakeholderDetail),
}

/// The object form of a stakeholder answer. Missing fields take the same
/// defaults the former JSON-blob parser applied.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StakeholderDetail {
    #[serde(default = "default_unknown_role")]
    pub role: String,
    pub primary_concern: String,
    pub likely_blind_spots: Vec<String>,
    #[serde(default = "default_true")]
    pub include_as_persona: bool,
}

impl Default for StakeholderDetail {
    fn default() -> Self {
        Self {
            role: default_unknown_role(),
            primary_concern: String::new(),
            likely_blind_spots: Vec::new(),
            include_as_persona: true,
        }
    }
}

/// Deserialize the answers object, refusing a non-object with the same
/// named error the former JSON-blob parser used.
fn deserialize_framing_answers<'de, D>(deserializer: D) -> Result<FramingAnswers, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if !value.is_object() {
        return Err(serde::de::Error::custom(
            "answers must be a JSON object keyed by the framing fields",
        ));
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

/// Typed answers from the 7-turn framing conversation. Every field is
/// optional: an absent key takes the same default the former JSON-blob
/// parser applied, and unknown keys are ignored as before.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default)]
pub struct FramingAnswers {
    pub focal_question: String,
    pub decision_at_stake: String,
    #[schemars(schema_with = "time_horizon_schema")]
    pub time_horizon: Option<String>,
    pub action_deadline: Option<String>,
    pub in_scope: Vec<String>,
    pub out_of_scope: Vec<String>,
    pub stakeholders: Vec<StakeholderAnswer>,
    #[schemars(schema_with = "use_case_schema")]
    pub use_case: Option<String>,
    pub success_criteria: Vec<String>,
    pub constraints: Vec<String>,
    pub surfaced_assumptions: Vec<String>,
    pub exploration_prompts: Vec<String>,
}

fn max_events_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    json_schema!({"anyOf": [
        {"type": "integer", "format": "uint", "minimum": 1},
        {"type": "null"}
    ]})
}

// ── Request types for MCP tools ────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BuildEventsRequest {
    /// Subject: company ticker, industry, country, or technology domain
    pub subject: String,
    /// Time horizon for the scenario. Default: strategic.
    #[serde(default)]
    #[schemars(schema_with = "time_horizon_schema")]
    pub time_horizon: Option<String>,
    /// Scenario type. Default: company_analysis.
    #[serde(default)]
    #[schemars(schema_with = "scenario_type_schema")]
    pub scenario_type: Option<String>,
    /// Natural language context about the subject
    pub context: Option<String>,
    /// Maximum number of events to generate (at least 1; 0 is refused). Default: 6.
    #[serde(default)]
    #[schemars(schema_with = "max_events_schema")]
    pub max_events: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrainstormRequest {
    /// Subject: company ticker, industry, country, or technology domain
    pub subject: String,
    /// Time horizon. Default: strategic.
    #[serde(default)]
    #[schemars(schema_with = "time_horizon_schema")]
    pub time_horizon: Option<String>,
    /// Raw text from web searches about this subject
    pub research_context: Option<String>,
    /// Persona names to use (e.g., 'Bull,Bear,Contrarian'). Empty = use defaults.
    pub personas: Option<String>,
    /// Start at a specific round (1-4). Default: 1 (full protocol).
    pub start_round: Option<u8>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameRequest {
    /// Subject: company ticker, industry, country, or technology domain
    pub subject: String,
    /// Optional: complete JSON text encoding the pre-populated answer object
    /// from a previous framing session. It is decoded before framing.
    pub prior_answers: Option<AnyJsonValue>,
}

/// Request to structure a completed framing conversation into a FramingDocument.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameDocumentRequest {
    /// Subject for the scenario project
    pub subject: String,
    /// Project id for the persisted project record. Defaults to the
    /// subject — a re-run updates the same project in place.
    pub project_id: Option<String>,
    /// Answers from the 7-turn framing conversation. Every field is
    /// optional; time_horizon and use_case are closed sets and any other
    /// value is refused.
    #[serde(deserialize_with = "deserialize_framing_answers")]
    pub answers: FramingAnswers,
}

/// One dependency edge for `scenario_from_markets_set`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct DependencySpecRequest {
    /// Child market id (the `market_id` of the conditioned market).
    pub child_market_id: String,
    /// Parent market ids (the conditioning markets).
    pub parent_market_ids: Vec<String>,
    /// P(child | parent truth assignment), bitmap-ordered; length must be
    /// 2^parent_market_ids.len(). Caller-authored — the server computes
    /// marginals but never invents conditional probabilities.
    pub conditionals: Vec<f64>,
}

/// Request for `scenario_propagate`: update one event's prior and recompute
/// the whole tree.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PropagateRequest {
    /// The current tree's events (e.g. from a prior
    /// scenario_from_markets_set / scenario_quantify output).
    pub events: Vec<ScenarioEvent>,
    /// ID of the root event (one with no depends_on) whose prior is being
    /// revised.
    pub event_id: String,
    /// The new prior probability in [0, 1].
    pub new_prior: f64,
    /// Project to store the propagated tree under. Defaults to the unique
    /// project whose subject matches the tree's subject, else the subject.
    #[serde(default)]
    pub project_id: Option<String>,
}

/// Request for `scenario_from_markets_set`: compose N market records into a
/// dependent event tree.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MarketsSetBridgeRequest {
    /// Annotated `MarketRecord`s (`hkask_forecast::market_contract`). Typed as
    /// [`AnyJsonValue`] to preserve the JSON-text wire contract pinned by
    /// `tests/schema_compliance.rs`.
    pub market_records: AnyJsonValue,
    /// Optional per-record match confidences ("high"/"medium"/"low" or null),
    /// parallel to the records array. Omit for direct lookups. "low"
    /// withholds that record's base rate.
    #[serde(default)]
    #[schemars(schema_with = "match_confidences_schema")]
    pub match_confidences: Option<Vec<Option<String>>>,
    /// Caller-authored dependency edges. Omit for a flat (independent) tree.
    pub dependency_specs: Option<Vec<DependencySpecRequest>>,
}

/// Request for `scenario_recompute_posteriors`: recompute the event tree's
/// posterior probabilities under evidence, in both directions.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PosteriorsRequest {
    /// The event tree — the same valid tree `scenario_quantify` accepts
    /// (probabilities in [0,1], conditional lengths 2^parents, no cycles).
    pub events: Vec<ScenarioEvent>,
    /// Evidence to apply before recomputation. Each entry attaches to one
    /// event and must set exactly one of its three fields.
    pub evidence: Vec<PosteriorEvidenceEntry>,
    /// When true, persist the recomputed tree and append timestamped
    /// belief-update entries. Only root evidence can be persisted with the
    /// existing conditional tables. Defaults to false (inspection only).
    #[serde(default)]
    pub persist: Option<bool>,
    /// Project to store the recomputed tree under when `persist` is true.
    /// Defaults to the unique project whose subject matches the tree's
    /// subject, else the subject.
    #[serde(default)]
    pub project_id: Option<String>,
}

/// One evidence entry for `scenario_recompute_posteriors`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PosteriorEvidenceEntry {
    /// The event the evidence attaches to (must be among the request's events).
    pub event_id: String,
    /// Hard evidence: the observed probability — clamps the node's marginal
    /// to this value in [0, 1].
    pub observed_probability: Option<f64>,
    /// Hard evidence: the observed outcome — clamps the node's marginal to
    /// 1.0 (true) or 0.0 (false).
    pub occurred: Option<bool>,
    /// Soft evidence: a likelihood ratio P(evidence | event true) /
    /// P(evidence | event false); the posterior is
    /// P·LR / (P·LR + (1−P)), then propagated. Finite and >= 0.
    pub likelihood_ratio: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossValidateRequest {
    /// Event or question identifier
    pub event_id: String,
    /// Label for the first estimate source (e.g., 'superforecasting_skill')
    pub source_a: String,
    /// First probability estimate, in [0, 1]
    pub estimate_a: f64,
    /// Fermi sub-questions for estimate A
    pub sub_questions_a: Vec<SubQuestion>,
    /// Label for the second estimate source (e.g., 'scenario_calibrate')
    pub source_b: String,
    /// Second probability estimate, in [0, 1]
    pub estimate_b: f64,
    /// Fermi sub-questions for estimate B
    pub sub_questions_b: Vec<SubQuestion>,
    /// Review threshold in [0, 1] (default 0.15). Divergence above this
    /// triggers review.
    pub review_threshold: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QuantifyRequest {
    /// Events to quantify
    pub events: Vec<ScenarioEvent>,
    /// Project to store the quantified tree under. Defaults to the unique
    /// project whose subject matches the tree's subject, else the subject.
    #[serde(default)]
    pub project_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    /// Forecast record ID
    pub forecast_id: String,
    /// Event ID being updated
    pub event_id: String,
    /// Current calibrated probability (prior)
    pub prior_probability: f64,
    /// P(evidence | hypothesis is true)
    pub evidence_likelihood: f64,
    /// P(evidence) — base rate of this evidence in general
    pub evidence_base_rate: f64,
    /// Description of the new evidence
    pub evidence_description: Option<String>,
}

/// One outcome entry for `ScoreRequest`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutcomeEntry {
    /// The event ID this outcome refers to.
    pub event_id: String,
    /// Whether the event occurred (true = Yes, false = No).
    pub occurred: bool,
}

/// Prospective declaration; probability and proposition cannot be rewritten at resolution.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeclareRequest {
    pub forecast_id: String,
    pub events: Vec<ScenarioEvent>,
    /// When declaring from a reviewed tree, supply its marginal for every event ID.
    /// A mismatch refuses the declaration; this does not override the event model.
    pub reviewed_marginals: Option<std::collections::BTreeMap<String, f64>>,
    /// Exact RFC 3339 outcome cutoff for every event ID, with no missing or
    /// extra IDs. Declaration must precede it; resolution cannot precede it.
    pub resolution_at: std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>>,
    /// Named source responsible for the caller-reported boolean outcomes.
    /// This records a rule, not authentication of that source.
    pub resolver: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScoreRequest {
    /// Forecast record ID. The frozen declaration (events, resolver,
    /// cutoffs) is read from the store; the caller does not resend it.
    pub forecast_id: String,
    /// Outcomes: which events occurred.
    pub outcomes: Vec<OutcomeEntry>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalibrateRequest {
    /// The forecast question
    pub question: String,
    /// Fermi sub-questions
    pub sub_questions: Vec<SubQuestion>,
    /// Optional historical frequency input, reported separately from the Fermi estimate.
    pub outside_view: Option<HistoricalOutsideView>,
}

#[derive(Debug, Deserialize, JsonSchema, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct HistoricalOutsideView {
    /// Comparable historical reference class, including outcome and horizon.
    pub reference_class: String,
    /// Checkable locator for the observations or published aggregate counts.
    pub source: String,
    /// Observed occurrences of the target outcome.
    pub outcome_count: u64,
    /// Number of observed cases; must be positive.
    pub sample_size: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SynthesizeRequest {
    /// Event ID to synthesize perspectives for
    pub event_id: String,
    /// Perspectives to aggregate
    pub perspectives: Vec<Perspective>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CalibrationRequest {
    /// Optional: filter to a specific subject
    pub subject: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TriageRequest {
    /// The forecasting question to triage
    pub question: String,
    /// Does the question have a specific deadline?
    pub has_deadline: Option<bool>,
    /// Is a reference class available?
    pub has_reference_class: Option<bool>,
    /// Are resolution criteria clear?
    pub has_resolution_criteria: Option<bool>,
}

/// Request for `scenario_assess` (Chermack Phase 5 project assessment).
///
/// Omitted quantitative metrics are never defaulted to zero: the
/// assessment lists them in `unreported_metrics` and withholds the phase
/// scores that depend on them as insufficient data (null).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssessRequest {
    /// Project identifier — the project record created by
    /// scenario_frame_document (where the id defaults to the subject).
    /// An unknown project id is not found; the project's own subject
    /// scopes the calibration evidence.
    pub project_id: String,
    /// How many perspectives were engaged
    pub perspective_count: Option<usize>,
    /// Disagreement score from scenario_synthesize, in [0, 1]
    pub disagreement_score: Option<f64>,
    /// Total events in the scenario tree
    pub event_count: Option<usize>,
    /// How many events have conditional dependencies (at most event_count)
    pub events_with_dependencies: Option<usize>,
    /// How many strategies were generated
    pub strategies_generated: Option<usize>,
    /// How many strategies were actually implemented (at most
    /// strategies_generated)
    pub strategies_implemented: Option<usize>,
    /// Observable learning events (free-text descriptions)
    pub learning_events: Option<String>,
    /// Whether early-warning indicators were defined
    pub has_early_warning_indicators: Option<bool>,
}

/// Empty request for scenario_status (no parameters needed).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusRequest {}

/// Empty request for scenario_project_list (no parameters needed).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectListRequest {}

/// Request for `scenario_project_get`: inspect one scenario project in full.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectGetRequest {
    /// Project identifier (created by `scenario_frame_document` or `scenario_quantify`).
    pub project_id: String,
}

/// Request for `scenario_forecast_list`: list stored scenario forecasts.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScenarioForecastListRequest {
    /// Optional subject filter (exact match). Mutually exclusive with `project_id`.
    #[serde(default)]
    pub subject: Option<String>,
    /// Optional project_id filter (resolves to the project's subject).
    #[serde(default)]
    pub project_id: Option<String>,
    /// Include already-resolved forecasts (default true).
    #[serde(default)]
    pub include_resolved: Option<bool>,
}

/// Request for `scenario_project_update`: update links and early-warning signposts
/// on an existing scenario project.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectUpdateRequest {
    /// Project identifier (must already exist).
    pub project_id: String,
    /// Set the linked kata-kanban board id.
    #[serde(default)]
    pub linked_board_id: Option<String>,
    /// Clear the linked kata-kanban board id when true.
    #[serde(default)]
    pub clear_linked_board: Option<bool>,
    /// Set the linked canonical goal id.
    #[serde(default)]
    pub linked_goal_id: Option<String>,
    /// Clear the linked canonical goal id when true.
    #[serde(default)]
    pub clear_linked_goal: Option<bool>,
    /// Replace the project's early-warning signpost watchlist when supplied.
    #[serde(default)]
    pub indicators: Option<Vec<EarlyWarningIndicator>>,
    /// Clear the project's stored event tree when true (e.g. after deleting
    /// the final event in the panel).
    #[serde(default)]
    pub clear_tree: Option<bool>,
}

/// Request for `scenario_project_delete`: remove a scenario project from
/// `ProjectStore` while preserving append-only `ForecastStore` history.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectDeleteRequest {
    /// Project identifier to delete (must already exist).
    pub project_id: String,
}
