//! WoN domain records.
//!
//! These types are the protocol's public vocabulary. They deliberately carry
//! no signing, transport, or storage behavior: the codec and validation modules
//! own those concerns, and adapters outside this crate bind them to Nostr,
//! rubric runtimes, and delivery surfaces.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub use hkask_rubric::{
    Assignment, Authority, Criterion, CriterionClass, CriterionRationale, DecisionRationale,
    DecisionReceipt, DecisionStatus, ExecutionMode, ExecutionPlan, ExecutionStage, Finding,
    ProducedBy, QualityTier, RubricAssessment, Scale, StageTransition, Verdict, Worksheet,
    WorksheetRow,
};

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

impl ConditionOfWorkAssessment {
    /// Project this assessment into the stage-aware execution worksheet.
    pub fn worksheet(&self) -> Worksheet {
        Worksheet::from_assessment(&RubricAssessment {
            criteria: self.criteria.clone(),
            execution: self.execution.clone(),
            findings: self.findings.clone(),
            decision: self.decision.clone(),
            rationale: self.rationale.clone(),
            limitations: self.limitations.clone(),
        })
    }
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
