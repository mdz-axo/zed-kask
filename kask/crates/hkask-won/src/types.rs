//! WoN domain records for the ratified micro-NIP.
//!
//! These types are the protocol's public vocabulary. They carry no signing,
//! transport, storage, or clock behavior: the codec and validation modules own
//! those concerns, and adapters outside this crate bind them to Nostr, Git,
//! Bitcoin, and delivery surfaces.

use serde::{Deserialize, Serialize};

pub const WON_VERSION: u8 = 1;
pub const DELIVERY_PROFILE_GIT_NOSTR_V1: &str = "git-nostr-v1";
pub const SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1: &str = "2-of-3-presigned-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryVisibility {
    Public,
    Private,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitNostrDeliveryTerms {
    /// NIP-34 addressable coordinate `30617:<owner-pubkey>:<repo-id>`.
    pub repository: String,
    /// Optional starting commit; the submitted commit must descend from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// Subdirectory that scopes the delivery within the repository.
    #[serde(default = "default_delivery_path")]
    pub path: String,
    pub visibility: DeliveryVisibility,
}

fn default_delivery_path() -> String {
    ".".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "profile")]
pub enum DeliveryTerms {
    #[serde(rename = "git-nostr-v1")]
    GitNostrV1(GitNostrDeliveryTerms),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitNostrDeliveryProof {
    /// NIP-34 addressable coordinate `30617:<owner-pubkey>:<repo-id>`.
    pub repository: String,
    /// Exact submitted commit; authoritative over replaceable state events.
    pub commit: String,
    /// Optional kind 30618 state event id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    /// Optional `git bundle` fallback with sha256 over the bundle bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<ExternalRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "profile")]
pub enum DeliveryProof {
    #[serde(rename = "git-nostr-v1")]
    GitNostrV1(GitNostrDeliveryProof),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Checkability {
    Machine,
    Attestable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Methodology {
    pub id: String,
    pub description: String,
    pub checkability: Checkability,
    pub evidence: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RubricAuthority {
    Deterministic,
    PinnedAi,
    NamedHuman,
}

impl RubricAuthority {
    pub fn to_rubric(self) -> hkask_rubric::Authority {
        match self {
            Self::Deterministic => hkask_rubric::Authority::Deterministic,
            Self::PinnedAi => hkask_rubric::Authority::PinnedAiJudge,
            Self::NamedHuman => hkask_rubric::Authority::NamedHuman,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricCriterion {
    pub id: String,
    pub criterion: String,
    pub test_method: String,
    pub threshold: String,
    pub authority: RubricAuthority,
    pub evidence: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Network {
    BitcoinMainnet,
    BitcoinTestnet,
    BitcoinRegtest,
}

impl Network {
    pub fn to_bitcoin(self) -> bitcoin::Network {
        match self {
            Self::BitcoinMainnet => bitcoin::Network::Bitcoin,
            Self::BitcoinTestnet => bitcoin::Network::Testnet,
            Self::BitcoinRegtest => bitcoin::Network::Regtest,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscrowKeys {
    pub offeror: String,
    pub submitter: String,
    pub evaluator: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettlementDescriptor {
    pub profile: String,
    pub network: Network,
    pub escrow_keys: EscrowKeys,
    pub escrow_total: u64,
    pub network_fee_cap: u64,
    pub evaluator: String,
    pub human_arbiter: String,
    pub trust: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fee {
    pub amount: u64,
    pub payee: String,
    pub payout_address: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Schedule {
    Single,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commission {
    pub amount: u64,
    pub unit: String,
    pub fee: Fee,
    pub payout_address: String,
    pub change_address: String,
    pub schedule: Schedule,
    pub expiry: u64,
    pub evaluation_deadline: u64,
    pub refund_timelock: u64,
    pub settlement: SettlementDescriptor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Condition {
    pub v: u8,
    pub relay_set: Vec<String>,
    pub delivery: DeliveryTerms,
    pub methodologies: Vec<Methodology>,
    pub rubrics: Vec<RubricCriterion>,
    pub commission: Commission,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub v: u8,
    pub summary: String,
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Countersignatures {
    pub submitter: String,
    pub evaluator: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roles {
    pub submitter: String,
    pub evaluator: String,
    pub human_arbiter: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Funding {
    pub profile: String,
    pub r#ref: String,
    pub output: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedEvents {
    pub condition: String,
    pub offer: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalRef {
    pub uri: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ciphertext {
    pub recipient: String,
    pub role: String,
    pub ciphertext: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PresignedTxSet {
    Inline {
        encoding: String,
        ciphertexts: Vec<Ciphertext>,
    },
    External(ExternalRef),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Commit {
    pub v: u8,
    pub condition_hash: String,
    pub countersignatures: Countersignatures,
    pub roles: Roles,
    pub funding: Funding,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_events: Option<PinnedEvents>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archival_bundle: Option<ExternalRef>,
    pub presigned_tx_set: PresignedTxSet,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Submission {
    pub v: u8,
    pub delivery: DeliveryProof,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Satisfied,
    Rejected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    Fail,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EvidenceKind {
    Sha256,
    GitCommit,
    GitTree,
    Nip34Event,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub kind: EvidenceKind,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RubricOutcome {
    pub id: String,
    pub outcome: Outcome,
    pub authority: RubricAuthority,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RubricResult {
    pub v: u8,
    pub verdict: Verdict,
    /// Evaluator pubkey; must equal the event signer.
    pub assessor: String,
    /// Submitter pubkey; the DM recipient for the result.
    pub submitter: String,
    pub rubrics: Vec<RubricOutcome>,
    /// The rubric runtime record: frozen criteria, execution, findings,
    /// non-compensatory decision, and evidence-linked rationale.
    pub assessment: hkask_rubric::RubricAssessment,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl RubricResult {
    /// Project the embedded assessment into the stage-aware execution
    /// worksheet. Human-managed mode hides every agent verdict.
    pub fn worksheet(&self) -> hkask_rubric::Worksheet {
        hkask_rubric::Worksheet::from_assessment(&self.assessment)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Issue {
    EvaluatorSilence,
    VerdictContest,
    RailMismatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Escalation {
    pub v: u8,
    pub issue: Issue,
    pub statement: String,
    pub evidence_refs: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventRef {
    pub event_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinate: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author_pubkey: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WonEventType {
    Condition,
    Offer,
    Commit,
    Submission,
    RubricResult,
    Escalation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedWonEvent {
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub event_type: WonEventType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WonEvent {
    Condition(Condition),
    Offer(Offer),
    Commit(Commit),
    Submission(Submission),
    RubricResult(RubricResult),
    Escalation(Escalation),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifiedWonEvent {
    pub event_id: String,
    pub author_pubkey: String,
    pub created_at: u64,
    pub event: WonEvent,
}
