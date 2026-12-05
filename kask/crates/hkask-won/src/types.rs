//! WoN domain records.
//!
//! These types are the protocol's public vocabulary. They deliberately carry
//! no signing, transport, or storage behavior: the codec and validation modules
//! own those concerns, and adapters outside this crate bind them to Nostr,
//! rubric runtimes, and delivery surfaces.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A Nostr-addressable participant. `kind` is a claim, not a proof: a Nostr
/// key proves control of that key, not whether its operator is human or machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantKind {
    Human,
    Agent,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Participant {
    /// Lowercase hex Nostr public key.
    pub pubkey: String,
    pub kind: ParticipantKind,
    /// Optional claimed controller key for an agent participant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_pubkey: Option<String>,
}

/// A reference to a signed Nostr event. `coordinate` is the NIP-01
/// `kind:pubkey:d` address for parameterized-replaceable events.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRef {
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
}

/// Immutable reference to the human-authored rubric used for an assessment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricRef {
    pub pack_id: String,
    pub version: String,
    /// SHA-256 of the canonical rubric content.
    pub digest: String,
}

/// Assessment authority. These are non-substitutable: a pinned AI judge is
/// advisory, and a named human cannot be replaced by an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Authority {
    Deterministic,
    PinnedAiJudge,
    NamedHuman,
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
}

/// The frozen standard both parties agreed to before work began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConditionsOfSatisfaction {
    pub criteria: Vec<Criterion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    /// Always true in zed-kask: a rubric outcome is evidence, not acceptance.
    pub human_closure_required: bool,
}

/// Part 1: the offer of work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkOffer {
    pub offer_id: String,
    pub requester: Participant,
    pub task: String,
    pub conditions: ConditionsOfSatisfaction,
    pub rubric: RubricRef,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactRef {
    pub uri: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
}

/// Part 2: the submission of work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSubmission {
    pub submission_id: String,
    pub offer_ref: EventRef,
    pub submitter: Participant,
    pub artifacts: Vec<ArtifactRef>,
    #[serde(default)]
    pub declared_assumptions: Vec<String>,
    pub created_at: u64,
}

impl WorkSubmission {
    /// Canonical subject digest used by the assessment. The digest covers the
    /// complete submission record, including its offer reference and artifacts.
    pub fn subject_digest(&self) -> String {
        let bytes = serde_json::to_vec(self).expect("WorkSubmission serializes");
        hex::encode(Sha256::digest(bytes))
    }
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

/// Part 3: the condition-of-work assessment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConditionOfWorkAssessment {
    pub assessment_id: String,
    /// The explicit hypothesis under test.
    pub hypothesis: String,
    pub offer_ref: EventRef,
    pub submission_ref: EventRef,
    pub submitter: Participant,
    pub subject_digest: String,
    pub rubric: RubricRef,
    /// The frozen criteria copied from the offer and applied to the submission.
    pub criteria: Vec<Criterion>,
    pub execution: ExecutionPlan,
    pub findings: Vec<Finding>,
    pub decision: DecisionReceipt,
    pub rationale: DecisionRationale,
    pub assessor: Participant,
    #[serde(default)]
    pub limitations: Vec<String>,
    pub created_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WonEventType {
    Offer,
    Submission,
    Assessment,
}

/// An unsigned WoN event ready for editor-side signing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedWonEvent {
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub event_type: WonEventType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum DecodedWonEvent {
    Offer(WorkOffer),
    Submission(WorkSubmission),
    Assessment(ConditionOfWorkAssessment),
}

/// A cryptographically verified Nostr event decoded as a WoN record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifiedWonEvent {
    pub event_id: String,
    pub author_pubkey: String,
    pub created_at: u64,
    pub event: DecodedWonEvent,
}
