//! Domain types for the experiment registry (repair plan §P8).

use serde::{Deserialize, Serialize};

/// The five artifact layers (§P8.3 + D2) — the shard map's genotype
/// media. `scientific_hypothesis` (operator ruling 2026-10-15, D2 — the
/// general lab notebook): the genotype is the operationalized hypothesis
/// plus its measurement plan; fitness comes from recorded observations
/// (harness reports, data-series reads, market resolutions), never
/// self-graded scores.
pub const LAYERS: &[&str] = &[
    "skill",
    "prompt_template",
    "tool_schema",
    "regulation_scalar",
    "scientific_hypothesis",
];

/// Closed vocabulary for the reserved `eval_set_unit` declaration (task
/// `52a39301`). The unit names what one counted eval-set unit is; it does
/// not change the arithmetic.
pub const EVAL_SET_UNITS: &[&str] = &[
    "task", "case", "rollout", "branch", "item", "scenario", "problem", "other",
];

/// The one canonical countable eval-set shape (task `52a39301`, operator
/// ruling 2026-12-08). A declaration carrying any reserved key must be this
/// shape; the registry verifies the size from `eval_set_items`.
pub const EVAL_SET_SCHEMA_V1: &str = "eval-set-v1";
pub const EVAL_SET_SCHEMA_KEY: &str = "eval_set_schema";
pub const EVAL_SET_SIZE_KEY: &str = "eval_set_size";
pub const EVAL_SET_UNIT_KEY: &str = "eval_set_unit";
pub const EVAL_SET_ITEMS_KEY: &str = "eval_set_items";
const RESERVED_EVAL_SET_KEYS: &[&str] = &[
    EVAL_SET_SCHEMA_KEY,
    EVAL_SET_SIZE_KEY,
    EVAL_SET_UNIT_KEY,
    EVAL_SET_ITEMS_KEY,
];

/// Experiment lifecycle (§P8.4): proposed at registration, running once the
/// first variant registers, resolved by the first selection. One selection
/// resolves an experiment; a further selection is a failed_precondition
/// conflict, never a silent overwrite.
///
/// Closed status vocabulary for population queries — parse-don't-validate
/// at the tool boundary: the tool schema renders the closed set and invalid
/// values reject at deserialization instead of reaching the handler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExperimentStatus {
    Proposed,
    Running,
    Resolved,
}

impl ExperimentStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Proposed => "proposed",
            Self::Running => "running",
            Self::Resolved => "resolved",
        }
    }
}

impl std::str::FromStr for ExperimentStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "proposed" => Ok(Self::Proposed),
            "running" => Ok(Self::Running),
            "resolved" => Ok(Self::Resolved),
            other => Err(format!("unknown experiment status {other:?}")),
        }
    }
}

/// Typed scientific outcome vocabulary (ED-2) — the design-family resolution
/// set that replaces `selected`/`rejected` for a design with no meaningful
/// binary baseline. Only the two genuinely binary resolutions (`rejected`,
/// `corroborated`) enter Brier calibration; the bounded and the two void
/// outcomes never test the preregistered binary claim and are excluded on
/// this typed field, never by parsing reject-reason text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScientificOutcome {
    Rejected,
    Corroborated,
    #[serde(rename = "evidence_of_practical_equivalence")]
    Equivalence,
    Inconclusive,
    MeasurementVoid,
    DesignVoid,
}

impl ScientificOutcome {
    /// Every outcome in declaration order, for exhaustive tests.
    pub const ALL: &'static [Self] = &[
        Self::Rejected,
        Self::Corroborated,
        Self::Equivalence,
        Self::Inconclusive,
        Self::MeasurementVoid,
        Self::DesignVoid,
    ];

    /// The wire vocabulary, for the tool schema.
    pub const ALL_STRS: &'static [&'static str] = &[
        "rejected",
        "corroborated",
        "evidence_of_practical_equivalence",
        "inconclusive",
        "measurement_void",
        "design_void",
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "rejected",
            Self::Corroborated => "corroborated",
            Self::Equivalence => "evidence_of_practical_equivalence",
            Self::Inconclusive => "inconclusive",
            Self::MeasurementVoid => "measurement_void",
            Self::DesignVoid => "design_void",
        }
    }
}

impl std::str::FromStr for ScientificOutcome {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "rejected" => Ok(Self::Rejected),
            "corroborated" => Ok(Self::Corroborated),
            "evidence_of_practical_equivalence" => Ok(Self::Equivalence),
            "inconclusive" => Ok(Self::Inconclusive),
            "measurement_void" => Ok(Self::MeasurementVoid),
            "design_void" => Ok(Self::DesignVoid),
            other => Err(format!("unknown scientific outcome {other:?}")),
        }
    }
}

/// The stored resolution token: a legacy `selected`/`rejected` verdict or a
/// typed [`ScientificOutcome`].
///
/// This replaces the former dual-use `verdict` string, which held either a
/// legacy verdict or a scientific outcome and needed three error variants to
/// police the union. The variant now carries which vocabulary resolved the
/// experiment, so the store cannot represent a mismatched pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionToken {
    Selected,
    Rejected,
    Scientific(ScientificOutcome),
}

impl ResolutionToken {
    /// The legacy verdict vocabulary, for the `verdict` tool schema.
    pub const LEGACY_VERDICTS: &'static [&'static str] = &["selected", "rejected"];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Selected => "selected",
            Self::Rejected => "rejected",
            Self::Scientific(outcome) => outcome.as_str(),
        }
    }

    /// The scientific outcome when this resolution came through the typed
    /// field; `None` for a legacy verdict.
    #[must_use]
    pub const fn scientific_outcome(self) -> Option<ScientificOutcome> {
        match self {
            Self::Scientific(outcome) => Some(outcome),
            Self::Selected | Self::Rejected => None,
        }
    }

    /// Affirmative resolutions require a named human review record.
    #[must_use]
    pub const fn is_affirmative(self) -> bool {
        matches!(
            self,
            Self::Selected
                | Self::Scientific(
                    ScientificOutcome::Corroborated | ScientificOutcome::Equivalence
                )
        )
    }

    /// A rejection must name why; every other resolution stands on its typed
    /// field alone.
    #[must_use]
    pub const fn requires_reject_reasons(self) -> bool {
        matches!(
            self,
            Self::Rejected | Self::Scientific(ScientificOutcome::Rejected)
        )
    }

    /// Only a legacy `selected` names a winning variant.
    #[must_use]
    pub const fn requires_selected_variant(self) -> bool {
        matches!(self, Self::Selected)
    }
}

impl std::str::FromStr for ResolutionToken {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "selected" => Ok(Self::Selected),
            "rejected" => Ok(Self::Rejected),
            other => ScientificOutcome::from_str(other)
                .map(Self::Scientific)
                .map_err(|_| format!("unknown resolution token {other:?}")),
        }
    }
}

impl Serialize for ResolutionToken {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ResolutionToken {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

// The pre-registered prediction is "the tiny controller" of the repair plan
// (§P8.1): the confidence is the experiment's own probability for the claim.
/// The prediction declared before any measurement.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Prediction {
    /// The falsifiable claim, stated so the measured outcome can refute it.
    pub claim: String,
    /// The probability that the claim holds, in [0, 1].
    pub confidence: f64,
}

// Added by the 2026-10-19 scientific-design evolution (task `f1a90cd2`).
/// The seal attestation for a design with no meaningful binary baseline pass
/// rate (single-arm calibration, observational estimation, equivalence).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ScientificHeadroom {
    /// The design family, for example `measurement_or_calibration`,
    /// `observational_estimation`, `single_arm` or `equivalence`. Not blank.
    pub design_family: String,
    /// What makes this design informative, stated so it can fail. Not blank.
    pub criterion: String,
    /// Report references that support the criterion. May be empty.
    pub evidence: Vec<String>,
}

/// Rubric kinds (the v3 create-idea rules + fish-papers A4 disqualifier):
/// every declaration carries at least one `metric` rubric and at least one
/// `implementation` or `grounded_report` rubric, and may carry `disqualifier`
/// rubrics naming hard-void Goodhart traps.
pub const RUBRIC_KIND_METRIC: &str = "metric";
pub const RUBRIC_KIND_IMPLEMENTATION: &str = "implementation";
pub const RUBRIC_KIND_GROUNDED_REPORT: &str = "grounded_report";
pub const RUBRIC_KIND_DISQUALIFIER: &str = "disqualifier";

pub const RUBRIC_KINDS: &[&str] = &[
    RUBRIC_KIND_METRIC,
    RUBRIC_KIND_IMPLEMENTATION,
    RUBRIC_KIND_GROUNDED_REPORT,
    RUBRIC_KIND_DISQUALIFIER,
];

/// Shared rubric-runtime authority vocabulary.
pub use hkask_rubric::Authority;

/// Pinned assessment authority classes (fish-papers A4): keeps deterministic
/// checks, pinned AI judges, and named human signers strictly separated so one
/// never stands in for another.
pub const RUBRIC_AUTHORITY_DETERMINISTIC: &str = Authority::Deterministic.as_str();
pub const RUBRIC_AUTHORITY_PINNED_AI_JUDGE: &str = Authority::PinnedAiJudge.as_str();
pub const RUBRIC_AUTHORITY_NAMED_HUMAN: &str = Authority::NamedHuman.as_str();

pub const RUBRIC_AUTHORITIES: &[&str] = &[
    RUBRIC_AUTHORITY_DETERMINISTIC,
    RUBRIC_AUTHORITY_PINNED_AI_JUDGE,
    RUBRIC_AUTHORITY_NAMED_HUMAN,
];

// The vocabulary follows the derived-registry `rubric` entry (operator
// ruling 2026-10-15): contains / not_contains / regex plus a report form.
/// How a rubric is checked. The server stores this declaration and never
/// runs the check.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RubricVerification {
    /// The evidence must contain the spec string.
    Contains { spec: String },
    /// The evidence must not contain the spec string.
    NotContains { spec: String },
    /// The evidence must match the regex pattern.
    Regex { pattern: String },
    /// A recorded harness report carries the evidence.
    ReportRef { harness: String },
}

fn rubric_kind_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "string", "enum": RUBRIC_KINDS})
}

fn optional_rubric_authority_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({
        "anyOf": [
            {"type": "string", "enum": RUBRIC_AUTHORITIES},
            {"type": "null"}
        ]
    })
}

/// One pass/fail criterion, declared before measurement.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Rubric {
    /// Unique snake_case identifier: lowercase letters, digits and
    /// underscores, not starting with a digit.
    pub id: String,
    /// What passing means, stated so it can be measured. Not blank.
    pub description: String,
    /// The rubric kind.
    #[schemars(schema_with = "rubric_kind_schema")]
    pub kind: String,
    /// How the rubric is checked.
    pub verification: RubricVerification,
    /// Optional pinned assessment authority class (`deterministic`,
    /// `pinned_ai_judge`, or `named_human`) so one authority never stands in
    /// for another. Sealed into the contract fingerprint when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "optional_rubric_authority_schema")]
    pub authority: Option<String>,
}

impl Rubric {
    /// The pinned assessment authority as the shared rubric-runtime enum.
    pub fn authority_class(&self) -> Option<Authority> {
        self.authority.as_deref()?.parse().ok()
    }
}

/// Validate a declaration's rubric bundle (the v3 create-idea rules):
/// non-empty; at least one `metric` rubric; at least one `implementation`
/// or `grounded_report` rubric; known kinds; unique stable snake_case
/// ids; non-empty descriptions.
pub fn validate_rubrics(rubrics: &[Rubric]) -> Result<(), ExperimentationError> {
    if rubrics.is_empty() {
        return Err(ExperimentationError::RubricsRequired);
    }
    let mut seen_ids = std::collections::HashSet::new();
    for rubric in rubrics {
        if rubric.id.trim().is_empty() {
            return Err(ExperimentationError::Empty("rubric id"));
        }
        if !rubric
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
            || rubric.id.starts_with(|c: char| c.is_ascii_digit())
        {
            return Err(ExperimentationError::RubricIdInvalid(rubric.id.clone()));
        }
        if !seen_ids.insert(rubric.id.clone()) {
            return Err(ExperimentationError::DuplicateRubricId(rubric.id.clone()));
        }
        if rubric.description.trim().is_empty() {
            return Err(ExperimentationError::Empty("rubric description"));
        }
        if !RUBRIC_KINDS.contains(&rubric.kind.as_str()) {
            return Err(ExperimentationError::UnknownRubricKind(rubric.kind.clone()));
        }
        if let Some(ref auth) = rubric.authority
            && auth.parse::<Authority>().is_err()
        {
            return Err(ExperimentationError::UnknownRubricAuthority(auth.clone()));
        }
        if rubric.kind == RUBRIC_KIND_DISQUALIFIER
            && !matches!(
                rubric.authority_class(),
                Some(Authority::Deterministic | Authority::NamedHuman)
            )
        {
            return Err(ExperimentationError::InvalidDisqualifierAuthority(
                rubric.id.clone(),
                rubric.authority.clone(),
            ));
        }
    }
    if !rubrics.iter().any(|r| r.kind == RUBRIC_KIND_METRIC) {
        return Err(ExperimentationError::RubricsMissingKind(RUBRIC_KIND_METRIC));
    }
    if !rubrics
        .iter()
        .any(|r| r.kind == RUBRIC_KIND_IMPLEMENTATION || r.kind == RUBRIC_KIND_GROUNDED_REPORT)
    {
        return Err(ExperimentationError::RubricsMissingKind(
            "implementation or grounded_report",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod eval_set_size_tests {
    use super::*;

    #[test]
    fn absent_reserved_keys_are_unknown() {
        assert_eq!(
            validate_eval_set_size(&serde_json::json!({"task_set": "fixed-5"})).unwrap(),
            None
        );
        assert_eq!(
            validate_eval_set_size(&serde_json::json!("prose fixed_task_set")).unwrap(),
            None
        );
        assert_eq!(
            validate_eval_set_size(&serde_json::json!([1, 2, 3])).unwrap(),
            None
        );
    }

    #[test]
    fn canonical_declaration_computes_and_verifies_size() {
        let computed = validate_eval_set_size(&serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [{"id": "a"}, {"id": "b"}]
        }))
        .unwrap()
        .expect("canonical");
        assert_eq!(computed, (2, "task".to_string()));

        let verified = validate_eval_set_size(&serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [{"id": "a"}, {"id": "b"}],
            "eval_set_size": 2
        }))
        .unwrap()
        .expect("verified");
        assert_eq!(verified, (2, "task".to_string()));
    }

    #[test]
    fn invalid_declarations_are_typed_errors() {
        for eval_set in [
            // A declared size outside the canonical shape is never stored.
            serde_json::json!({"eval_set_size": 12, "eval_set_unit": "task"}),
            serde_json::json!({"eval_set_unit": "task"}),
            serde_json::json!({"eval_set_items": [1, 2]}),
            // Wrong or missing schema version.
            serde_json::json!({
                "eval_set_schema": "eval-set-v2",
                "eval_set_unit": "task",
                "eval_set_items": [1]
            }),
            // Missing or invalid unit.
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_items": [1]
            }),
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "widgets",
                "eval_set_items": [1]
            }),
            // Items must be a non-empty array.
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
            // A declared size must match the counted items.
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
            serde_json::json!({
                "eval_set_schema": "eval-set-v1",
                "eval_set_unit": "task",
                "eval_set_items": [1, 2],
                "eval_set_size": 1.5
            }),
        ] {
            assert!(
                matches!(
                    validate_eval_set_size(&eval_set),
                    Err(ExperimentationError::EvalSetSizeInvalid(_))
                ),
                "{eval_set}"
            );
        }
    }
}

#[cfg(test)]
mod rubric_authority_tests {
    use super::*;

    #[test]
    fn authority_class_uses_the_shared_rubric_vocabulary() {
        let mut rubric = Rubric {
            id: "r1".into(),
            description: "a rubric".into(),
            kind: RUBRIC_KIND_METRIC.into(),
            verification: RubricVerification::Contains { spec: "x".into() },
            authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.into()),
        };
        assert_eq!(rubric.authority_class(), Some(Authority::NamedHuman));

        rubric.authority = Some("self_certified_agent".into());
        assert_eq!(rubric.authority_class(), None);
    }
}

/// Validate an optional scientific `DesignSpec` (task `f1a90cd2`): it must be
/// a JSON object carrying a non-empty `spec_version` string, so a stored
/// design is always versioned (the versioned-artifact requirement). `None` is
/// valid — legacy artifact experiments carry no design.
pub fn validate_design_spec(
    design_spec: Option<&serde_json::Value>,
) -> Result<(), ExperimentationError> {
    let Some(spec) = design_spec else {
        return Ok(());
    };
    let Some(object) = spec.as_object() else {
        return Err(ExperimentationError::DesignSpecInvalid(
            "not a JSON object".to_string(),
        ));
    };
    match object
        .get("spec_version")
        .and_then(serde_json::Value::as_str)
    {
        Some(version) if !version.trim().is_empty() => Ok(()),
        _ => Err(ExperimentationError::DesignSpecInvalid(
            "missing or empty spec_version".to_string(),
        )),
    }
}

/// Validate the reserved eval-set declaration (task `52a39301`, operator
/// ruling 2026-12-08: the registry checks the count, it does not take it on
/// trust).
///
/// The one canonical shape is an object with `eval_set_schema` =
/// [`EVAL_SET_SCHEMA_V1`], `eval_set_unit` in [`EVAL_SET_UNITS`], and a
/// non-empty `eval_set_items` array. The verified size is the array length.
/// `eval_set_size` may be omitted; when present it must be a positive integer
/// equal to the array length. A declaration carrying any reserved key but not
/// this shape is refused, so an unverified size never enters the registry. A
/// declaration with no reserved key is **unknown** — never zero and never
/// inferred from the heterogeneous payload.
pub fn validate_eval_set_size(
    eval_set: &serde_json::Value,
) -> Result<Option<(u64, String)>, ExperimentationError> {
    let Some(object) = eval_set.as_object() else {
        return Ok(None);
    };
    if !RESERVED_EVAL_SET_KEYS
        .iter()
        .any(|key| object.contains_key(*key))
    {
        return Ok(None);
    }
    let invalid = ExperimentationError::EvalSetSizeInvalid;
    if object
        .get(EVAL_SET_SCHEMA_KEY)
        .and_then(|value| value.as_str())
        != Some(EVAL_SET_SCHEMA_V1)
    {
        return Err(invalid(format!(
            "reserved eval-set keys require {EVAL_SET_SCHEMA_KEY} = {EVAL_SET_SCHEMA_V1:?} with {EVAL_SET_UNIT_KEY} and a non-empty {EVAL_SET_ITEMS_KEY} array"
        )));
    }
    let unit = object
        .get(EVAL_SET_UNIT_KEY)
        .and_then(|value| value.as_str())
        .ok_or_else(|| invalid(format!("{EVAL_SET_UNIT_KEY} must be a string")))?;
    if !EVAL_SET_UNITS.contains(&unit) {
        return Err(invalid(format!(
            "eval_set_unit must be one of {}; got {unit:?}",
            EVAL_SET_UNITS.join(", ")
        )));
    }
    let items = object
        .get(EVAL_SET_ITEMS_KEY)
        .and_then(|value| value.as_array())
        .ok_or_else(|| invalid(format!("{EVAL_SET_ITEMS_KEY} must be an array")))?;
    if items.is_empty() {
        return Err(invalid(format!(
            "{EVAL_SET_ITEMS_KEY} must contain at least one item"
        )));
    }
    let computed = items.len() as u64;
    if let Some(declared) = object.get(EVAL_SET_SIZE_KEY) {
        let declared = declared
            .as_u64()
            .filter(|size| *size >= 1 && *size <= i64::MAX as u64)
            .ok_or_else(|| {
                invalid("eval_set_size must be a positive integer within the i64 range".to_string())
            })?;
        if declared != computed {
            return Err(invalid(format!(
                "eval_set_size {declared} does not match {EVAL_SET_ITEMS_KEY} length {computed}"
            )));
        }
    }
    Ok(Some((computed, unit.to_string())))
}

/// Validate a tagged scientific headroom criterion (task `f1a90cd2`): the
/// design family and criterion must be non-empty. The evidence refs may be
/// empty only when the criterion is self-evident from the design family; a
/// supplied criterion is never silently blanked.
pub fn validate_scientific_headroom(
    headroom: &ScientificHeadroom,
) -> Result<(), ExperimentationError> {
    if headroom.design_family.trim().is_empty() || headroom.criterion.trim().is_empty() {
        return Err(ExperimentationError::ScientificHeadroomIncomplete);
    }
    Ok(())
}

/// A registered experiment (§P8.4 `experiment_propose`).
#[derive(Debug, Clone, Serialize)]
pub struct ExperimentRecord {
    pub id: String,
    pub hypothesis: String,
    pub layer: String,
    pub genotype_refs: Vec<String>,
    pub eval_set: serde_json::Value,
    /// Verified eval-set size (canonical `eval-set-v1` only, task
    /// `52a39301`); `None` means unknown — never zero and never inferred.
    pub eval_set_size: Option<u64>,
    /// Verified eval-set unit; `None` when the size is unknown.
    pub eval_set_unit: Option<String>,
    pub fitness_fn: String,
    pub noise_band: serde_json::Value,
    pub prediction: Prediction,
    pub budget: serde_json::Value,
    /// The machine-readable run ceiling parsed from `budget.max_runs` at
    /// declaration (§P8.9 step 2, D-1 enforce) — the Layer-A set point the
    /// store enforces at `fitness_record` and `final_evaluation_record`.
    pub max_runs: u64,
    /// The linked kanban goal (§P8.9 step 5) — the goal loop Brier-scores
    /// the pre-registered claim against the measured outcome; this field is
    /// the explicit registry ↔ goal-loop join.
    pub linked_goal_id: Option<String>,
    /// The earlier experiment this revised inquiry continues. This is
    /// inquiry metadata, distinct from replay's `experiment_key`; it is not
    /// part of the sealed measurement contract.
    pub continues_experiment_id: Option<String>,
    /// Expected maximum days between recorded progress events (variant, seal,
    /// fitness, final evaluation, dispatch) before the health sensor flags the
    /// experiment as stuck (card 47f4389c, Option B). `None` keeps the default
    /// stale set point (`DEFAULT_EXPERIMENTATION_STALE_DAYS`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_progress_interval_days: Option<u64>,
    /// Declared operational block reason (card 47f4389c, Option B). A running
    /// experiment with a block reason is excluded from `stuck_running` and
    /// surfaced separately as decision/resource queue depth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_reason: Option<ExperimentBlockReason>,
    /// The typed rubric bundle (P1, the agentic-scientist-v3 integration) —
    /// the machine-checkable eval contract declared before measurement.
    pub rubrics: Vec<Rubric>,
    /// The optional typed, versioned scientific `DesignSpec` (task
    /// `f1a90cd2`) — present for scientific-hypothesis declarations carrying a
    /// first-class design, `None` for legacy artifact experiments. When
    /// present it joins the seal fingerprint, so post-seal design drift is
    /// refused rather than silently reused.
    pub design_spec: Option<serde_json::Value>,
    pub status: ExperimentStatus,
    pub created_at: String,
}

/// Compact summary row returned by `population_query` (EX-17 item 4).
///
/// Omits the large declaration blobs (`eval_set`, `rubrics`, `genotype_refs`,
/// `noise_band`, `budget`, `design_spec`, `fitness_fn`) so listing up to 200
/// experiments stays compact; callers use `lineage_read` for the full
/// declaration, variants, fitness records, and resolution. Retains `prediction`
/// so `eureka-cycle`'s `EUR-1` reconciliation check can verify pre-seal
/// confidence directly from the population readback.
#[derive(Debug, Clone, Serialize)]
pub struct ExperimentSummary {
    pub id: String,
    pub hypothesis: String,
    pub layer: String,
    pub status: ExperimentStatus,
    pub created_at: String,
    pub max_runs: u64,
    pub prediction: Prediction,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked_goal_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continues_experiment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_progress_interval_days: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_reason: Option<ExperimentBlockReason>,
}

/// Declared operational block reason for a running experiment (card 47f4389c,
/// operator ruling 2026-12-24 Option B).
///
/// An experiment blocked on an operator decision, resource/budget ceiling, or
/// external dependency cannot make progress under current constraints; it is
/// excluded from `experimentation_stuck_experiments` and surfaced separately as
/// decision/resource queue depth.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ExperimentBlockReason {
    /// Awaiting an operator decision, ruling, or authorization.
    OperatorDecision,
    /// Blocked on inference capacity, run budget, or an exclusive machine window.
    ResourceBudget,
    /// Blocked on an upstream experiment sealing or an uncommitted/external instrument.
    ExternalDependency,
}

impl ExperimentBlockReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OperatorDecision => "operator_decision",
            Self::ResourceBudget => "resource_budget",
            Self::ExternalDependency => "external_dependency",
        }
    }

    pub fn from_db(raw: &str) -> Result<Self, ExperimentationError> {
        match raw {
            "operator_decision" => Ok(Self::OperatorDecision),
            "resource_budget" => Ok(Self::ResourceBudget),
            "external_dependency" => Ok(Self::ExternalDependency),
            other => Err(ExperimentationError::Serialization(format!(
                "unknown experiment block_reason: {other}"
            ))),
        }
    }
}

impl std::fmt::Display for ExperimentBlockReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Variant roles (P4): the baseline is the pre-registered comparison
/// point — exactly one per experiment; a challenger is a candidate
/// replacement; an ablation derives from a parent variant to isolate one
/// component's contribution (the derived-registry `ablation` ruling,
/// operator 2026-10-15).
pub const VARIANT_ROLE_BASELINE: &str = "baseline";
pub const VARIANT_ROLE_CHALLENGER: &str = "challenger";
pub const VARIANT_ROLE_ABLATION: &str = "ablation";

pub const VARIANT_ROLES: &[&str] = &[
    VARIANT_ROLE_BASELINE,
    VARIANT_ROLE_CHALLENGER,
    VARIANT_ROLE_ABLATION,
];

/// A registered variant — one genotype configuration inside an experiment,
/// with its parent for lineage (§P8.1).
#[derive(Debug, Clone, Serialize)]
pub struct VariantRecord {
    pub id: String,
    pub experiment_id: String,
    pub genotype_config: serde_json::Value,
    pub parent_variant_id: Option<String>,
    /// baseline | challenger | ablation (P4).
    pub role: String,
    pub created_at: String,
}

/// The caller-selectable post-seal fitness kind on the wire.
///
/// `Admission` is the default; `Confirmation` is a separate measurement
/// under the same seal. The store derives `Baseline` and `HeldOut` itself,
/// so neither is a caller-selectable kind.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FitnessKind {
    #[default]
    Admission,
    Confirmation,
}

/// The registry-derived stage of a measurement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementStage {
    Baseline,
    Admission,
    Confirmation,
    HeldOut,
}

impl MeasurementStage {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Admission => "admission",
            Self::Confirmation => "confirmation",
            Self::HeldOut => "held_out",
        }
    }

    /// Legacy rows have no stored stage. They derive one from their seal
    /// citation; the registry does not backfill the column.
    #[must_use]
    pub const fn from_legacy_seal(seal_id: Option<&str>) -> Self {
        if seal_id.is_some() {
            Self::Admission
        } else {
            Self::Baseline
        }
    }
}

impl std::str::FromStr for MeasurementStage {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "baseline" => Ok(Self::Baseline),
            "admission" => Ok(Self::Admission),
            "confirmation" => Ok(Self::Confirmation),
            "held_out" => Ok(Self::HeldOut),
            other => Err(format!("unknown measurement stage {other:?}")),
        }
    }
}

/// A fitness record — recorded report refs the caller asserts name real
/// reports (§P8.3); the server stores the declaration, it does not
/// authenticate the reports.
#[derive(Debug, Clone, Serialize)]
pub struct FitnessRecord {
    pub id: String,
    pub experiment_id: String,
    pub variant_id: String,
    pub runs: Vec<String>,
    /// The number of rollouts the referenced reports cover (§P8.9 step 2) —
    /// a report reference names a harness run whose rollout count the
    /// caller states; the store sums these against `max_runs`.
    pub run_count: u64,
    pub scores: serde_json::Value,
    /// The seal this record cites (P2) — required for post-seal records;
    /// NULL for the baseline's own pre-seal measurement.
    pub seal_id: Option<String>,
    /// The store-derived measurement stage. New rows persist it; legacy
    /// rows derive it from `seal_id` without a fabricated backfill.
    pub stage: MeasurementStage,
    /// Explicit assumptions declared by the caller alongside this fitness
    /// record (Notes on Architectural Grounding, Implication 18).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declared_assumptions: Vec<String>,
    pub created_at: String,
}

/// Declared outcome for one `kind: disqualifier` rubric at selection time
/// (fish-papers PDCA-1 / ADOPT-2). Every sealed disqualifier must be accounted
/// for on affirmative resolutions (`selected`, `corroborated`,
/// `evidence_of_practical_equivalence`); any triggered disqualifier voids
/// affirmative selection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct DisqualifierOutcome {
    /// The `id` of a declared `kind: disqualifier` rubric on this experiment.
    pub rubric_id: String,
    /// Whether the disqualifier fired (`true` voids affirmative selection).
    pub triggered: bool,
    /// Run or harness artifact reference backing this assessment. Required
    /// (non-empty) on affirmative resolutions (`selected`, `corroborated`,
    /// `evidence_of_practical_equivalence`) so disqualifiers cannot be
    /// rubber-stamped away without a checkable receipt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence_ref: Option<String>,
}

/// Provider-reported token usage for one completed dispatch.
///
/// This is present only when the provider actually reported usage. Absence is
/// not zero: a caller that cannot measure tokens passes `None`, and the
/// receipt keeps `usage_reported = false` with NULL token columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DispatchTokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

/// A server-owned dispatch receipt — the durable record of one bounded
/// explicit-message inference step. The receipt binds the approved request
/// digest to the experiment/variant/step identity, the destination, the
/// requested and reported model, and the result or error. A `reserved` row
/// is a budget-spending dispatch whose outcome is not yet recorded (a crash
/// leaves it visible as uncertain, never silently unspent).
#[derive(Debug, Clone, Serialize)]
pub struct DispatchReceipt {
    pub id: String,
    pub experiment_id: String,
    pub variant_id: String,
    pub step_id: String,
    pub request_digest: String,
    pub destination: String,
    pub requested_model: String,
    /// `live` (inference port) or `scripted` (operator-supplied offline reply).
    pub mode: String,
    /// `reserved` | `success` | `failure` | `uncertain`.
    pub status: String,
    pub reported_model: Option<String>,
    pub result_text: Option<String>,
    pub error: Option<String>,
    pub run_count: u64,
    /// Provider-reported prompt tokens; `None` when usage was not reported.
    pub prompt_tokens: Option<u32>,
    /// Provider-reported completion tokens; `None` when usage was not reported.
    pub completion_tokens: Option<u32>,
    /// Provider-reported total tokens; `None` when usage was not reported.
    pub total_tokens: Option<u32>,
    /// Whether the provider reported usage. False means the token fields are
    /// absent, never that the call used zero tokens.
    pub usage_reported: bool,
    pub created_at: String,
}

/// A selection fossil — selected and rejected both retained (§P8.7-Q4).
#[derive(Debug, Clone, Serialize)]
pub struct SelectionRecord {
    pub id: String,
    pub experiment_id: String,
    /// The resolution token. The field keeps its historical wire name
    /// (`verdict`) but is now typed: a legacy `Selected`/`Rejected` or a
    /// `Scientific(outcome)`.
    pub verdict: ResolutionToken,
    pub selected_variant_id: Option<String>,
    pub reject_reasons: Vec<String>,
    pub algedonic_reference: Option<String>,
    /// The typed scientific outcome when this selection resolved a scientific
    /// design rather than a legacy artifact experiment. `None` for legacy
    /// `selected`/`rejected` selections; the calibration record keys on this
    /// field, never on reject-reason text.
    pub scientific_outcome: Option<ScientificOutcome>,
    /// Recorded outcomes for declared `kind: disqualifier` rubrics.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rubric_outcomes: Vec<DisqualifierOutcome>,
    pub created_at: String,
}

/// A sealed eval contract (P2) — the frozen measurement agreement: the
/// SHA-256 fingerprint over the declaration's (eval_set, rubrics,
/// fitness_fn, noise_band), plus the headroom attestation (the baseline
/// variant, its fitness evidence, and its measured non-saturation).
#[derive(Debug, Clone, Serialize)]
pub struct SealRecord {
    pub id: String,
    pub experiment_id: String,
    /// SHA-256 (hex) over the canonical JSON of the sealed contract
    /// fields — identical declarations seal to identical fingerprints.
    pub fingerprint: String,
    /// The baseline variant the seal attests (P4 role).
    pub baseline_variant_id: String,
    /// The fitness-record ids that evidence the baseline measurement.
    pub baseline_fitness_ids: Vec<String>,
    /// The measured baseline pass rate — validated < 1.0 at seal time
    /// (the headroom pre-check, §5 Q6). `None` for a design-family seal
    /// attested by `scientific_headroom` instead.
    pub baseline_pass_rate: Option<f64>,
    /// The tagged scientific headroom criterion (task `f1a90cd2`) for a design
    /// family without a meaningful binary baseline pass rate. Exactly one of
    /// `baseline_pass_rate` / `scientific_headroom` is set.
    pub scientific_headroom: Option<ScientificHeadroom>,
    pub created_at: String,
}

/// A sealed final evaluation (P3) — the leading variant re-scored on the
/// selection set: run refs disjoint from every prior fitness record and
/// final evaluation for the experiment (the GEPA feedback/selection split
/// made mechanical), counted against the declared budget.
#[derive(Debug, Clone, Serialize)]
pub struct FinalEvaluationRecord {
    pub id: String,
    pub experiment_id: String,
    pub variant_id: String,
    /// The seal whose frozen contract this evaluation runs under.
    pub seal_id: String,
    /// Derived stage: a final evaluation is always held out.
    pub stage: MeasurementStage,
    pub runs: Vec<String>,
    pub run_count: u64,
    pub scores: serde_json::Value,
    pub created_at: String,
}

/// Per-experiment health row for the regulation snapshot (§P8.9 step 1) —
/// what the bridge's `ExperimentationHealthSensor` reads to find stuck
/// experiments, and nothing else.
#[derive(Debug, Clone, Serialize)]
pub struct ExperimentHealth {
    pub id: String,
    pub status: ExperimentStatus,
    pub created_at: String,
    /// The latest recorded progress timestamp: the experiment's creation, its
    /// newest variant registration, its seal, its newest fitness record, its
    /// newest final evaluation, or its newest dispatch receipt, whichever is
    /// latest (card 47f4389c, Option B). Staleness reads this, not `created_at`.
    pub last_activity_at: String,
    pub max_runs: u64,
    /// Runs recorded so far: fitness records plus final evaluations plus
    /// dispatch receipts, the same sum the budget refusal uses.
    pub recorded_runs: u64,
    /// Per-experiment expected progress interval in days. `None` falls back to
    /// the sensor's default stale set point (`stale_days`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_progress_interval_days: Option<u64>,
    /// Declared block reason. When present, the experiment is excluded from
    /// `stuck_running` and surfaced separately via `blocked_running`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub block_reason: Option<ExperimentBlockReason>,
}

/// One running experiment excluded from the stuck count because it carries a
/// declared operational block reason (card 47f4389c, Option B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlockedExperiment {
    pub id: String,
    pub block_reason: ExperimentBlockReason,
}

/// The registry's health snapshot: every experiment with its recorded-run
/// total against its ceiling.
#[derive(Debug, Clone, Serialize)]
pub struct ExperimentationHealthSnapshot {
    pub experiments: Vec<ExperimentHealth>,
}

impl ExperimentationHealthSnapshot {
    /// Ids of running experiments that are stuck (§P8.9 step 1, D-3, card
    /// 47f4389c Option B): unblocked running experiments with no recorded
    /// progress past their expected interval (or `default_stale_days` when
    /// undeclared), or with their whole declared budget recorded but no
    /// verdict yet. Experiments carrying a declared `block_reason` are
    /// excluded and surfaced separately via `blocked_running()`. An
    /// unparseable timestamp reads as stuck — visible, never silent.
    pub fn stuck_running(&self, default_stale_days: u64) -> Vec<String> {
        let now = chrono::Utc::now();
        self.experiments
            .iter()
            .filter(|experiment| {
                experiment.status == ExperimentStatus::Running && experiment.block_reason.is_none()
            })
            .filter(|experiment| {
                let interval_days = experiment
                    .expected_progress_interval_days
                    .unwrap_or(default_stale_days);
                let cutoff = now - chrono::Duration::days(interval_days as i64);
                let stale = chrono::DateTime::parse_from_rfc3339(&experiment.last_activity_at)
                    .map(|stamp| stamp.with_timezone(&chrono::Utc) < cutoff)
                    .unwrap_or(true);
                let spent = experiment.recorded_runs >= experiment.max_runs;
                stale || spent
            })
            .map(|experiment| experiment.id.clone())
            .collect()
    }

    /// Running experiments excluded from `stuck_running` because they carry a
    /// declared operational block reason, surfaced separately as
    /// decision/resource queue depth (card 47f4389c, Option B).
    pub fn blocked_running(&self) -> Vec<BlockedExperiment> {
        self.experiments
            .iter()
            .filter(|experiment| experiment.status == ExperimentStatus::Running)
            .filter_map(|experiment| {
                experiment
                    .block_reason
                    .map(|block_reason| BlockedExperiment {
                        id: experiment.id.clone(),
                        block_reason,
                    })
            })
            .collect()
    }

    /// Queue-depth counts of blocked running experiments grouped by
    /// `ExperimentBlockReason`.
    pub fn blocked_queue_depth(&self) -> std::collections::BTreeMap<ExperimentBlockReason, usize> {
        let mut counts = std::collections::BTreeMap::new();
        for blocked in self.blocked_running() {
            *counts.entry(blocked.block_reason).or_insert(0) += 1;
        }
        counts
    }
}

/// Registry failures, classified per-variant for MCP dispatch — never a
/// blanket internal (project rule).
#[derive(Debug, thiserror::Error)]
pub enum ExperimentationError {
    #[error("experiment {0} not found")]
    ExperimentNotFound(String),
    #[error("expected_progress_interval_days must be a positive integer within i64 range, got {0}")]
    InvalidExpectedProgressInterval(u64),
    #[error("continued experiment {0} not found")]
    ContinuationNotFound(String),
    #[error("variant {0} not found")]
    VariantNotFound(String),
    #[error(
        "experiment {0} is already resolved — it no longer accepts variants, fitness, or selection"
    )]
    ExperimentResolved(String),
    #[error("variant {0} does not belong to experiment {1}")]
    VariantNotInExperiment(String, String),
    #[error("no experiment or variant has id {0}")]
    ArtifactNotFound(String),
    #[error("no dispatch receipt for {0}")]
    DispatchNotFound(String),
    #[error(
        "dispatch for experiment {0} variant {1} step {2} is already bound to a different request digest"
    )]
    DispatchDigestConflict(String, String, String),
    #[error(
        "dispatch approved digest does not match the computed request: approved {approved}, computed {computed}"
    )]
    DispatchDigestMismatch { approved: String, computed: String },
    #[error("experiment {0} is not sealed — only the baseline variant may dispatch before sealing")]
    DispatchRequiresBaseline(String),
    #[error("layer must be one of {}; got {:?}", LAYERS.join(", "), .0)]
    UnknownLayer(String),
    #[error("{0} must not be blank when supplied; omit the field instead")]
    BlankOptional(&'static str),
    #[error("prediction confidence must be in [0, 1], got {0}")]
    ConfidenceOutOfRange(f64),
    #[error("budget.max_runs must be a positive integer within the i64 range; budget was: {0}")]
    BudgetMissingMaxRuns(String),
    #[error(
        "experiment {0} budget exhausted: recording {1} total runs would exceed the declared ceiling of {2}"
    )]
    BudgetExhausted(String, u64, u64),
    #[error(
        "run_count must be a positive integer within the i64 range (the number of runs the referenced reports cover); got {0}"
    )]
    RunCountInvalid(u64),
    #[error(
        "verdict must be one of {}; got {:?} (a scientific outcome goes in scientific_outcome)",
        ResolutionToken::LEGACY_VERDICTS.join(", "),
        .0
    )]
    UnknownVerdict(String),
    #[error(
        "scientific_outcome must be one of {}; got {:?}",
        ScientificOutcome::ALL_STRS.join(", "),
        .0
    )]
    UnknownScientificOutcome(String),
    #[error("supply exactly one of verdict or scientific_outcome; got {0}")]
    SelectionResolutionConflict(&'static str),
    #[error("stored selection resolution is inconsistent: {0}")]
    InvalidStoredSelection(String),
    #[error(
        "experiment_seal requires exactly one of baseline_pass_rate or scientific_headroom — a design either has a meaningful binary pass rate or it does not, never both and never neither"
    )]
    SealAttestationConflict,
    #[error(
        "design_spec must be a versioned JSON object carrying a non-empty spec_version string; got {0}"
    )]
    DesignSpecInvalid(String),
    #[error("eval_set size declaration invalid: {0}")]
    EvalSetSizeInvalid(String),
    #[error("a selected experiment must name its selected_variant_id")]
    SelectedWithoutVariant,
    #[error("a rejected experiment must record at least one reject_reason")]
    RejectedWithoutReasons,
    #[error("{0} must not be empty")]
    Empty(&'static str),
    #[error("created_since must be an RFC 3339 timestamp, got {0:?}")]
    BadTimestamp(String),
    #[error(
        "the rubric bundle must not be empty: it needs at least one metric rubric and one implementation or grounded_report rubric"
    )]
    RubricsRequired,
    #[error("the rubric bundle must include at least one {0} rubric")]
    RubricsMissingKind(&'static str),
    #[error("rubric kind must be one of {}; got {:?}", RUBRIC_KINDS.join(", "), .0)]
    UnknownRubricKind(String),
    #[error("rubric authority must be one of {}; got {:?}", RUBRIC_AUTHORITIES.join(", "), .0)]
    UnknownRubricAuthority(String),
    #[error(
        "disqualifier rubric {0:?} requires authority 'deterministic' or 'named_human' (probabilistic pinned_ai_judge or untagged authority cannot hard-void); got {1:?}"
    )]
    InvalidDisqualifierAuthority(String, Option<String>),
    #[error(
        "affirmative resolution requires rubric_outcomes covering every declared disqualifier rubric — missing: {0:?}"
    )]
    DisqualifierOutcomeMissing(Vec<String>),
    #[error(
        "affirmative resolution refused: disqualifier rubric(s) triggered: {0:?} — resolve as rejected or void"
    )]
    DisqualifierTriggered(Vec<String>),
    #[error(
        "rubric_outcomes references {0:?}, which is not a declared disqualifier rubric on this experiment"
    )]
    UnknownDisqualifierOutcome(String),
    #[error("duplicate rubric_outcomes entry for disqualifier rubric {0:?}")]
    DuplicateDisqualifierOutcome(String),
    #[error(
        "affirmative selection blocked: disqualifier outcome(s) missing required evidence_ref: {0:?}"
    )]
    DisqualifierEvidenceMissing(Vec<String>),
    #[error(
        "affirmative resolution requires a non-empty algedonic_reference naming the human review record — the registry records the review, it does not replace it"
    )]
    AffirmativeSelectionMissingReview,
    #[error("{0}")]
    SelectionWithoutEvidence(String),
    #[error("duplicate rubric id {0:?} — rubric ids must be unique and stable")]
    DuplicateRubricId(String),
    #[error(
        "rubric id {0:?} must be stable snake_case (lowercase, digits, underscores; not digit-led)"
    )]
    RubricIdInvalid(String),
    #[error("role must be one of {}; got {:?}", VARIANT_ROLES.join(", "), .0)]
    UnknownVariantRole(String),
    #[error(
        "experiment {0} already has its baseline variant {1} — exactly one baseline is allowed"
    )]
    DuplicateBaseline(String, String),
    #[error(
        "an ablation-role variant must name its parent_variant_id — the variant whose component it ablates"
    )]
    AblationWithoutParent,
    #[error(
        "experiment {0} is already sealed by {1} with a different attestation — the seal is permanent"
    )]
    AlreadySealed(String, String),
    #[error(
        "experiment {0} has no seal — record the baseline variant's fitness and seal before recording any other variant or a final evaluation"
    )]
    ExperimentNotSealed(String),
    #[error(
        "confirmation fitness requires an active seal — seal the experiment first, or record admission fitness"
    )]
    ConfirmationRequiresSeal,
    #[error(
        "experiment {0} is sealed by {1} — every fitness record after the seal must cite that seal_id"
    )]
    SealCitationMissing(String, String),
    #[error(
        "baseline pass rate {0} leaves no headroom: the eval set cannot discriminate — resolve the experiment through selection_record (verdict rejected with a no-headroom reason, or scientific_outcome design_void), redesign the eval set and declare a new experiment"
    )]
    NoHeadroom(f64),
    #[error(
        "scientific_headroom.design_family and .criterion must be non-empty — the headroom attestation is the seal's whole claim when no baseline pass rate exists"
    )]
    ScientificHeadroomIncomplete,
    #[error("the seal's baseline variant {0} must carry the baseline role; got role {1:?}")]
    SealBaselineMismatch(String, String),
    #[error("the baseline variant has no recorded fitness — measure it before sealing")]
    SealFitnessMissing,
    #[error("cited seal_id {0} does not match the experiment's seal {1}")]
    SealMismatch(String, String),
    #[error("baseline_pass_rate must be in [0, 1], got {0}")]
    SealPassRateInvalid(f64),
    #[error(
        "a final evaluation's run refs must be unique and appear in no other record of the experiment — overlapping refs: {0:?}"
    )]
    RunRefsNotDisjoint(Vec<String>),
    #[error(
        "experiment_key {0} is already bound to a different declaration — replay convergence returns the existing record only for an identical retry; a different payload under the same key is refused (re-declare under a new key)"
    )]
    ExperimentKeyDiffers(String),
    #[error(
        "variant_key {0} is already bound to a different variant — replay convergence returns the existing record only for an identical retry; a different payload under the same key is refused (register under a new key)"
    )]
    VariantKeyDiffers(String),
    #[error("database error: {0}")]
    Database(#[from] hkask_storage::database::types::DbError),
    #[error("serialization error: {0}")]
    Serialization(String),
}
