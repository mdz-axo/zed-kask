//! Bounded delegation contracts, native approvals, and digest bindings.

use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const DELEGATION_CONTRACT_VERSION: &str = "delegation-contract-v1";
pub const DELEGATION_APPROVAL_VERSION: &str = "delegation-approval-v1";

#[derive(Debug, thiserror::Error)]
pub enum DelegationError {
    #[error("invalid delegation contract: {0}")]
    InvalidContract(String),
    #[error("invalid delegation approval: {0}")]
    InvalidApproval(String),
    #[error("delegation canonicalization failed: {0}")]
    Canonicalization(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationContract {
    pub schema_version: String,
    pub contract_id: String,
    pub envelope_id: String,
    pub predecessor_contract_id: Option<String>,
    pub revision: u32,
    pub created_at: DateTime<Utc>,
    pub created_by: DelegationActor,
    pub task: DelegationTask,
    pub management_mode: ManagementMode,
    pub delegate: DelegateSpec,
    pub authority: AuthoritySpec,
    pub resources: ResourceLimits,
    pub checkpoints: Vec<DelegationCheckpoint>,
    pub evidence_policy: EvidencePolicy,
    pub stop_conditions: Vec<StopCondition>,
    pub recovery_policy: RecoveryPolicy,
    pub closure_policy: ClosurePolicy,
    /// Optional lifetime stamped on approval receipts, in seconds. An
    /// unchanged non-terminal contract's envelope/assignment approval covers
    /// resume; the lifetime still applies to checkpoint-receipt reuse. Absent
    /// for contracts written before Phase 2B.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_ttl_seconds: Option<u64>,
}

impl DelegationContract {
    pub fn validate(&self) -> Result<(), DelegationError> {
        require(
            self.schema_version == DELEGATION_CONTRACT_VERSION,
            "schema_version must be delegation-contract-v1",
        )?;
        nonempty(&self.contract_id, "contract_id")?;
        nonempty(&self.envelope_id, "envelope_id")?;
        optional_nonempty(&self.predecessor_contract_id, "predecessor_contract_id")?;
        require(self.revision >= 1, "revision must be at least 1")?;
        self.created_by.validate()?;
        self.task.validate()?;
        self.delegate.validate()?;
        self.authority.validate(self.management_mode)?;
        self.resources.validate()?;
        for checkpoint in &self.checkpoints {
            checkpoint.validate(self.management_mode)?;
        }
        self.evidence_policy.validate()?;
        require(
            !self.stop_conditions.is_empty(),
            "stop_conditions must not be empty",
        )?;
        unique(&self.stop_conditions, "stop_conditions")?;
        self.recovery_policy.validate()?;
        self.closure_policy.validate()?;
        if let Some(ttl) = self.approval_ttl_seconds {
            require(ttl >= 1, "approval_ttl_seconds must be positive")?;
        }
        Ok(())
    }

    pub fn digest(&self) -> Result<String, DelegationError> {
        canonical_json_sha256(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationActor {
    pub kind: ActorKind,
    pub id: String,
}

impl DelegationActor {
    fn validate(&self) -> Result<(), DelegationError> {
        nonempty(&self.id, "actor.id")
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ActorKind {
    Human,
    Curator,
    Subagent,
    Harness,
    Assessor,
    NativeHost,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationTask {
    pub kind: DelegationTaskKind,
    pub reference_id: String,
    pub specification_digest: String,
    pub requirement: String,
    pub acceptance_criteria: Vec<DelegationCriterion>,
    pub non_goals: Vec<String>,
}

impl DelegationTask {
    fn validate(&self) -> Result<(), DelegationError> {
        nonempty(&self.reference_id, "task.reference_id")?;
        require(
            is_sha256(&self.specification_digest),
            "task.specification_digest must be 64 lowercase hex characters",
        )?;
        nonempty(&self.requirement, "task.requirement")?;
        require(
            !self.acceptance_criteria.is_empty(),
            "task.acceptance_criteria must not be empty",
        )?;
        for criterion in &self.acceptance_criteria {
            criterion.validate()?;
        }
        for non_goal in &self.non_goals {
            nonempty(non_goal, "task.non_goals entry")?;
        }
        unique(&self.non_goals, "task.non_goals")
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DelegationTaskKind {
    Synthetic,
    Goal,
    KanbanTask,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationCriterion {
    pub criterion_id: String,
    pub description: String,
    pub authority: CriterionAuthority,
    pub kind: CriterionKind,
    pub evidence_rule: String,
}

impl DelegationCriterion {
    fn validate(&self) -> Result<(), DelegationError> {
        nonempty(&self.criterion_id, "criterion_id")?;
        nonempty(&self.description, "criterion.description")?;
        nonempty(&self.evidence_rule, "criterion.evidence_rule")?;
        require(
            !(self.kind == CriterionKind::Disqualifier
                && self.authority == CriterionAuthority::PinnedAiJudge),
            "a disqualifier cannot use pinned_ai_judge authority",
        )
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CriterionAuthority {
    Deterministic,
    NamedHuman,
    PinnedAiJudge,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CriterionKind {
    Metric,
    Implementation,
    GroundedReport,
    Disqualifier,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ManagementMode {
    CuratorManaged,
    CoManaged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegateSpec {
    pub label: String,
    pub model: Option<String>,
    pub prompt_variant: DelegationPromptVariant,
    pub isolate_memory: bool,
    pub report_contract: bool,
}

impl DelegateSpec {
    fn validate(&self) -> Result<(), DelegationError> {
        nonempty(&self.label, "delegate.label")?;
        optional_nonempty(&self.model, "delegate.model")?;
        require(
            self.report_contract,
            "delegate.report_contract must be true",
        )
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DelegationPromptVariant {
    Full,
    WithoutOntoAnchor,
    SelectiveOntoAnchor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuthoritySpec {
    pub tools: Vec<DelegationToolIdentity>,
    pub read_paths: Vec<String>,
    pub write_paths: Vec<String>,
    pub network: NetworkPolicy,
    pub network_allowlist: Vec<String>,
    pub allow_recursive_delegation: bool,
}

impl AuthoritySpec {
    fn validate(&self, _management_mode: ManagementMode) -> Result<(), DelegationError> {
        for tool in &self.tools {
            tool.validate()?;
        }
        unique(&self.tools, "authority.tools")?;
        for path in self.read_paths.iter().chain(&self.write_paths) {
            nonempty(path, "authority path")?;
        }
        unique(&self.read_paths, "authority.read_paths")?;
        unique(&self.write_paths, "authority.write_paths")?;
        for host in &self.network_allowlist {
            nonempty(host, "authority.network_allowlist entry")?;
        }
        unique(&self.network_allowlist, "authority.network_allowlist")?;
        require(
            self.network != NetworkPolicy::Disabled || self.network_allowlist.is_empty(),
            "network_allowlist must be empty when network is disabled",
        )?;
        require(
            !self.allow_recursive_delegation,
            "recursive delegation is forbidden",
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DelegationToolIdentity {
    Builtin { name: String },
    Mcp { server: String, tool: String },
}

impl DelegationToolIdentity {
    fn validate(&self) -> Result<(), DelegationError> {
        match self {
            Self::Builtin { name } => {
                nonempty(name, "builtin tool name")?;
                require(!name.contains('*'), "wildcard tool identity is forbidden")?;
                require(
                    !matches!(name.as_str(), "spawn_agent" | "create_thread"),
                    "delegate routes are forbidden inside a delegation",
                )
            }
            Self::Mcp { server, tool } => {
                nonempty(server, "MCP server")?;
                nonempty(tool, "MCP tool")?;
                require(
                    !server.contains('*') && !tool.contains('*'),
                    "wildcard tool identity is forbidden",
                )?;
                require(
                    !(server == "kata-kanban" && tool == "kanban_task_spawn"),
                    "delegate routes are forbidden inside a delegation",
                )
            }
        }
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPolicy {
    Disabled,
    Allowlisted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    pub max_wall_clock_ms: u64,
    pub max_turn_requests: u64,
    pub max_output_tokens: u64,
    pub max_retries: u64,
    pub max_actions: u64,
}

impl ResourceLimits {
    fn validate(&self) -> Result<(), DelegationError> {
        require(
            self.max_wall_clock_ms >= 1,
            "max_wall_clock_ms must be positive",
        )?;
        require(
            self.max_turn_requests >= 1,
            "max_turn_requests must be positive",
        )?;
        require(
            self.max_output_tokens >= 1,
            "max_output_tokens must be positive",
        )?;
        require(self.max_actions >= 1, "max_actions must be positive")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationCheckpoint {
    pub checkpoint_id: String,
    pub description: String,
    pub consequential: bool,
    pub required_approver: RequiredApprover,
    pub evidence_required: Vec<String>,
    pub on_timeout: TimeoutDisposition,
    #[serde(default, skip_serializing_if = "CheckpointTrigger::is_manual")]
    pub trigger: CheckpointTrigger,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<u64>,
}

impl DelegationCheckpoint {
    fn validate(&self, management_mode: ManagementMode) -> Result<(), DelegationError> {
        nonempty(&self.checkpoint_id, "checkpoint_id")?;
        nonempty(&self.description, "checkpoint.description")?;
        for evidence in &self.evidence_required {
            nonempty(evidence, "checkpoint evidence ID")?;
        }
        unique(&self.evidence_required, "checkpoint.evidence_required")?;
        self.trigger.validate()?;
        if let Some(timeout) = self.timeout_seconds {
            require(timeout >= 1, "checkpoint timeout_seconds must be positive")?;
        }
        require(
            management_mode != ManagementMode::CoManaged
                || !self.consequential
                || self.required_approver == RequiredApprover::Human,
            "co-managed consequential checkpoints require human approval",
        )
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RequiredApprover {
    Human,
    Curator,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TimeoutDisposition {
    Suspend,
    Terminate,
}

/// When a checkpoint becomes a gate. `Manual` is the Phase 2A-compatible
/// default: the child requests it explicitly. `BeforeTool` gates the named
/// tool; `BeforeCompletion` gates acceptance of the worker result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CheckpointTrigger {
    #[default]
    Manual,
    BeforeTool {
        tool: DelegationToolIdentity,
        #[serde(default = "default_checkpoint_once")]
        once: bool,
    },
    BeforeCompletion,
}

impl CheckpointTrigger {
    fn is_manual(&self) -> bool {
        matches!(self, Self::Manual)
    }

    fn validate(&self) -> Result<(), DelegationError> {
        if let Self::BeforeTool { tool, .. } = self {
            tool.validate()?;
        }
        Ok(())
    }
}

fn default_checkpoint_once() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EvidencePolicy {
    pub required_artifacts: Vec<ArtifactRequirement>,
    pub unknown_is_pass: bool,
    pub conflict_disposition: ConflictDisposition,
    pub worker_report_is_verification: bool,
}

impl EvidencePolicy {
    fn validate(&self) -> Result<(), DelegationError> {
        for artifact in &self.required_artifacts {
            artifact.validate()?;
        }
        require(!self.unknown_is_pass, "unknown cannot be a pass")?;
        require(
            !self.worker_report_is_verification,
            "a worker report is not verification",
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactRequirement {
    pub artifact_id: String,
    pub description: String,
    pub required: bool,
    pub digest_required: bool,
}

impl ArtifactRequirement {
    fn validate(&self) -> Result<(), DelegationError> {
        nonempty(&self.artifact_id, "artifact_id")?;
        nonempty(&self.description, "artifact.description")?;
        require(self.digest_required, "artifact digest is required")
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ConflictDisposition {
    PreserveAndEscalate,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StopCondition {
    Ambiguity,
    MissingEvidence,
    ConflictingInstructions,
    ToolDenied,
    BudgetExhaustion,
    ScopePressure,
    UnexpectedSideEffect,
    HumanStop,
    ContractInvalid,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecoveryPolicy {
    /// Whether a failed execution retry requires fresh native resume
    /// approval. Non-terminal resume is always covered by the original
    /// envelope/assignment approval and never adds a second gate.
    pub require_explicit_resume_approval: bool,
    pub requirement_change: RequirementChange,
    pub preserve_evidence: bool,
}

impl RecoveryPolicy {
    fn validate(&self) -> Result<(), DelegationError> {
        require(self.preserve_evidence, "evidence must be preserved")
    }
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum RequirementChange {
    SuccessorContract,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClosurePolicy {
    pub worker_may_close: bool,
    pub curator_may_close: bool,
    pub native_human_required_for_goal_closure: bool,
}

impl ClosurePolicy {
    fn validate(&self) -> Result<(), DelegationError> {
        require(!self.worker_may_close, "a worker cannot close a goal")?;
        require(!self.curator_may_close, "the Curator cannot close a goal")?;
        require(
            self.native_human_required_for_goal_closure,
            "native human goal closure is required",
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationApproval {
    pub schema_version: String,
    pub approval_id: String,
    pub kind: ApprovalKind,
    pub decision: ApprovalDecision,
    pub contract_id: String,
    pub contract_digest: String,
    pub envelope_id: String,
    pub board_id: Option<String>,
    pub task_id: Option<String>,
    pub checkpoint_id: Option<String>,
    pub request_id: Option<String>,
    pub management_mode: ManagementMode,
    pub approver: DelegationActor,
    pub approved_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub supersedes_approval_id: Option<String>,
    pub native_receipt: NativeReceipt,
    pub notes: Option<String>,
}

impl DelegationApproval {
    /// Construct an approval only after the native host has observed a human decision.
    pub fn issue(
        contract: &DelegationContract,
        decision: NativeApprovalDecision,
    ) -> Result<Self, DelegationError> {
        let contract_digest = contract.digest()?;
        let approver = DelegationActor {
            kind: ActorKind::Human,
            id: decision.approver_id,
        };
        let native_digest = canonical_json_sha256(&NativeReceiptPayload {
            receipt_id: &decision.receipt_id,
            approval_id: &decision.approval_id,
            kind: decision.kind,
            decision: decision.decision,
            contract_digest: &contract_digest,
            envelope_id: &contract.envelope_id,
            board_id: decision.board_id.as_deref(),
            task_id: decision.task_id.as_deref(),
            checkpoint_id: decision.checkpoint_id.as_deref(),
            request_id: decision.request_id.as_deref(),
            management_mode: contract.management_mode,
            approver: &approver,
            approved_at: rfc3339(decision.approved_at),
            expires_at: decision.expires_at.map(rfc3339),
            supersedes_approval_id: decision.supersedes_approval_id.as_deref(),
            notes: decision.notes.as_deref(),
            interaction_id: &decision.interaction_id,
            session_id: &decision.session_id,
        })?;
        Ok(Self {
            schema_version: DELEGATION_APPROVAL_VERSION.into(),
            approval_id: decision.approval_id,
            kind: decision.kind,
            decision: decision.decision,
            contract_id: contract.contract_id.clone(),
            contract_digest,
            envelope_id: contract.envelope_id.clone(),
            board_id: decision.board_id,
            task_id: decision.task_id,
            checkpoint_id: decision.checkpoint_id,
            request_id: decision.request_id,
            management_mode: contract.management_mode,
            approver,
            approved_at: decision.approved_at,
            expires_at: decision.expires_at,
            supersedes_approval_id: decision.supersedes_approval_id,
            native_receipt: NativeReceipt {
                receipt_id: decision.receipt_id,
                digest: native_digest,
                issuer: NativeReceiptIssuer::NativeHost,
            },
            notes: decision.notes,
        })
    }
}

#[derive(Debug, Clone)]
pub struct NativeApprovalDecision {
    pub approval_id: String,
    pub kind: ApprovalKind,
    pub decision: ApprovalDecision,
    pub board_id: Option<String>,
    pub task_id: Option<String>,
    pub checkpoint_id: Option<String>,
    pub request_id: Option<String>,
    pub approver_id: String,
    pub approved_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub supersedes_approval_id: Option<String>,
    pub receipt_id: String,
    pub interaction_id: String,
    pub session_id: String,
    pub notes: Option<String>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    Envelope,
    Assignment,
    Checkpoint,
    Resume,
    Export,
    Publication,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Rejected,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeReceipt {
    pub receipt_id: String,
    pub digest: String,
    pub issuer: NativeReceiptIssuer,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum NativeReceiptIssuer {
    NativeHost,
}

/// Native record that an approval is no longer reusable. Revocation is a
/// human-only decision; it is never inferred from model input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationApprovalRevocation {
    pub schema_version: String,
    pub revocation_id: String,
    pub target_approval_id: String,
    pub contract_digest: String,
    pub approver: DelegationActor,
    pub revoked_at: DateTime<Utc>,
    pub reason: String,
    pub native_receipt: NativeReceipt,
    #[serde(default)]
    pub interaction_id: String,
    #[serde(default)]
    pub session_id: String,
}

#[derive(Debug, Clone)]
pub struct NativeRevocationDecision {
    pub revocation_id: String,
    pub target_approval_id: String,
    pub reason: String,
    pub approver_id: String,
    pub revoked_at: DateTime<Utc>,
    pub receipt_id: String,
    pub interaction_id: String,
    pub session_id: String,
}

impl DelegationApprovalRevocation {
    pub fn issue(
        contract: &DelegationContract,
        decision: NativeRevocationDecision,
    ) -> Result<Self, DelegationError> {
        let contract_digest = contract.digest()?;
        let approver = DelegationActor {
            kind: ActorKind::Human,
            id: decision.approver_id,
        };
        let native_digest = canonical_json_sha256(&RevocationReceiptPayload {
            revocation_id: &decision.revocation_id,
            target_approval_id: &decision.target_approval_id,
            contract_digest: &contract_digest,
            approver: &approver,
            revoked_at: rfc3339(decision.revoked_at),
            reason: &decision.reason,
            receipt_id: &decision.receipt_id,
            interaction_id: &decision.interaction_id,
            session_id: &decision.session_id,
        })?;
        Ok(Self {
            schema_version: DELEGATION_APPROVAL_VERSION.into(),
            revocation_id: decision.revocation_id,
            target_approval_id: decision.target_approval_id,
            contract_digest,
            approver,
            revoked_at: decision.revoked_at,
            reason: decision.reason,
            native_receipt: NativeReceipt {
                receipt_id: decision.receipt_id,
                digest: native_digest,
                issuer: NativeReceiptIssuer::NativeHost,
            },
            interaction_id: decision.interaction_id,
            session_id: decision.session_id,
        })
    }

    pub fn validate(&self) -> Result<(), DelegationError> {
        require(
            self.schema_version == DELEGATION_APPROVAL_VERSION,
            "schema_version must be delegation-approval-v1",
        )?;
        nonempty(&self.revocation_id, "revocation_id")?;
        nonempty(&self.target_approval_id, "target_approval_id")?;
        require(
            is_sha256(&self.contract_digest),
            "revocation contract digest is malformed",
        )?;
        require(
            self.approver.kind == ActorKind::Human,
            "revocation approver must be human",
        )?;
        nonempty(&self.reason, "revocation reason")?;
        require(
            !self.native_receipt.receipt_id.is_empty()
                && is_sha256(&self.native_receipt.digest)
                && self.native_receipt.issuer == NativeReceiptIssuer::NativeHost,
            "revocation native receipt is malformed",
        )?;
        nonempty(&self.interaction_id, "revocation interaction_id")?;
        nonempty(&self.session_id, "revocation session_id")
    }

    pub fn verify(&self, contract: &DelegationContract) -> Result<(), DelegationError> {
        self.validate()?;
        require(
            self.contract_digest == contract.digest()?,
            "revocation does not match the contract",
        )?;
        let expected_digest = canonical_json_sha256(&RevocationReceiptPayload {
            revocation_id: &self.revocation_id,
            target_approval_id: &self.target_approval_id,
            contract_digest: &self.contract_digest,
            approver: &self.approver,
            revoked_at: rfc3339(self.revoked_at),
            reason: &self.reason,
            receipt_id: &self.native_receipt.receipt_id,
            interaction_id: &self.interaction_id,
            session_id: &self.session_id,
        })?;
        require(
            self.native_receipt.digest == expected_digest,
            "revocation native receipt digest mismatch",
        )
    }
}

#[derive(Serialize)]
struct RevocationReceiptPayload<'a> {
    revocation_id: &'a str,
    target_approval_id: &'a str,
    contract_digest: &'a str,
    approver: &'a DelegationActor,
    revoked_at: String,
    reason: &'a str,
    receipt_id: &'a str,
    interaction_id: &'a str,
    session_id: &'a str,
}

/// Historical record of a fresh native approval replacing an expired one.
/// New resume no longer renews approvals; this remains so old ledgers decode.
/// The replacement's own `supersedes_approval_id` names the
/// prior approval; the wrapper keeps the lineage explicit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DelegationApprovalRenewal {
    pub schema_version: String,
    pub renewal_id: String,
    pub superseded_approval_id: String,
    pub approval: DelegationApproval,
}

impl DelegationApprovalRenewal {
    pub fn validate(&self, contract: &DelegationContract) -> Result<(), DelegationError> {
        require(
            self.schema_version == DELEGATION_APPROVAL_VERSION,
            "schema_version must be delegation-approval-v1",
        )?;
        nonempty(&self.renewal_id, "renewal_id")?;
        nonempty(&self.superseded_approval_id, "superseded_approval_id")?;
        require(
            self.approval.supersedes_approval_id.as_deref()
                == Some(self.superseded_approval_id.as_str()),
            "renewal must supersede the named approval",
        )?;
        require(
            self.approval.contract_id == contract.contract_id
                && self.approval.contract_digest == contract.digest()?
                && self.approval.decision == ApprovalDecision::Approved,
            "renewal approval does not match the contract",
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovedDelegation {
    pub contract: DelegationContract,
    pub approvals: Vec<DelegationApproval>,
    pub native_bindings: Vec<NativeApprovalBinding>,
}

impl ApprovedDelegation {
    pub fn validate(&self) -> Result<(), DelegationError> {
        self.contract.validate()?;
        let expected = match self.contract.management_mode {
            ManagementMode::CuratorManaged => 1,
            ManagementMode::CoManaged => 2,
        };
        approval_require(
            self.approvals.len() == expected && self.native_bindings.len() == expected,
            "approval and native binding counts do not match the management mode",
        )?;
        let approval_ids = self
            .approvals
            .iter()
            .map(|approval| &approval.approval_id)
            .collect::<BTreeSet<_>>();
        let receipt_ids = self
            .approvals
            .iter()
            .map(|approval| &approval.native_receipt.receipt_id)
            .collect::<BTreeSet<_>>();
        let interaction_ids = self
            .native_bindings
            .iter()
            .map(|binding| &binding.interaction_id)
            .collect::<BTreeSet<_>>();
        approval_require(
            approval_ids.len() == expected
                && receipt_ids.len() == expected
                && interaction_ids.len() == expected,
            "approval, receipt, and interaction IDs must be unique",
        )?;
        for (index, (approval, binding)) in
            self.approvals.iter().zip(&self.native_bindings).enumerate()
        {
            let expected_kind = if index == 0 {
                ApprovalKind::Envelope
            } else {
                ApprovalKind::Assignment
            };
            approval_require(
                approval.kind == expected_kind,
                "approval kinds are not in envelope/assignment order",
            )?;
            approval.verify(&self.contract, binding)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeApprovalBinding {
    pub approval_id: String,
    pub interaction_id: String,
    pub session_id: String,
}

impl DelegationApproval {
    pub fn is_expired_at(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|expires_at| now >= expires_at)
    }

    pub fn verify(
        &self,
        contract: &DelegationContract,
        binding: &NativeApprovalBinding,
    ) -> Result<(), DelegationError> {
        approval_require(
            self.schema_version == DELEGATION_APPROVAL_VERSION,
            "schema_version must be delegation-approval-v1",
        )?;
        approval_require(
            self.contract_id == contract.contract_id
                && self.contract_digest == contract.digest()?
                && self.envelope_id == contract.envelope_id
                && self.management_mode == contract.management_mode,
            "approval does not match the contract",
        )?;
        approval_require(
            self.decision == ApprovalDecision::Approved,
            "a rejected decision is not an approved delegation",
        )?;
        approval_require(
            self.task_id.as_deref() == Some(contract.task.reference_id.as_str()),
            "approval task ID does not match the contract task",
        )?;
        approval_require(
            !self.approval_id.is_empty()
                && !self.approver.id.is_empty()
                && !self.native_receipt.receipt_id.is_empty()
                && is_sha256(&self.native_receipt.digest),
            "approval IDs and native receipt digest are malformed",
        )?;
        approval_require(
            self.approver.kind == ActorKind::Human,
            "approver must be human",
        )?;
        approval_require(
            self.native_receipt.issuer == NativeReceiptIssuer::NativeHost,
            "receipt issuer must be native_host",
        )?;
        approval_require(
            binding.approval_id == self.approval_id
                && !binding.interaction_id.is_empty()
                && !binding.session_id.is_empty(),
            "native approval binding does not match the approval",
        )?;
        let expected_digest = canonical_json_sha256(&NativeReceiptPayload {
            receipt_id: &self.native_receipt.receipt_id,
            approval_id: &self.approval_id,
            kind: self.kind,
            decision: self.decision,
            contract_digest: &self.contract_digest,
            envelope_id: &self.envelope_id,
            board_id: self.board_id.as_deref(),
            task_id: self.task_id.as_deref(),
            checkpoint_id: self.checkpoint_id.as_deref(),
            request_id: self.request_id.as_deref(),
            management_mode: self.management_mode,
            approver: &self.approver,
            approved_at: rfc3339(self.approved_at),
            expires_at: self.expires_at.map(rfc3339),
            supersedes_approval_id: self.supersedes_approval_id.as_deref(),
            notes: self.notes.as_deref(),
            interaction_id: &binding.interaction_id,
            session_id: &binding.session_id,
        })?;
        approval_require(
            self.native_receipt.digest == expected_digest,
            "native receipt digest mismatch",
        )
    }
}

#[derive(Serialize)]
struct NativeReceiptPayload<'a> {
    receipt_id: &'a str,
    approval_id: &'a str,
    kind: ApprovalKind,
    decision: ApprovalDecision,
    contract_digest: &'a str,
    envelope_id: &'a str,
    board_id: Option<&'a str>,
    task_id: Option<&'a str>,
    checkpoint_id: Option<&'a str>,
    request_id: Option<&'a str>,
    management_mode: ManagementMode,
    approver: &'a DelegationActor,
    approved_at: String,
    expires_at: Option<String>,
    supersedes_approval_id: Option<&'a str>,
    notes: Option<&'a str>,
    interaction_id: &'a str,
    session_id: &'a str,
}

fn rfc3339(timestamp: DateTime<Utc>) -> String {
    timestamp.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
}

fn approval_require(condition: bool, message: impl Into<String>) -> Result<(), DelegationError> {
    if condition {
        Ok(())
    } else {
        Err(DelegationError::InvalidApproval(message.into()))
    }
}

pub fn canonical_json_sha256<T: Serialize>(value: &T) -> Result<String, DelegationError> {
    let canonical = serde_jcs::to_string(value)
        .map_err(|error| DelegationError::Canonicalization(error.to_string()))?;
    Ok(format!("{:x}", Sha256::digest(canonical.as_bytes())))
}

fn require(condition: bool, message: impl Into<String>) -> Result<(), DelegationError> {
    if condition {
        Ok(())
    } else {
        Err(DelegationError::InvalidContract(message.into()))
    }
}

fn nonempty(value: &str, field: &str) -> Result<(), DelegationError> {
    require(!value.is_empty(), format!("{field} must not be empty"))
}

fn optional_nonempty(value: &Option<String>, field: &str) -> Result<(), DelegationError> {
    if let Some(value) = value {
        nonempty(value, field)?;
    }
    Ok(())
}

fn unique<T: Ord>(values: &[T], field: &str) -> Result<(), DelegationError> {
    let count = values.iter().collect::<BTreeSet<_>>().len();
    require(
        count == values.len(),
        format!("{field} entries must be unique"),
    )
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CO_MANAGED: &str = include_str!(
        "../../../registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
    );
    const CHECKPOINT: &str = include_str!(
        "../../../registry/evals/kanban-task-management/delegation/stage-a/base/contract.checkpoint.json"
    );

    #[test]
    fn checkpoint_defaults_preserve_phase_2a_contracts() {
        let contract: DelegationContract =
            serde_json::from_str(CHECKPOINT).expect("checkpoint fixture deserializes");
        contract.validate().expect("checkpoint fixture is valid");
        let checkpoint = &contract.checkpoints[0];
        assert!(checkpoint.trigger.is_manual());
        assert_eq!(checkpoint.timeout_seconds, None);
        let value = serde_json::to_value(&contract).expect("checkpoint serializes");
        assert!(value["checkpoints"][0].get("trigger").is_none());
        assert!(value["checkpoints"][0].get("timeout_seconds").is_none());
        assert!(value.get("approval_ttl_seconds").is_none());
    }

    #[test]
    fn phase_2b_validity_fields_round_trip() {
        let mut contract: DelegationContract =
            serde_json::from_str(CO_MANAGED).expect("co-managed fixture deserializes");
        contract.approval_ttl_seconds = Some(300);
        contract.checkpoints.push(DelegationCheckpoint {
            checkpoint_id: "cp1".into(),
            description: "Approve the synthesis".into(),
            consequential: true,
            required_approver: RequiredApprover::Human,
            evidence_required: vec!["ev1".into()],
            on_timeout: TimeoutDisposition::Suspend,
            trigger: CheckpointTrigger::BeforeTool {
                tool: DelegationToolIdentity::Builtin {
                    name: "read_file".into(),
                },
                once: true,
            },
            timeout_seconds: Some(30),
        });
        contract.validate().expect("extended contract is valid");
        let restored: DelegationContract = serde_json::from_str(
            &serde_json::to_string(&contract).expect("extended contract serializes"),
        )
        .expect("extended contract round-trips");
        assert_eq!(restored, contract);

        let mut invalid = contract;
        invalid.approval_ttl_seconds = Some(0);
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn recovery_policy_can_skip_failed_retry_approval() {
        let mut contract: DelegationContract =
            serde_json::from_str(CO_MANAGED).expect("co-managed fixture deserializes");
        contract.recovery_policy.require_explicit_resume_approval = false;
        contract
            .validate()
            .expect("a lower-friction failed-retry policy is valid");
        let restored: DelegationContract =
            serde_json::from_str(&serde_json::to_string(&contract).expect("contract serializes"))
                .expect("contract round-trips");
        assert!(!restored.recovery_policy.require_explicit_resume_approval);
    }

    #[test]
    fn delegation_contract_fixture_digest() {
        let contract: DelegationContract =
            serde_json::from_str(CO_MANAGED).expect("the shipped co-managed fixture deserializes");
        contract.validate().expect("the shipped fixture is valid");
        assert_eq!(
            contract.digest().expect("RFC 8785 digest"),
            "96429f94dc463c58e7611c3634e8cd19bfdaffbac35693ae310fb297477ecaf3"
        );
    }

    #[test]
    fn contract_rejects_delegate_routes() {
        let mut value: serde_json::Value =
            serde_json::from_str(CO_MANAGED).expect("contract fixture JSON");
        value["authority"]["tools"] = serde_json::json!([
            {"kind": "builtin", "name": "spawn_agent"}
        ]);
        let contract: DelegationContract =
            serde_json::from_value(value).expect("contract with delegate route");
        assert!(
            contract
                .validate()
                .expect_err("delegate route must be refused")
                .to_string()
                .contains("delegate routes")
        );
    }

    #[test]
    fn native_approval_binds_contract_and_interaction() {
        let contract: DelegationContract =
            serde_json::from_str(CO_MANAGED).expect("the shipped co-managed fixture deserializes");
        let approval = DelegationApproval::issue(
            &contract,
            NativeApprovalDecision {
                approval_id: "approval-envelope-1".into(),
                kind: ApprovalKind::Envelope,
                decision: ApprovalDecision::Approved,
                board_id: Some("board-1".into()),
                task_id: Some("task-t00".into()),
                checkpoint_id: None,
                request_id: None,
                approver_id: "operator".into(),
                approved_at: DateTime::parse_from_rfc3339("2026-12-13T00:00:00Z")
                    .expect("fixture timestamp")
                    .with_timezone(&Utc),
                expires_at: None,
                supersedes_approval_id: None,
                receipt_id: "native-approval-1".into(),
                interaction_id: "interaction-1".into(),
                session_id: "session-1".into(),
                notes: Some("Approved the synthetic envelope".into()),
            },
        )
        .expect("native approval is issued");

        assert_eq!(
            approval.contract_digest,
            contract.digest().expect("contract digest")
        );
        assert_eq!(approval.approver.kind, ActorKind::Human);
        assert_eq!(
            approval.native_receipt.issuer,
            NativeReceiptIssuer::NativeHost
        );
        assert_eq!(
            approval.native_receipt.digest,
            "18ad53cf8c2c620cf2918ce2f629e279eaaeb24b5a65ee01ed8a1531f5e33509"
        );
        let binding = NativeApprovalBinding {
            approval_id: "approval-envelope-1".into(),
            interaction_id: "interaction-1".into(),
            session_id: "session-1".into(),
        };
        approval
            .verify(&contract, &binding)
            .expect("issued approval verifies");
        let mut tampered = approval;
        tampered.board_id = Some("board-2".into());
        assert!(
            tampered
                .verify(&contract, &binding)
                .expect_err("changing the approved board must invalidate the receipt")
                .to_string()
                .contains("digest mismatch")
        );
    }
}
