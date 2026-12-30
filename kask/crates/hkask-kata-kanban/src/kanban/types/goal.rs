//! Canonical verification ledger. Human closure, assessment, forecasts and
//! retrieval delivery are distinct records; none erases the original goal.
use super::*;
use schemars::JsonSchema;
use std::collections::HashMap;

/// Result of the trusted host scheduling scan: healthy goals by owner plus
/// the rows that could not be decoded/validated. A malformed row is
/// surfaced here instead of aborting every owner's assessment (D58-1).
#[derive(Debug, Clone, PartialEq)]
pub struct GoalScan {
    pub goals: HashMap<WebID, Vec<Goal>>,
    pub errors: Vec<String>,
}

/// The stored row shape is versioned: a change to this struct's own keys (they
/// are closed, so an old row would stop decoding) bumps `schema_version`
/// (never an in-place field swap), updates the key-for-key shape pin in
/// tests/goal_lifecycle.rs, and retires the previous shape's rows under the
/// Forward-only reset policy (GOAL_INTERFACE.md "Schema evolution"). The
/// 2026-11-01 removal of retired schema-3 fields without a bump made every
/// stored schema-3 row undecodable — the outage that made this discipline
/// load-bearing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Goal {
    pub schema_version: u32,
    pub id: GoalID,
    pub goal_text: String,
    pub criteria: Vec<VerificationCriterion>,
    pub criterion_ids: Vec<String>,
    pub task_id: Option<TaskId>,
    pub source: GoalSource,
    pub supersedes: Option<GoalID>,
    pub spec_digest: String,
    pub closure: Option<GoalClosure>,
    pub human_corrections: Vec<NativeGoalOutcomeCorrection>,
    pub assessments: Vec<AssessmentAttempt>,
    pub forecast: Option<GoalForecast>,
    pub forecast_status: ForecastStatus,
    pub scores: Vec<GoalForecastScore>,
    pub revision: u64,
    pub indexed_revision: u64,
    pub(crate) assessment_claim: Option<AssessmentClaim>,
    pub owner: WebID,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalSource {
    pub interaction_id: String,
    pub session_id: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalDeclaration {
    pub goal_text: String,
    pub criteria: Vec<VerificationCriterion>,
    pub task_id: Option<TaskId>,
    pub source: GoalSource,
    pub forecast: Option<GoalForecast>,
    pub supersedes: Option<GoalID>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanClosureChoice {
    AccomplishedAchieved,
    AccomplishedNotAchieved,
    AccomplishedUnknown,
    StopAchieved,
    StopNotAchieved,
    StopUnknown,
}
impl HumanClosureChoice {
    pub fn outcome(self) -> Option<bool> {
        match self {
            Self::AccomplishedAchieved | Self::StopAchieved => Some(true),
            Self::AccomplishedNotAchieved | Self::StopNotAchieved => Some(false),
            Self::AccomplishedUnknown | Self::StopUnknown => None,
        }
    }
}

/// Constructed by authenticated host interaction, never accepted by MCP.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeGoalClosure {
    pub event_id: String,
    pub expected_spec_digest: String,
    pub source: GoalSource,
    pub occurred_at: DateTime<Utc>,
    pub choice: HumanClosureChoice,
    pub evidence_manifest: Vec<GoalEvidence>,
    /// Set only after native disclosure and an actual ActionChoice.
    /// An outcome alone never grants permission to read or share artifacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact_access: Option<LocalArtifactAccessApproval>,
}
/// Trusted native correction; original closure remains unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeGoalOutcomeCorrection {
    pub event_id: String,
    pub expected_spec_digest: String,
    pub source: GoalSource,
    pub occurred_at: DateTime<Utc>,
    pub supersedes_event_id: String,
    pub outcome: Option<bool>,
    pub reason: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalClosure {
    pub input: NativeGoalClosure,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoalEvidence {
    pub id: String,
    pub source: String,
    pub locator: String,
    pub digest: String,
    pub reliability: String,
    pub oracle: String,
    pub limitation: String,
}

/// Versioned native consent freezes the limits shown before closure. A future
/// wider reader requires a new policy and a new explicit human approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalArtifactAccessApproval {
    BoundedUtf8V1,
}
pub const GOAL_ARTIFACT_MAX_FILES: usize = 16;
pub const GOAL_ARTIFACT_MAX_FILE_BYTES: usize = 64 * 1024;
pub const GOAL_ARTIFACT_MAX_TOTAL_BYTES: usize = 256 * 1024;

/// Host-observed input, never accepted through a worker MCP route. Fetched
/// content proves the bytes read, not that the worker's claimed oracle ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalArtifactSnapshot {
    pub evidence_id: String,
    pub observed_at: DateTime<Utc>,
    pub outcome: GoalArtifactReadOutcome,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoalArtifactReadOutcome {
    Fetched {
        source: String,
        sha256: String,
        byte_count: u64,
        content: String,
    },
    Unavailable {
        source: Option<String>,
        reason: String,
        observed_sha256: Option<String>,
        bytes_read: u64,
    },
}

/// Deliberately contains no progress verdict, closure choice, forecast or score.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalAssessmentInput {
    pub goal_id: GoalID,
    pub spec_digest: String,
    pub goal_text: String,
    pub criteria: Vec<AssessmentCriterion>,
    pub evidence_manifest: Vec<GoalEvidence>,
    /// Exact bounded content and read failures persisted before inference.
    pub artifacts: Vec<GoalArtifactSnapshot>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentCriterion {
    pub id: String,
    pub description: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AssessmentClaim {
    pub token: String,
    pub expires_at: DateTime<Utc>,
}
/// The caller-visible result of one `goal_assess` invocation. The canonical
/// attempt record remains the durable source of truth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalAssessmentOutcome {
    /// No attempt was claimed: the work was already complete or another host
    /// owns the live claim.
    NotAttempted,
    /// This call claimed and finalized an attempt whose result was accepted.
    Completed,
    /// This call claimed and finalized an attempt whose result was a failure.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssessmentAttempt {
    pub input: GoalAssessmentInput,
    pub started_at: DateTime<Utc>,
    /// The attempt's outcome as a human-readable audit record. The `Err`
    /// message is produced across the D8 kask_bridge seam — the artifact
    /// capture and the independent assessor both live there, where String
    /// errors are the accepted contract (check-string-errors gate scope
    /// note) — and is persisted as-is; no consumer matches on variants.
    pub result: Option<Result<AssessmentResult, String>>, // string-error-ok
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssessmentResult {
    pub findings: Vec<CriterionFinding>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionEvidenceStatus {
    Supported,
    Contradicted,
    Unknown,
}

impl From<CriterionEvidenceStatus> for hkask_rubric::Verdict {
    fn from(status: CriterionEvidenceStatus) -> Self {
        match status {
            CriterionEvidenceStatus::Supported => Self::Pass,
            CriterionEvidenceStatus::Contradicted => Self::Fail,
            CriterionEvidenceStatus::Unknown => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CriterionFinding {
    pub criterion_id: String,
    pub status: CriterionEvidenceStatus,
    pub evidence_ids: Vec<String>,
    pub note: String,
}

impl CriterionFinding {
    /// Adapt a goal-assessment finding to the shared rubric-runtime vocabulary.
    /// The caller supplies the authority and execution provenance the goal
    /// record does not carry.
    pub fn to_rubric_finding(
        &self,
        authority: hkask_rubric::Authority,
        assessor: impl Into<String>,
        produced_by: hkask_rubric::ProducedBy,
        confirmed_by: Option<String>,
    ) -> hkask_rubric::Finding {
        hkask_rubric::Finding {
            criterion_id: self.criterion_id.clone(),
            verdict: self.status.into(),
            authority,
            assessor: assessor.into(),
            produced_by,
            confirmed_by,
            evidence_refs: self.evidence_ids.clone(),
            note: self.note.clone(),
            rating: None,
            judgment_delta: None,
        }
    }
}
#[cfg(test)]
mod rubric_adapter_tests {
    use super::*;

    #[test]
    fn criterion_finding_converts_to_the_shared_rubric_vocabulary() {
        let finding = CriterionFinding {
            criterion_id: "c1".into(),
            status: CriterionEvidenceStatus::Supported,
            evidence_ids: vec!["e1".into()],
            note: "supported by the artifact".into(),
        };
        let converted = finding.to_rubric_finding(
            hkask_rubric::Authority::Deterministic,
            "ci",
            hkask_rubric::ProducedBy::Agent,
            None,
        );
        assert_eq!(converted.verdict, hkask_rubric::Verdict::Pass);
        assert_eq!(converted.evidence_refs, vec!["e1".to_string()]);
        assert_eq!(converted.assessor, "ci");
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalForecast {
    pub proposition: String,
    pub probability: f64,
    pub horizon: DateTime<Utc>,
    pub resolution_deadline: DateTime<Utc>,
    pub execution_policy: String,
    pub resources: String,
    pub resolver: GoalForecastResolver,
    pub baseline_probability: f64,
    pub cohort: String,
    pub update_policy: ForecastUpdatePolicy,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GoalForecastResolver {
    HumanAcceptance {},
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ForecastUpdatePolicy {
    FixedAtDeclaration,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForecastStatus {
    NotDeclared,
    PendingAssessment,
    PendingOutcome,
    Unknown,
    Resolved,
    DeadlineElapsed,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalForecastScore {
    pub version: u64,
    pub outcome_event_id: String,
    pub outcome: bool,
    pub brier: f64,
    pub baseline_brier: f64,
    pub skill: Option<f64>,
    pub supersedes_version: Option<u64>,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GoalVerdictValue {
    Done,
    Continue,
    Blocked,
}
impl GoalVerdictValue {
    /// Every verdict a worker may report.
    pub const ALL: [GoalVerdictValue; 3] = [
        GoalVerdictValue::Done,
        GoalVerdictValue::Continue,
        GoalVerdictValue::Blocked,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Continue => "continue",
            Self::Blocked => "blocked",
        }
    }
}
impl std::fmt::Display for GoalVerdictValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CriterionJudgment {
    pub index: usize,
    pub passed: bool,
    pub note: String,
}
/// Task-to-goal citation. Indices and verbatim text remain valid because the
/// canonical specification is immutable and survives indexing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CriterionCitation {
    pub goal_id: GoalID,
    pub criterion_index: usize,
    pub criterion_text: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalVerdict {
    pub verdict: GoalVerdictValue,
    pub confidence: f64,
    pub criterion_results: Vec<CriterionJudgment>,
    pub reasoning: String,
    /// Optional explicit assumptions declared alongside the worker verdict
    /// (Notes on Architectural Grounding, Implication 18; fish-papers PDCA-1).
    /// Validated non-blank by `KanbanService::goal_judge`; `goal_judge` remains
    /// a read-only check (KK-17) so `Goal` and its `schema_version` are unchanged.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub declared_assumptions: Vec<String>,
}

/// The artifact-locator rejection is a display message, not a dispatch
/// surface: it is re-exported across the D8 kask_bridge seam
/// (`kask_bridge/src/goals/artifacts.rs` imports this as `local_path`),
/// where String errors are the accepted contract (check-string-errors gate
/// scope note). Alias-carried marker — a trailing marker on the `fn`
/// signature line does not survive rustfmt (the build.rs precedent).
pub type LocalArtifactPathResult = Result<std::path::PathBuf, String>; // string-error-ok

/// Parse only; safe to display before approval. Never touches the filesystem.
pub fn local_artifact_path(locator: &str) -> LocalArtifactPathResult {
    let path = if locator.starts_with("file:") {
        let url = url::Url::parse(locator).map_err(|error| format!("invalid file URI: {error}"))?;
        if !matches!(url.host_str(), None | Some("localhost")) {
            return Err("file URI must name the local host, never a remote authority".into());
        }
        if url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            return Err("file URI must not contain credentials, port, query or fragment".into());
        }
        url.to_file_path()
            .map_err(|_| "only local file URIs are supported".to_string())?
    } else {
        std::path::PathBuf::from(locator)
    };
    if !path.is_absolute() || path.to_str().is_none() {
        return Err("artifact must be an absolute UTF-8 local path or local file URI".into());
    }
    Ok(path)
}
impl Goal {
    pub fn needs_assessment(&self, now: DateTime<Utc>) -> bool {
        self.closure.is_some()
            && !self
                .assessments
                .last()
                .is_some_and(|a| matches!(a.result, Some(Ok(_))))
            && !self
                .assessment_claim
                .as_ref()
                .is_some_and(|c| c.expires_at > now)
    }
}
