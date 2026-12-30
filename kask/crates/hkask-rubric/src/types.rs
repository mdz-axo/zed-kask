//! Rubric runtime vocabulary.
//!
//! These types are the runtime subset of the `elicit-rubric` data contracts:
//! criteria and their non-substitutable authority, findings, graduated
//! execution, the non-compensatory decision, and the evidence-linked rationale.
//! They carry no storage, transport, or UI behavior.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Assessment authority. These are non-substitutable: a pinned AI judge is
/// advisory, and a named human cannot be replaced by an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Deterministic,
    PinnedAiJudge,
    NamedHuman,
}

impl Authority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deterministic => "deterministic",
            Self::PinnedAiJudge => "pinned_ai_judge",
            Self::NamedHuman => "named_human",
        }
    }
}

impl FromStr for Authority {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "deterministic" => Ok(Self::Deterministic),
            "pinned_ai_judge" => Ok(Self::PinnedAiJudge),
            "named_human" => Ok(Self::NamedHuman),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionClass {
    Gate,
    Disqualifier,
    Quality,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    Mandatory,
    Optional,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    #[default]
    Binary,
    Anchored02,
}

/// Structural reason a criterion is hard to verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifiabilityRisk {
    LongFeedbackLoop,
    GeneralizationRisk,
    OpenWorldJudgment,
    ConfoundedOutcome,
}

/// One atomic condition of satisfaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub id: String,
    pub class: CriterionClass,
    pub statement: String,
    pub authority: Authority,
    /// Quality weight; gates and disqualifiers carry zero.
    pub weight: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<QualityTier>,
    #[serde(default)]
    pub scale: Scale,
    pub evidence_rule: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub verifiability_risks: Vec<VerifiabilityRisk>,
}

/// Graduated execution stage. The stage changes who produces and confirms
/// findings; it never changes a criterion's required authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionStage {
    AutomatedAgenticVerification,
    HumanMediated,
    HumanManaged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    Automatic,
    Proposed,
    HumanConfirmed,
    HumanRecorded,
    Deferred,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assignment {
    pub criterion_id: String,
    pub authority: Authority,
    pub mode: ExecutionMode,
    pub assignee: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageTransition {
    pub from: ExecutionStage,
    pub to: ExecutionStage,
    pub reason: String,
    pub actor: String,
    pub created_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionPlan {
    pub stage: ExecutionStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
    pub assignments: Vec<Assignment>,
    #[serde(default)]
    pub transitions: Vec<StageTransition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Pass,
    Fail,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProducedBy {
    Agent,
    Human,
}

/// How a named human intervened during a human-mediated assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HumanAssistanceKind {
    ClarifiedSpec,
    RedirectedPath,
    OverrodeVerdict,
    RescuedArtifact,
}

/// Preserved error signal when a human edits, redirects, or overrides
/// an agent-proposed finding instead of silently overwriting it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JudgmentDelta {
    pub prior_verdict: Verdict,
    pub prior_note: String,
    pub assistance: HumanAssistanceKind,
    pub delta_reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub criterion_id: String,
    pub verdict: Verdict,
    pub authority: Authority,
    pub assessor: String,
    pub produced_by: ProducedBy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_by: Option<String>,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub note: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judgment_delta: Option<JudgmentDelta>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionStatus {
    ReadyForHumanReview,
    ReadyForHumanReviewWithAdvisoryFlags,
    FailedDeterministicGate,
    MandatoryQualityNotPassed,
    RequiredConditionNotEstablished,
    BlockedByUnknownDisqualifier,
    VoidedByDisqualifier,
    BelowRubricThreshold,
    ScoreThresholdNotEstablished,
    InvalidFindings,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionReceipt {
    pub status: DecisionStatus,
    pub blocks_acceptance: bool,
    pub human_closure_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CriterionRationale {
    pub criterion_id: String,
    pub verdict: Verdict,
    pub authority: Authority,
    pub assessor: String,
    #[serde(default)]
    pub evidence_refs: Vec<String>,
    pub explanation: String,
    #[serde(default)]
    pub revision_guidance: String,
    #[serde(default)]
    pub reinforcement_guidance: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecisionRationale {
    pub criterion_rationales: Vec<CriterionRationale>,
    #[serde(default)]
    pub blocking_reasons: Vec<String>,
    #[serde(default)]
    pub revision_guidance: Vec<String>,
    #[serde(default)]
    pub future_work_guidance: Vec<String>,
    #[serde(default)]
    pub confidence_basis: String,
    #[serde(default)]
    pub residual_unknowns: Vec<String>,
    #[serde(default)]
    pub declared_assumptions: Vec<String>,
    #[serde(default)]
    pub advisory_flags: Vec<String>,
    pub dispute_path: String,
}

/// The runtime assessment record: the frozen criteria, the execution plan,
/// the findings, the decision, and the rationale. Protocol-specific envelopes
/// (WoN, goals, experiments) wrap this record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricAssessment {
    pub criteria: Vec<Criterion>,
    pub execution: ExecutionPlan,
    pub findings: Vec<Finding>,
    pub decision: DecisionReceipt,
    pub rationale: DecisionRationale,
    #[serde(default)]
    pub limitations: Vec<String>,
}

/// One row of a stage-aware execution worksheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorksheetRow {
    pub criterion: Criterion,
    pub assignment: Option<Assignment>,
    /// Present only when the stage permits the runner to see a proposed or
    /// automated finding. Human-managed worksheets always leave this empty.
    pub finding: Option<Finding>,
    pub prompt: String,
}

/// A stage-aware worksheet for running a rubric.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Worksheet {
    pub stage: ExecutionStage,
    pub reviewer: Option<String>,
    pub instructions: String,
    pub rows: Vec<WorksheetRow>,
}
