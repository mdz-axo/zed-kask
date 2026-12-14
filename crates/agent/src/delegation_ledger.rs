//! Durable, queryable delegation execution and approval ledger.
//!
//! The ledger is the runtime authority for durable delegation lifecycle
//! state. Events are append-only and chained by canonical digest; executions
//! carry the idempotency key that prevents duplicate children. The chain is
//! tamper-evident, not tamper-proof against a writer with database access.

use anyhow::{Context as _, Result, anyhow};
use chrono::{DateTime, SecondsFormat, Utc};
use hkask_kata_kanban::{
    ActorKind, DelegationActor, DelegationApproval, NativeApprovalBinding, canonical_json_sha256,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlez::connection::Connection;

use crate::db::ThreadsDatabase;

pub(crate) fn delegation_execution_key(
    contract_digest: &str,
    parent_thread_id: &str,
    task_id: &str,
) -> Result<String> {
    canonical_json_sha256(&serde_json::json!({
        "contract_digest": contract_digest,
        "parent_thread_id": parent_thread_id,
        "task_id": task_id,
    }))
    .map_err(|error| anyhow!(error.to_string()))
}

pub(crate) const DELEGATION_LEDGER_SCHEMA_VERSION: &str = "delegation-ledger-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DelegationEventKind {
    EnvelopeApproved,
    AssignmentApproved,
    ApprovalRenewed,
    ApprovalRevoked,
    ContractSuperseded,
    Spawned,
    ResumeApproved,
    ResumeClaimed,
    Resumed,
    RetryStarted,
    TurnStarted,
    CheckpointRequested,
    CheckpointDecided,
    ActionDispatched,
    ActionCompleted,
    ActionInterrupted,
    ToolDenied,
    BudgetExhausted,
    ExecutionTerminated,
    LegacyImported,
    ExecutionAbandoned,
}

impl DelegationEventKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::EnvelopeApproved => "envelope_approved",
            Self::AssignmentApproved => "assignment_approved",
            Self::ApprovalRenewed => "approval_renewed",
            Self::ApprovalRevoked => "approval_revoked",
            Self::ContractSuperseded => "contract_superseded",
            Self::Spawned => "spawned",
            Self::ResumeApproved => "resume_approved",
            Self::ResumeClaimed => "resume_claimed",
            Self::Resumed => "resumed",
            Self::RetryStarted => "retry_started",
            Self::TurnStarted => "turn_started",
            Self::CheckpointRequested => "checkpoint_requested",
            Self::CheckpointDecided => "checkpoint_decided",
            Self::ActionDispatched => "action_dispatched",
            Self::ActionCompleted => "action_completed",
            Self::ActionInterrupted => "action_interrupted",
            Self::ToolDenied => "tool_denied",
            Self::BudgetExhausted => "budget_exhausted",
            Self::ExecutionTerminated => "execution_terminated",
            Self::LegacyImported => "legacy_imported",
            Self::ExecutionAbandoned => "execution_abandoned",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "envelope_approved" => Ok(Self::EnvelopeApproved),
            "assignment_approved" => Ok(Self::AssignmentApproved),
            "approval_renewed" => Ok(Self::ApprovalRenewed),
            "approval_revoked" => Ok(Self::ApprovalRevoked),
            "contract_superseded" => Ok(Self::ContractSuperseded),
            "spawned" => Ok(Self::Spawned),
            "resume_approved" => Ok(Self::ResumeApproved),
            "resume_claimed" => Ok(Self::ResumeClaimed),
            "resumed" => Ok(Self::Resumed),
            "retry_started" => Ok(Self::RetryStarted),
            "turn_started" => Ok(Self::TurnStarted),
            "checkpoint_requested" => Ok(Self::CheckpointRequested),
            "checkpoint_decided" => Ok(Self::CheckpointDecided),
            "action_dispatched" => Ok(Self::ActionDispatched),
            "action_completed" => Ok(Self::ActionCompleted),
            "action_interrupted" => Ok(Self::ActionInterrupted),
            "tool_denied" => Ok(Self::ToolDenied),
            "budget_exhausted" => Ok(Self::BudgetExhausted),
            "execution_terminated" => Ok(Self::ExecutionTerminated),
            "legacy_imported" => Ok(Self::LegacyImported),
            "execution_abandoned" => Ok(Self::ExecutionAbandoned),
            _ => Err(anyhow!("unknown delegation event kind: {value}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DelegationExecutionState {
    AwaitingApproval,
    Executing,
    CheckpointWait,
    Suspended,
    CompletedWorkerReport,
    Failed,
    Cancelled,
    BudgetExhausted,
    Blocked,
    Revoked,
    Superseded,
    Abandoned,
}

impl DelegationExecutionState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::Executing => "executing",
            Self::CheckpointWait => "checkpoint_wait",
            Self::Suspended => "suspended",
            Self::CompletedWorkerReport => "completed_worker_report",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::BudgetExhausted => "budget_exhausted",
            Self::Blocked => "blocked",
            Self::Revoked => "revoked",
            Self::Superseded => "superseded",
            Self::Abandoned => "abandoned",
        }
    }

    pub(crate) fn parse(value: &str) -> Result<Self> {
        match value {
            "awaiting_approval" => Ok(Self::AwaitingApproval),
            "executing" => Ok(Self::Executing),
            "checkpoint_wait" => Ok(Self::CheckpointWait),
            "suspended" => Ok(Self::Suspended),
            "completed_worker_report" => Ok(Self::CompletedWorkerReport),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            "budget_exhausted" => Ok(Self::BudgetExhausted),
            "blocked" => Ok(Self::Blocked),
            "revoked" => Ok(Self::Revoked),
            "superseded" => Ok(Self::Superseded),
            "abandoned" => Ok(Self::Abandoned),
            _ => Err(anyhow!("unknown delegation execution state: {value}")),
        }
    }

    pub(crate) fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::CompletedWorkerReport
                | Self::Failed
                | Self::Cancelled
                | Self::BudgetExhausted
                | Self::Revoked
                | Self::Superseded
                | Self::Abandoned
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DelegationExecution {
    pub(crate) execution_key: String,
    pub(crate) contract_id: String,
    pub(crate) contract_digest: String,
    #[serde(default)]
    pub(crate) contract_revision: u32,
    pub(crate) parent_thread_id: String,
    pub(crate) child_thread_id: Option<String>,
    pub(crate) task_id: String,
    pub(crate) goal_id: Option<String>,
    pub(crate) state: DelegationExecutionState,
    pub(crate) run_index: u64,
    pub(crate) run_started_at: Option<DateTime<Utc>>,
    pub(crate) baseline_output_tokens: u64,
    pub(crate) actions: u64,
    pub(crate) turn_requests: u64,
    pub(crate) retries: u64,
    /// Cumulative output tokens observed across all runs, including resumes.
    #[serde(default)]
    pub(crate) output_tokens: u64,
    /// Checkpoint decisions are part of the execution record so a restart
    /// cannot replay a checkpoint that was already decided.
    #[serde(default)]
    pub(crate) checkpoint_receipts: Vec<DelegationCheckpointReceipt>,
    /// The checkpoint currently awaiting a native decision, if any.
    #[serde(default)]
    pub(crate) pending_checkpoint_id: Option<String>,
    pub(crate) original_input_json: String,
    pub(crate) terminal_receipt_json: Option<String>,
    pub(crate) approved_delegation_json: Option<String>,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DelegationCheckpointReceipt {
    pub(crate) checkpoint_id: String,
    pub(crate) request_id: String,
    pub(crate) decision: String,
    pub(crate) approval_id: Option<String>,
    pub(crate) native_binding: Option<NativeApprovalBinding>,
    pub(crate) decided_at: DateTime<Utc>,
    pub(crate) expires_at: Option<DateTime<Utc>>,
}

impl DelegationExecution {
    pub(crate) fn new(
        execution_key: String,
        contract_id: String,
        contract_digest: String,
        contract_revision: u32,
        parent_thread_id: String,
        task_id: String,
        goal_id: Option<String>,
        original_input_json: String,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            execution_key,
            contract_id,
            contract_digest,
            contract_revision,
            parent_thread_id,
            child_thread_id: None,
            task_id,
            goal_id,
            state: DelegationExecutionState::AwaitingApproval,
            run_index: 0,
            run_started_at: None,
            baseline_output_tokens: 0,
            actions: 0,
            turn_requests: 0,
            retries: 0,
            output_tokens: 0,
            checkpoint_receipts: Vec::new(),
            pending_checkpoint_id: None,
            original_input_json,
            terminal_receipt_json: None,
            approved_delegation_json: None,
            created_at: now,
            updated_at: now,
        }
    }

    pub(crate) fn attach_child(&mut self, child_thread_id: String, now: DateTime<Utc>) {
        self.child_thread_id = Some(child_thread_id);
        self.state = DelegationExecutionState::Executing;
        self.run_started_at = Some(now);
        self.updated_at = now;
    }

    pub(crate) fn finish(
        &mut self,
        state: DelegationExecutionState,
        receipt_json: String,
        now: DateTime<Utc>,
    ) {
        self.state = state;
        self.terminal_receipt_json = Some(receipt_json);
        self.updated_at = now;
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DelegationLedgerEvent {
    pub(crate) schema_version: String,
    pub(crate) event_id: String,
    pub(crate) sequence: u64,
    pub(crate) recorded_at: DateTime<Utc>,
    pub(crate) actor: DelegationActor,
    pub(crate) kind: DelegationEventKind,
    pub(crate) payload: Value,
    pub(crate) approval_id: Option<String>,
    pub(crate) checkpoint_id: Option<String>,
    pub(crate) request_id: Option<String>,
    pub(crate) prev_event_digest: Option<String>,
    pub(crate) event_digest: String,
}

impl DelegationLedgerEvent {
    pub(crate) fn new(
        event_id: String,
        recorded_at: DateTime<Utc>,
        actor: DelegationActor,
        kind: DelegationEventKind,
        payload: Value,
        approval_id: Option<String>,
        checkpoint_id: Option<String>,
        request_id: Option<String>,
    ) -> Self {
        Self {
            schema_version: DELEGATION_LEDGER_SCHEMA_VERSION.into(),
            event_id,
            sequence: 0,
            recorded_at,
            actor,
            kind,
            payload,
            approval_id,
            checkpoint_id,
            request_id,
            prev_event_digest: None,
            event_digest: String::new(),
        }
    }

    fn compute_digest(&self) -> Result<String> {
        canonical_json_sha256(&LedgerDigestPayload {
            schema_version: &self.schema_version,
            event_id: &self.event_id,
            sequence: self.sequence,
            recorded_at: ledger_timestamp(self.recorded_at),
            actor: &self.actor,
            kind: self.kind,
            payload: &self.payload,
            approval_id: self.approval_id.as_deref(),
            checkpoint_id: self.checkpoint_id.as_deref(),
            request_id: self.request_id.as_deref(),
            prev_event_digest: self.prev_event_digest.as_deref(),
        })
        .map_err(|error| anyhow!(error.to_string()))
    }

    pub(crate) fn verify(&self) -> Result<()> {
        if self.schema_version != DELEGATION_LEDGER_SCHEMA_VERSION {
            return Err(anyhow!("unsupported delegation ledger event version"));
        }
        let expected = self.compute_digest()?;
        if self.event_digest != expected {
            return Err(anyhow!(
                "delegation ledger event {} digest mismatch",
                self.event_id
            ));
        }
        Ok(())
    }

    fn contract_digest(&self) -> Result<String> {
        self.payload
            .get("contract_digest")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("delegation ledger event payload is missing contract_digest"))
    }
}

#[derive(Serialize)]
struct LedgerDigestPayload<'a> {
    schema_version: &'a str,
    event_id: &'a str,
    sequence: u64,
    recorded_at: String,
    actor: &'a DelegationActor,
    kind: DelegationEventKind,
    payload: &'a Value,
    approval_id: Option<&'a str>,
    checkpoint_id: Option<&'a str>,
    request_id: Option<&'a str>,
    prev_event_digest: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DelegationActionRecord {
    pub(crate) execution_key: String,
    pub(crate) action_id: String,
    pub(crate) run_index: u64,
    pub(crate) tool_name: String,
    pub(crate) tool_use_id: String,
    pub(crate) state: String,
    pub(crate) result_json: Option<String>,
    pub(crate) created_at: DateTime<Utc>,
    pub(crate) updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DelegationActionReservation {
    Reserved {
        execution: DelegationExecution,
    },
    Duplicate {
        action: DelegationActionRecord,
    },
    Refused {
        state: DelegationExecutionState,
        reason: String,
    },
    BudgetExhausted {
        execution: DelegationExecution,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DelegationTurnStart {
    Started {
        execution: DelegationExecution,
    },
    BudgetExhausted {
        execution: DelegationExecution,
        reason: String,
    },
    Inactive {
        state: DelegationExecutionState,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DelegationResumeClaim {
    Claimed {
        execution: DelegationExecution,
    },
    Refused {
        state: DelegationExecutionState,
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DelegationLedgerReplay {
    pub(crate) state: DelegationExecutionState,
    pub(crate) events: Vec<DelegationLedgerEvent>,
    pub(crate) last_event_digest: Option<String>,
}

pub(crate) fn replay_ledger(events: Vec<DelegationLedgerEvent>) -> Result<DelegationLedgerReplay> {
    let mut state = DelegationExecutionState::AwaitingApproval;
    let mut previous: Option<&DelegationLedgerEvent> = None;
    for event in &events {
        event.verify()?;
        if event.sequence != previous.map_or(0, |prior| prior.sequence + 1) {
            return Err(anyhow!(
                "delegation ledger sequence gap at event {}",
                event.event_id
            ));
        }
        if event.prev_event_digest.as_deref() != previous.map(|prior| prior.event_digest.as_str()) {
            return Err(anyhow!(
                "delegation ledger chain break at event {}",
                event.event_id
            ));
        }
        state = replay_transition(state, event)?;
        previous = Some(event);
    }
    Ok(DelegationLedgerReplay {
        state,
        last_event_digest: previous.map(|event| event.event_digest.clone()),
        events,
    })
}

fn replay_transition(
    current: DelegationExecutionState,
    event: &DelegationLedgerEvent,
) -> Result<DelegationExecutionState> {
    if current.is_terminal()
        && !matches!(
            event.kind,
            DelegationEventKind::ContractSuperseded | DelegationEventKind::ApprovalRevoked
        )
    {
        // A failed execution may be retried exactly through a fresh native
        // resume approval. Every other terminal state requires a successor.
        let failed_retry = current == DelegationExecutionState::Failed
            && matches!(
                event.kind,
                DelegationEventKind::ResumeApproved
                    | DelegationEventKind::ResumeClaimed
                    | DelegationEventKind::RetryStarted
                    | DelegationEventKind::Resumed
            );
        if !failed_retry {
            return Err(anyhow!(
                "delegation ledger event {} appears after a terminal state",
                event.event_id
            ));
        }
    }
    Ok(match event.kind {
        DelegationEventKind::EnvelopeApproved
        | DelegationEventKind::AssignmentApproved
        | DelegationEventKind::ApprovalRenewed
        | DelegationEventKind::TurnStarted
        | DelegationEventKind::ActionDispatched
        | DelegationEventKind::ActionCompleted
        | DelegationEventKind::ActionInterrupted
        | DelegationEventKind::ToolDenied => current,
        DelegationEventKind::Spawned | DelegationEventKind::Resumed => {
            DelegationExecutionState::Executing
        }
        DelegationEventKind::ResumeClaimed | DelegationEventKind::RetryStarted => match current {
            DelegationExecutionState::Executing
            | DelegationExecutionState::Suspended
            | DelegationExecutionState::CheckpointWait => DelegationExecutionState::Executing,
            _ => {
                return Err(anyhow!(
                    "resume claim event {} requires a prior resume approval",
                    event.event_id
                ));
            }
        },
        DelegationEventKind::ResumeApproved | DelegationEventKind::LegacyImported => {
            DelegationExecutionState::Suspended
        }
        DelegationEventKind::CheckpointRequested => DelegationExecutionState::CheckpointWait,
        DelegationEventKind::CheckpointDecided => {
            match event.payload.get("decision").and_then(Value::as_str) {
                Some("approved") => DelegationExecutionState::Executing,
                Some("rejected") => DelegationExecutionState::Cancelled,
                Some("suspended") => DelegationExecutionState::Suspended,
                _ => {
                    return Err(anyhow!(
                        "checkpoint decision event {} has no decision",
                        event.event_id
                    ));
                }
            }
        }
        DelegationEventKind::BudgetExhausted => DelegationExecutionState::BudgetExhausted,
        DelegationEventKind::ExecutionTerminated => {
            match event.payload.get("terminal_state").and_then(Value::as_str) {
                Some("completed_worker_report") => DelegationExecutionState::CompletedWorkerReport,
                Some("failed") => DelegationExecutionState::Failed,
                Some("cancelled") => DelegationExecutionState::Cancelled,
                Some("budget_exhausted") => DelegationExecutionState::BudgetExhausted,
                Some("blocked") => DelegationExecutionState::Blocked,
                _ => {
                    return Err(anyhow!(
                        "execution_terminated event {} has an invalid terminal_state",
                        event.event_id
                    ));
                }
            }
        }
        DelegationEventKind::ApprovalRevoked => DelegationExecutionState::Revoked,
        DelegationEventKind::ContractSuperseded => DelegationExecutionState::Superseded,
        DelegationEventKind::ExecutionAbandoned => DelegationExecutionState::Abandoned,
    })
}

fn ledger_timestamp(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

fn parse_ledger_timestamp(value: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(value)?.with_timezone(&Utc))
}

impl ThreadsDatabase {
    pub(crate) fn insert_delegation_execution(
        &self,
        execution: DelegationExecution,
    ) -> gpui::Task<Result<()>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let data_json = serde_json::to_string(&execution)?;
            let mut insert = connection.exec_bound::<(
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                String,
                String,
                String,
            )>(indoc::indoc! {
                "INSERT INTO delegation_executions (
                    execution_key, contract_id, contract_digest, parent_thread_id,
                    child_thread_id, task_id, state, created_at, updated_at, data_json
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
            })?;
            insert((
                execution.execution_key.clone(),
                execution.contract_id.clone(),
                execution.contract_digest.clone(),
                execution.parent_thread_id.clone(),
                execution.child_thread_id.clone(),
                execution.task_id.clone(),
                execution.state.as_str().to_string(),
                ledger_timestamp(execution.created_at),
                ledger_timestamp(execution.updated_at),
                data_json,
            ))?;
            Ok(())
        })
    }

    pub(crate) fn delegation_execution_by_contract_id(
        &self,
        contract_id: String,
        parent_thread_id: String,
        task_id: String,
    ) -> gpui::Task<Result<Option<DelegationExecution>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<(String, String, String), (
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                String,
                String,
                String,
            )>(
                "SELECT execution_key, contract_id, contract_digest, parent_thread_id,
                            child_thread_id, task_id, state, created_at, updated_at, data_json
                     FROM delegation_executions
                     WHERE contract_id = ?1 AND parent_thread_id = ?2 AND task_id = ?3
                     ORDER BY updated_at DESC LIMIT 1",
            )?;
            select((contract_id, parent_thread_id, task_id))?
                .into_iter()
                .next()
                .map(execution_from_row)
                .transpose()
        })
    }

    pub(crate) fn delegation_execution(
        &self,
        execution_key: String,
    ) -> gpui::Task<Result<Option<DelegationExecution>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<String, (
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                String,
                String,
                String,
            )>(
                "SELECT execution_key, contract_id, contract_digest, parent_thread_id,
                        child_thread_id, task_id, state, created_at, updated_at, data_json
                 FROM delegation_executions WHERE execution_key = ?1",
            )?;
            select(execution_key)?
                .into_iter()
                .next()
                .map(execution_from_row)
                .transpose()
        })
    }

    /// Query by child thread — the durable ledger's read surface. No production
    /// caller yet; retained so the delegation audit/resume paths can read the
    /// ledger by child without re-deriving the row mapping (dead in non-test
    /// builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_execution_by_child(
        &self,
        child_thread_id: String,
    ) -> gpui::Task<Result<Option<DelegationExecution>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<String, (
                String,
                String,
                String,
                String,
                Option<String>,
                String,
                String,
                String,
                String,
                String,
            )>(
                "SELECT execution_key, contract_id, contract_digest, parent_thread_id,
                        child_thread_id, task_id, state, created_at, updated_at, data_json
                 FROM delegation_executions WHERE child_thread_id = ?1",
            )?;
            select(child_thread_id)?
                .into_iter()
                .next()
                .map(execution_from_row)
                .transpose()
        })
    }

    pub(crate) fn update_delegation_execution(
        &self,
        execution: DelegationExecution,
    ) -> gpui::Task<Result<()>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            Self::update_execution_on_connection(&connection, &execution)
        })
    }

    pub(crate) fn update_delegation_execution_with_event(
        &self,
        execution: DelegationExecution,
        event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<()>> {
        self.apply_execution_event(execution, event)
    }

    pub(crate) fn record_delegation_spawn(
        &self,
        execution: DelegationExecution,
        event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<()>> {
        self.apply_execution_event(execution, event)
    }

    pub(crate) fn finish_delegation_execution(
        &self,
        execution: DelegationExecution,
        event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<()>> {
        self.apply_execution_event(execution, event)
    }

    fn apply_execution_event(
        &self,
        execution: DelegationExecution,
        event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<()>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            Self::in_transaction(&connection, "apply delegation execution event", || {
                Self::update_execution_on_connection(&connection, &execution)?;
                Self::insert_delegation_event(&connection, event.clone())?;
                Ok(())
            })
        })
    }

    fn update_execution_on_connection(
        connection: &Connection,
        execution: &DelegationExecution,
    ) -> Result<()> {
        let data_json = serde_json::to_string(execution)?;
        let mut update = connection
            .exec_bound::<(String, String, Option<String>, String, String)>(
                "UPDATE delegation_executions
             SET state = ?2, child_thread_id = ?3, updated_at = ?4, data_json = ?5
             WHERE execution_key = ?1",
            )?;
        update((
            execution.execution_key.clone(),
            execution.state.as_str().to_string(),
            execution.child_thread_id.clone(),
            ledger_timestamp(execution.updated_at),
            data_json,
        ))?;
        Ok(())
    }

    pub(crate) fn delete_delegation_execution(
        &self,
        execution_key: String,
    ) -> gpui::Task<Result<()>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut delete = connection.exec_bound::<String>(
                "DELETE FROM delegation_executions WHERE execution_key = ?1",
            )?;
            delete(execution_key)?;
            Ok(())
        })
    }

    pub(crate) fn append_delegation_event(
        &self,
        event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<DelegationLedgerEvent>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut stored = None;
            Self::in_transaction(&connection, "append delegation event", || {
                stored = Some(Self::insert_delegation_event(&connection, event.clone())?);
                Ok(())
            })?;
            stored.ok_or_else(|| anyhow!("delegation event was not stored"))
        })
    }

    pub(crate) fn append_delegation_approvals(
        &self,
        execution_key: String,
        contract_digest: String,
        approvals: Vec<DelegationApproval>,
        bindings: Vec<NativeApprovalBinding>,
        actor: DelegationActor,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<Vec<DelegationLedgerEvent>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut events = Vec::new();
            Self::in_transaction(&connection, "append delegation approvals", || {
                if approvals.len() != bindings.len() {
                    return Err(anyhow!("approval and binding counts differ"));
                }
                for (approval, binding) in approvals.iter().zip(&bindings) {
                    if approval.contract_digest != contract_digest {
                        return Err(anyhow!("approval contract digest does not match ledger"));
                    }
                    let kind = match approval.kind {
                        hkask_kata_kanban::ApprovalKind::Envelope => {
                            DelegationEventKind::EnvelopeApproved
                        }
                        hkask_kata_kanban::ApprovalKind::Assignment => {
                            DelegationEventKind::AssignmentApproved
                        }
                        other => {
                            return Err(anyhow!(
                                "approval kind {other:?} is not an envelope/assignment event"
                            ));
                        }
                    };
                    let payload = serde_json::json!({
                        "execution_key": execution_key,
                        "contract_digest": approval.contract_digest,
                        "approval": approval,
                        "native_binding": binding,
                    });
                    let event = DelegationLedgerEvent::new(
                        format!(
                            "ledger:{}:{}:{}",
                            approval.contract_digest,
                            kind.as_str(),
                            approval.approval_id
                        ),
                        now,
                        actor.clone(),
                        kind,
                        payload,
                        Some(approval.approval_id.clone()),
                        approval.checkpoint_id.clone(),
                        approval.request_id.clone(),
                    );
                    events.push(Self::insert_delegation_event(&connection, event)?);
                }
                Ok(())
            })?;
            replay_ledger(events.clone())?;
            Ok(events)
        })
    }

    pub(crate) fn reserve_delegation_action(
        &self,
        action: DelegationActionRecord,
        dispatch_event: DelegationLedgerEvent,
        max_actions: u64,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<DelegationActionReservation>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut outcome = None;
            Self::in_transaction(&connection, "reserve delegation action", || {
                if let Some(existing) = read_action_on_connection(
                    &connection,
                    &action.execution_key,
                    &action.action_id,
                )? {
                    outcome = Some(DelegationActionReservation::Duplicate { action: existing });
                    return Ok(());
                }
                let mut execution =
                    read_execution_on_connection(&connection, &action.execution_key)?
                        .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution.state != DelegationExecutionState::Executing {
                    outcome = Some(DelegationActionReservation::Refused {
                        state: execution.state,
                        reason: format!(
                            "durable delegation is {}; no tool was run",
                            execution.state.as_str()
                        ),
                    });
                    return Ok(());
                }
                if execution.actions >= max_actions {
                    let reason = format!(
                        "action budget exhausted ({} of {max_actions}); no tool was run",
                        execution.actions
                    );
                    execution.state = DelegationExecutionState::BudgetExhausted;
                    execution.terminal_receipt_json = Some(reason.clone());
                    execution.updated_at = now;
                    Self::update_execution_on_connection(&connection, &execution)?;
                    let mut budget_event = dispatch_event.clone();
                    budget_event.event_id = format!(
                        "ledger:{}:action_budget:{}",
                        execution.contract_digest, execution.actions
                    );
                    budget_event.kind = DelegationEventKind::BudgetExhausted;
                    budget_event.payload = serde_json::json!({
                        "execution_key": execution.execution_key,
                        "contract_digest": execution.contract_digest,
                        "reason": reason,
                        "actions": execution.actions,
                        "max_actions": max_actions,
                    });
                    Self::insert_delegation_event(&connection, budget_event)?;
                    outcome =
                        Some(DelegationActionReservation::BudgetExhausted { execution, reason });
                    return Ok(());
                }

                execution.actions += 1;
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                insert_action_on_connection(&connection, &action)?;
                Self::insert_delegation_event(&connection, dispatch_event)?;
                outcome = Some(DelegationActionReservation::Reserved { execution });
                Ok(())
            })?;
            outcome.ok_or_else(|| anyhow!("delegation action reservation produced no outcome"))
        })
    }

    pub(crate) fn complete_delegation_action(
        &self,
        action: DelegationActionRecord,
        completion_event: DelegationLedgerEvent,
    ) -> gpui::Task<Result<()>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            Self::in_transaction(&connection, "complete delegation action", || {
                update_action_on_connection(&connection, &action)?;
                Self::insert_delegation_event(&connection, completion_event)?;
                Ok(())
            })
        })
    }

    /// Action-dispatch audit read; exercised by the ledger round-trip test below,
    /// not yet by a production consumer (dead in non-test builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_actions(
        &self,
        execution_key: String,
    ) -> gpui::Task<Result<Vec<DelegationActionRecord>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            read_actions_on_connection(&connection, &execution_key)
        })
    }

    pub(crate) fn begin_delegation_turn(
        &self,
        execution_key: String,
        max_turn_requests: u64,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<DelegationTurnStart>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut outcome = None;
            Self::in_transaction(&connection, "begin delegation turn", || {
                let mut execution = read_execution_on_connection(&connection, &execution_key)?
                    .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution.state != DelegationExecutionState::Executing {
                    outcome = Some(DelegationTurnStart::Inactive {
                        state: execution.state,
                        reason: format!(
                            "durable delegation is {}; no turn was started",
                            execution.state.as_str()
                        ),
                    });
                    return Ok(());
                }
                if execution.turn_requests >= max_turn_requests {
                    let reason = format!(
                        "turn budget exhausted ({} of {max_turn_requests})",
                        execution.turn_requests
                    );
                    execution.state = DelegationExecutionState::BudgetExhausted;
                    execution.terminal_receipt_json = Some(reason.clone());
                    execution.updated_at = now;
                    Self::update_execution_on_connection(&connection, &execution)?;
                    let event = DelegationLedgerEvent::new(
                        format!(
                            "ledger:{}:turn_budget:{}",
                            execution.contract_digest, execution.turn_requests
                        ),
                        now,
                        DelegationActor {
                            kind: ActorKind::NativeHost,
                            id: "delegation-runtime".into(),
                        },
                        DelegationEventKind::BudgetExhausted,
                        serde_json::json!({
                            "execution_key": execution.execution_key,
                            "contract_digest": execution.contract_digest,
                            "reason": reason,
                            "turn_requests": execution.turn_requests,
                            "max_turn_requests": max_turn_requests,
                        }),
                        None,
                        None,
                        None,
                    );
                    Self::insert_delegation_event(&connection, event)?;
                    outcome = Some(DelegationTurnStart::BudgetExhausted { execution, reason });
                    return Ok(());
                }
                execution.turn_requests += 1;
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                let event = DelegationLedgerEvent::new(
                    format!(
                        "ledger:{}:turn:{}:{}",
                        execution.contract_digest, execution.run_index, execution.turn_requests
                    ),
                    now,
                    DelegationActor {
                        kind: ActorKind::NativeHost,
                        id: "delegation-runtime".into(),
                    },
                    DelegationEventKind::TurnStarted,
                    serde_json::json!({
                        "execution_key": execution.execution_key,
                        "contract_digest": execution.contract_digest,
                        "run_index": execution.run_index,
                        "turn_requests": execution.turn_requests,
                    }),
                    None,
                    None,
                    None,
                );
                Self::insert_delegation_event(&connection, event)?;
                outcome = Some(DelegationTurnStart::Started { execution });
                Ok(())
            })?;
            outcome.ok_or_else(|| anyhow!("delegation turn produced no outcome"))
        })
    }

    pub(crate) fn mark_delegation_budget_exhausted(
        &self,
        execution_key: String,
        reason: String,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<Option<DelegationExecution>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut result = None;
            Self::in_transaction(&connection, "mark delegation budget exhausted", || {
                let mut execution = read_execution_on_connection(&connection, &execution_key)?
                    .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution.state.is_terminal() {
                    result = Some(execution);
                    return Ok(());
                }
                execution.state = DelegationExecutionState::BudgetExhausted;
                execution.terminal_receipt_json = Some(reason.clone());
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                let event = DelegationLedgerEvent::new(
                    format!(
                        "ledger:{}:budget_exhausted:{}",
                        execution.contract_digest, execution.run_index
                    ),
                    now,
                    DelegationActor {
                        kind: ActorKind::NativeHost,
                        id: "delegation-runtime".into(),
                    },
                    DelegationEventKind::BudgetExhausted,
                    serde_json::json!({
                        "execution_key": execution.execution_key,
                        "contract_digest": execution.contract_digest,
                        "reason": reason,
                    }),
                    None,
                    None,
                    None,
                );
                Self::insert_delegation_event(&connection, event)?;
                result = Some(execution);
                Ok(())
            })?;
            Ok(result)
        })
    }

    pub(crate) fn claim_delegation_resume(
        &self,
        execution_key: String,
        expected_run_index: u64,
        max_retries: u64,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<DelegationResumeClaim>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut outcome = None;
            Self::in_transaction(&connection, "claim delegation resume", || {
                let mut execution = read_execution_on_connection(&connection, &execution_key)?
                    .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution.run_index != expected_run_index {
                    outcome = Some(DelegationResumeClaim::Refused {
                        state: execution.state,
                        reason: "a concurrent resume already advanced this execution".into(),
                    });
                    return Ok(());
                }
                let from_state = execution.state;
                let retrying = from_state == DelegationExecutionState::Failed;
                let resumable = matches!(
                    from_state,
                    DelegationExecutionState::Executing
                        | DelegationExecutionState::Suspended
                        | DelegationExecutionState::CheckpointWait
                ) || (retrying && execution.retries < max_retries);
                if !resumable {
                    if retrying {
                        let reason = format!(
                            "retry budget exhausted ({} of {max_retries})",
                            execution.retries
                        );
                        execution.state = DelegationExecutionState::BudgetExhausted;
                        execution.terminal_receipt_json = Some(reason.clone());
                        execution.updated_at = now;
                        Self::update_execution_on_connection(&connection, &execution)?;
                        let event = DelegationLedgerEvent::new(
                            format!(
                                "ledger:{}:retry_budget:{}",
                                execution.contract_digest, execution.retries
                            ),
                            now,
                            DelegationActor {
                                kind: ActorKind::NativeHost,
                                id: "delegation-runtime".into(),
                            },
                            DelegationEventKind::BudgetExhausted,
                            serde_json::json!({
                                "execution_key": execution.execution_key,
                                "contract_digest": execution.contract_digest,
                                "reason": reason,
                                "retries": execution.retries,
                                "max_retries": max_retries,
                            }),
                            None,
                            None,
                            None,
                        );
                        Self::insert_delegation_event(&connection, event)?;
                        outcome = Some(DelegationResumeClaim::Refused {
                            state: DelegationExecutionState::BudgetExhausted,
                            reason,
                        });
                    } else {
                        outcome = Some(DelegationResumeClaim::Refused {
                            state: from_state,
                            reason: format!(
                                "durable execution is {}; resume is not permitted",
                                from_state.as_str()
                            ),
                        });
                    }
                    return Ok(());
                }

                execution.state = DelegationExecutionState::Executing;
                execution.run_index += 1;
                if retrying {
                    execution.retries += 1;
                }
                execution.run_started_at = Some(now);
                execution.terminal_receipt_json = None;
                execution.pending_checkpoint_id = None;
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                let kind = if retrying {
                    DelegationEventKind::RetryStarted
                } else {
                    DelegationEventKind::ResumeClaimed
                };
                let event = DelegationLedgerEvent::new(
                    format!(
                        "ledger:{}:{}:{}",
                        execution.contract_digest,
                        kind.as_str(),
                        execution.run_index
                    ),
                    now,
                    DelegationActor {
                        kind: ActorKind::NativeHost,
                        id: "delegation-runtime".into(),
                    },
                    kind,
                    serde_json::json!({
                        "execution_key": execution.execution_key,
                        "contract_digest": execution.contract_digest,
                        "from_state": from_state.as_str(),
                        "run_index": execution.run_index,
                        "retrying": retrying,
                    }),
                    None,
                    None,
                    None,
                );
                Self::insert_delegation_event(&connection, event)?;
                outcome = Some(DelegationResumeClaim::Claimed { execution });
                Ok(())
            })?;
            outcome.ok_or_else(|| anyhow!("delegation resume claim produced no outcome"))
        })
    }

    pub(crate) fn begin_delegation_checkpoint(
        &self,
        execution_key: String,
        checkpoint_id: String,
        request_id: String,
        requested_event: DelegationLedgerEvent,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<DelegationExecution>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut result = None;
            Self::in_transaction(&connection, "begin delegation checkpoint", || {
                let mut execution = read_execution_on_connection(&connection, &execution_key)?
                    .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution
                    .checkpoint_receipts
                    .iter()
                    .any(|receipt| receipt.request_id == request_id)
                {
                    result = Some(execution);
                    return Ok(());
                }
                if execution.state.is_terminal()
                    || execution.state == DelegationExecutionState::Suspended
                {
                    return Err(anyhow!(
                        "durable delegation is {}; checkpoint cannot be requested",
                        execution.state.as_str()
                    ));
                }
                if execution.state == DelegationExecutionState::CheckpointWait
                    && execution.pending_checkpoint_id.is_some()
                {
                    return Err(anyhow!(
                        "a checkpoint is already awaiting a native decision; no concurrent prompt was opened"
                    ));
                }
                execution.state = DelegationExecutionState::CheckpointWait;
                execution.pending_checkpoint_id = Some(checkpoint_id.clone());
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                if !ledger_event_exists(&connection, &requested_event.event_id)? {
                    Self::insert_delegation_event(&connection, requested_event)?;
                }
                result = Some(execution);
                Ok(())
            })?;
            result.ok_or_else(|| anyhow!("checkpoint request produced no execution"))
        })
    }

    pub(crate) fn decide_delegation_checkpoint(
        &self,
        execution_key: String,
        receipt: DelegationCheckpointReceipt,
        decision_event: DelegationLedgerEvent,
        next_state: DelegationExecutionState,
        terminal_reason: Option<String>,
        now: DateTime<Utc>,
    ) -> gpui::Task<Result<DelegationExecution>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut result = None;
            Self::in_transaction(&connection, "decide delegation checkpoint", || {
                let mut execution = read_execution_on_connection(&connection, &execution_key)?
                    .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                if execution
                    .checkpoint_receipts
                    .iter()
                    .any(|existing| existing.request_id == receipt.request_id)
                {
                    result = Some(execution);
                    return Ok(());
                }
                execution.checkpoint_receipts.push(receipt);
                execution.state = next_state;
                execution.pending_checkpoint_id = None;
                execution.terminal_receipt_json = terminal_reason;
                execution.updated_at = now;
                Self::update_execution_on_connection(&connection, &execution)?;
                if !ledger_event_exists(&connection, &decision_event.event_id)? {
                    Self::insert_delegation_event(&connection, decision_event)?;
                }
                result = Some(execution);
                Ok(())
            })?;
            result.ok_or_else(|| anyhow!("checkpoint decision produced no execution"))
        })
    }

    /// Merge runtime counters into the durable row without clobbering a
    /// concurrent terminal decision. Counters are maxima; a terminal state
    /// already in the row wins. A runtime terminal/suspended state is applied
    /// only when the row is still active.
    pub(crate) fn merge_delegation_runtime(
        &self,
        runtime: DelegationExecution,
    ) -> gpui::Task<Result<DelegationExecution>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut result = None;
            Self::in_transaction(&connection, "merge delegation runtime", || {
                let mut execution =
                    read_execution_on_connection(&connection, &runtime.execution_key)?
                        .ok_or_else(|| anyhow!("delegation execution is missing"))?;
                let runtime_state = runtime.state;
                let runtime_reason = runtime.terminal_receipt_json.clone();
                execution.actions = execution.actions.max(runtime.actions);
                execution.turn_requests = execution.turn_requests.max(runtime.turn_requests);
                execution.retries = execution.retries.max(runtime.retries);
                execution.output_tokens = execution.output_tokens.max(runtime.output_tokens);
                execution.run_index = execution.run_index.max(runtime.run_index);
                if runtime.run_started_at.is_some() {
                    execution.run_started_at = runtime.run_started_at;
                }
                if runtime.approved_delegation_json.is_some() {
                    execution.approved_delegation_json = runtime.approved_delegation_json.clone();
                }
                for receipt in &runtime.checkpoint_receipts {
                    if !execution
                        .checkpoint_receipts
                        .iter()
                        .any(|existing| existing.request_id == receipt.request_id)
                    {
                        execution.checkpoint_receipts.push(receipt.clone());
                    }
                }
                if !execution.state.is_terminal() {
                    match runtime_state {
                        DelegationExecutionState::BudgetExhausted
                        | DelegationExecutionState::Suspended
                        | DelegationExecutionState::Cancelled
                        | DelegationExecutionState::Failed
                        | DelegationExecutionState::Blocked => {
                            execution.state = runtime_state;
                            execution.terminal_receipt_json = runtime_reason.clone();
                        }
                        _ => {}
                    }
                }
                execution.updated_at = execution.updated_at.max(runtime.updated_at);
                Self::update_execution_on_connection(&connection, &execution)?;
                if runtime_state == DelegationExecutionState::BudgetExhausted
                    && execution.state == DelegationExecutionState::BudgetExhausted
                {
                    let event_id = format!(
                        "ledger:{}:runtime_budget:{}:{}",
                        execution.contract_digest, execution.run_index, execution.output_tokens
                    );
                    if !ledger_event_exists(&connection, &event_id)? {
                        let event = DelegationLedgerEvent::new(
                            event_id,
                            execution.updated_at,
                            DelegationActor {
                                kind: ActorKind::NativeHost,
                                id: "delegation-runtime".into(),
                            },
                            DelegationEventKind::BudgetExhausted,
                            serde_json::json!({
                                "execution_key": execution.execution_key,
                                "contract_digest": execution.contract_digest,
                                "reason": runtime_reason,
                            }),
                            None,
                            None,
                            None,
                        );
                        Self::insert_delegation_event(&connection, event)?;
                    }
                }
                result = Some(execution);
                Ok(())
            })?;
            result.ok_or_else(|| anyhow!("runtime merge produced no execution"))
        })
    }

    /// Full ledger read by contract — the durable ledger's read surface. No
    /// production caller yet; retained so the delegation audit/resume paths can
    /// replay a contract's events without re-deriving the query (dead in
    /// non-test builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_ledger(
        &self,
        contract_digest: String,
    ) -> gpui::Task<Result<Vec<DelegationLedgerEvent>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            read_ledger_events_by_contract(&connection, &contract_digest)
        })
    }

    /// Ledger read by approval — the durable ledger's read surface. No production
    /// caller yet; retained for the approval audit path (dead in non-test
    /// builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_events_by_approval(
        &self,
        approval_id: String,
    ) -> gpui::Task<Result<Vec<DelegationLedgerEvent>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<String, (
                String,
                i64,
                String,
                String,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
                String,
            )>(
                "SELECT contract_digest, sequence, event_id, kind, recorded_at,
                        actor_json, payload_json, approval_id, prev_event_digest, event_digest
                 FROM delegation_ledger WHERE approval_id = ?1
                 ORDER BY contract_digest ASC, sequence ASC",
            )?;
            select(approval_id)?
                .into_iter()
                .map(ledger_event_from_row)
                .collect()
        })
    }

    /// Ledger read by event kind; exercised by the ledger round-trip test below,
    /// not yet by a production consumer (dead in non-test builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_events_by_kind(
        &self,
        kind: DelegationEventKind,
    ) -> gpui::Task<Result<Vec<DelegationLedgerEvent>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let mut select = connection.select_bound::<String, (
                String,
                i64,
                String,
                String,
                String,
                String,
                String,
                Option<String>,
                Option<String>,
                String,
            )>(
                "SELECT contract_digest, sequence, event_id, kind, recorded_at,
                        actor_json, payload_json, approval_id, prev_event_digest, event_digest
                 FROM delegation_ledger WHERE kind = ?1
                 ORDER BY contract_digest ASC, sequence ASC",
            )?;
            select(kind.as_str().to_string())?
                .into_iter()
                .map(ledger_event_from_row)
                .collect()
        })
    }

    /// Ledger read by checkpoint; exercised by the ledger round-trip test below,
    /// not yet by a production consumer (dead in non-test builds).
    #[allow(dead_code)]
    pub(crate) fn delegation_events_by_checkpoint(
        &self,
        checkpoint_id: String,
    ) -> gpui::Task<Result<Vec<DelegationLedgerEvent>>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            Ok(read_all_ledger_events(&connection)?
                .into_iter()
                .filter(|event| event.checkpoint_id.as_deref() == Some(checkpoint_id.as_str()))
                .collect())
        })
    }

    pub(crate) fn verify_delegation_ledger(
        &self,
        ledger_key: String,
    ) -> gpui::Task<Result<DelegationLedgerReplay>> {
        let connection = self.connection().clone();
        self.executor().spawn(async move {
            let connection = connection.lock();
            let events = read_ledger_events(&connection, &ledger_key)?;
            replay_ledger(events)
        })
    }

    fn insert_delegation_event(
        connection: &Connection,
        mut event: DelegationLedgerEvent,
    ) -> Result<DelegationLedgerEvent> {
        let contract_digest = event.contract_digest()?;
        let ledger_key = event
            .payload
            .get("execution_key")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("delegation ledger event payload is missing execution_key"))?;
        let mut select = connection.select_bound::<String, (i64, String)>(
            "SELECT sequence, event_digest FROM delegation_ledger
             WHERE ledger_key = ?1 ORDER BY sequence DESC LIMIT 1",
        )?;
        let previous = select(ledger_key.clone())?.into_iter().next();
        event.sequence = previous
            .as_ref()
            .map_or(0, |(sequence, _)| *sequence as u64 + 1);
        event.prev_event_digest = previous.map(|(_, digest)| digest);
        event.event_digest = event.compute_digest()?;
        let mut insert = connection.exec_bound::<(
            String,
            String,
            i64,
            String,
            String,
            String,
            String,
            Option<String>,
            String,
            String,
        )>(
            "INSERT INTO delegation_ledger (
                ledger_key, contract_digest, sequence, event_id, kind,
                actor_json, payload_json, prev_event_digest, event_digest, recorded_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        insert((
            ledger_key.clone(),
            contract_digest,
            event.sequence as i64,
            event.event_id.clone(),
            event.kind.as_str().to_string(),
            serde_json::to_string(&event.actor)?,
            serde_json::to_string(&event.payload)?,
            event.prev_event_digest.clone(),
            event.event_digest.clone(),
            ledger_timestamp(event.recorded_at),
        ))?;
        let mut set_approval = connection.exec_bound::<(Option<String>, String, i64)>(
            "UPDATE delegation_ledger SET approval_id = ?1
             WHERE ledger_key = ?2 AND sequence = ?3",
        )?;
        set_approval((event.approval_id.clone(), ledger_key, event.sequence as i64))?;
        Ok(event)
    }
}

fn execution_from_row(
    row: (
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        String,
        String,
    ),
) -> Result<DelegationExecution> {
    let (
        execution_key,
        contract_id,
        contract_digest,
        parent_thread_id,
        child_thread_id,
        task_id,
        state,
        created_at,
        updated_at,
        data_json,
    ) = row;
    let execution: DelegationExecution =
        serde_json::from_str(&data_json).context("failed to decode delegation execution")?;
    let mut mismatches = Vec::new();
    if execution.execution_key != execution_key {
        mismatches.push("execution_key");
    }
    if execution.contract_id != contract_id {
        mismatches.push("contract_id");
    }
    if execution.contract_digest != contract_digest {
        mismatches.push("contract_digest");
    }
    if execution.parent_thread_id != parent_thread_id {
        mismatches.push("parent_thread_id");
    }
    if execution.child_thread_id != child_thread_id {
        mismatches.push("child_thread_id");
    }
    if execution.task_id != task_id {
        mismatches.push("task_id");
    }
    if execution.state != DelegationExecutionState::parse(&state)? {
        mismatches.push("state");
    }
    if execution.created_at != parse_ledger_timestamp(&created_at)? {
        mismatches.push("created_at");
    }
    if execution.updated_at != parse_ledger_timestamp(&updated_at)? {
        mismatches.push("updated_at");
    }
    if !mismatches.is_empty() {
        return Err(anyhow!(
            "delegation execution row is inconsistent: {}",
            mismatches.join(", ")
        ));
    }
    Ok(execution)
}

fn read_execution_on_connection(
    connection: &Connection,
    execution_key: &str,
) -> Result<Option<DelegationExecution>> {
    let mut select = connection.select_bound::<String, (
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
        String,
        String,
        String,
    )>(
        "SELECT execution_key, contract_id, contract_digest, parent_thread_id,
                child_thread_id, task_id, state, created_at, updated_at, data_json
         FROM delegation_executions WHERE execution_key = ?1",
    )?;
    select(execution_key.to_string())?
        .into_iter()
        .next()
        .map(execution_from_row)
        .transpose()
}

fn insert_action_on_connection(
    connection: &Connection,
    action: &DelegationActionRecord,
) -> Result<()> {
    let mut insert = connection.exec_bound::<(
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    )>(
        "INSERT INTO delegation_actions (
            execution_key, action_id, run_index, tool_name, tool_use_id,
            state, result_json, created_at, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    insert((
        action.execution_key.clone(),
        action.action_id.clone(),
        action.run_index as i64,
        action.tool_name.clone(),
        action.tool_use_id.clone(),
        action.state.clone(),
        action.result_json.clone(),
        ledger_timestamp(action.created_at),
        ledger_timestamp(action.updated_at),
    ))?;
    Ok(())
}

fn update_action_on_connection(
    connection: &Connection,
    action: &DelegationActionRecord,
) -> Result<()> {
    let mut update = connection.exec_bound::<(
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    )>(
        "UPDATE delegation_actions
         SET run_index = ?3, tool_name = ?4, tool_use_id = ?5, state = ?6,
             result_json = ?7, created_at = ?8, updated_at = ?9
         WHERE execution_key = ?1 AND action_id = ?2",
    )?;
    update((
        action.execution_key.clone(),
        action.action_id.clone(),
        action.run_index as i64,
        action.tool_name.clone(),
        action.tool_use_id.clone(),
        action.state.clone(),
        action.result_json.clone(),
        ledger_timestamp(action.created_at),
        ledger_timestamp(action.updated_at),
    ))?;
    Ok(())
}

fn read_action_on_connection(
    connection: &Connection,
    execution_key: &str,
    action_id: &str,
) -> Result<Option<DelegationActionRecord>> {
    let mut select = connection.select_bound::<(String, String), (
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    )>(
        "SELECT execution_key, action_id, run_index, tool_name, tool_use_id,
                state, result_json, created_at, updated_at
         FROM delegation_actions WHERE execution_key = ?1 AND action_id = ?2",
    )?;
    select((execution_key.to_string(), action_id.to_string()))?
        .into_iter()
        .next()
        .map(action_from_row)
        .transpose()
}

fn read_actions_on_connection(
    connection: &Connection,
    execution_key: &str,
) -> Result<Vec<DelegationActionRecord>> {
    let mut select = connection.select_bound::<String, (
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    )>(
        "SELECT execution_key, action_id, run_index, tool_name, tool_use_id,
                state, result_json, created_at, updated_at
         FROM delegation_actions WHERE execution_key = ?1
         ORDER BY run_index ASC, created_at ASC, action_id ASC",
    )?;
    select(execution_key.to_string())?
        .into_iter()
        .map(action_from_row)
        .collect()
}

fn action_from_row(
    row: (
        String,
        String,
        i64,
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    ),
) -> Result<DelegationActionRecord> {
    let (
        execution_key,
        action_id,
        run_index,
        tool_name,
        tool_use_id,
        state,
        result_json,
        created_at,
        updated_at,
    ) = row;
    Ok(DelegationActionRecord {
        execution_key,
        action_id,
        run_index: u64::try_from(run_index).context("negative delegation action run index")?,
        tool_name,
        tool_use_id,
        state,
        result_json,
        created_at: parse_ledger_timestamp(&created_at)?,
        updated_at: parse_ledger_timestamp(&updated_at)?,
    })
}

fn ledger_event_exists(connection: &Connection, event_id: &str) -> Result<bool> {
    let mut select = connection.select_bound::<String, i64>(
        "SELECT 1 FROM delegation_ledger WHERE event_id = ?1 LIMIT 1",
    )?;
    Ok(!select(event_id.to_string())?.is_empty())
}

fn read_ledger_events_by_contract(
    connection: &Connection,
    contract_digest: &str,
) -> Result<Vec<DelegationLedgerEvent>> {
    let mut select = connection.select_bound::<String, (
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    )>(
        "SELECT contract_digest, sequence, event_id, kind, recorded_at,
                actor_json, payload_json, approval_id, prev_event_digest, event_digest
         FROM delegation_ledger WHERE contract_digest = ?1
         ORDER BY ledger_key ASC, sequence ASC",
    )?;
    select(contract_digest.to_string())?
        .into_iter()
        .map(ledger_event_from_row)
        .collect()
}

fn read_all_ledger_events(connection: &Connection) -> Result<Vec<DelegationLedgerEvent>> {
    let mut select = connection.select_bound::<(), (
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    )>(
        "SELECT contract_digest, sequence, event_id, kind, recorded_at,
                actor_json, payload_json, approval_id, prev_event_digest, event_digest
         FROM delegation_ledger ORDER BY ledger_key ASC, sequence ASC",
    )?;
    select(())?.into_iter().map(ledger_event_from_row).collect()
}

fn ledger_event_from_row(
    row: (
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    ),
) -> Result<DelegationLedgerEvent> {
    let (
        contract_digest,
        sequence,
        event_id,
        kind,
        recorded_at,
        actor_json,
        payload_json,
        approval_id,
        prev_event_digest,
        event_digest,
    ) = row;
    let payload: Value = serde_json::from_str(&payload_json)?;
    let checkpoint_id = payload
        .get("checkpoint_id")
        .and_then(Value::as_str)
        .or_else(|| {
            payload
                .get("approval")
                .and_then(|approval| approval.get("checkpoint_id"))
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let request_id = payload
        .get("request_id")
        .and_then(Value::as_str)
        .or_else(|| {
            payload
                .get("approval")
                .and_then(|approval| approval.get("request_id"))
                .and_then(Value::as_str)
        })
        .map(str::to_owned);
    let event = DelegationLedgerEvent {
        schema_version: DELEGATION_LEDGER_SCHEMA_VERSION.into(),
        event_id,
        sequence: u64::try_from(sequence).context("negative delegation event sequence")?,
        recorded_at: parse_ledger_timestamp(&recorded_at)?,
        actor: serde_json::from_str(&actor_json)?,
        kind: DelegationEventKind::parse(&kind)?,
        payload,
        approval_id,
        checkpoint_id,
        request_id,
        prev_event_digest,
        event_digest,
    };
    if event.contract_digest()? != contract_digest {
        return Err(anyhow!("delegation ledger contract digest mismatch"));
    }
    event.verify()?;
    Ok(event)
}

fn read_ledger_events(
    connection: &Connection,
    ledger_key: &str,
) -> Result<Vec<DelegationLedgerEvent>> {
    let mut select = connection.select_bound::<String, (
        String,
        i64,
        String,
        String,
        String,
        String,
        String,
        Option<String>,
        Option<String>,
        String,
    )>(
        "SELECT contract_digest, sequence, event_id, kind, recorded_at,
                actor_json, payload_json, approval_id, prev_event_digest, event_digest
         FROM delegation_ledger WHERE ledger_key = ?1 ORDER BY sequence ASC",
    )?;
    select(ledger_key.to_string())?
        .into_iter()
        .map(ledger_event_from_row)
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn actor() -> DelegationActor {
        DelegationActor {
            kind: hkask_kata_kanban::ActorKind::Human,
            id: "operator".into(),
        }
    }

    fn event(kind: DelegationEventKind, payload: Value) -> DelegationLedgerEvent {
        DelegationLedgerEvent::new(
            "event-1".into(),
            Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap(),
            actor(),
            kind,
            payload,
            None,
            None,
            None,
        )
    }

    #[test]
    fn ledger_digest_detects_tampering() {
        let contract_digest = "a".repeat(64);
        let mut event = event(
            DelegationEventKind::Spawned,
            serde_json::json!({"contract_digest": contract_digest, "child_session_id": "child-1"}),
        );
        event.event_digest = event.compute_digest().expect("digest");
        event.verify().expect("valid event verifies");
        event.payload["child_session_id"] = Value::String("child-2".into());
        assert!(event.verify().is_err(), "payload mutation must fail");
    }

    #[test]
    fn replay_rejects_chain_break_and_terminal_transition() {
        let contract_digest = "b".repeat(64);
        let mut first = event(
            DelegationEventKind::Spawned,
            serde_json::json!({"contract_digest": contract_digest}),
        );
        first.sequence = 0;
        first.prev_event_digest = None;
        first.event_digest = first.compute_digest().expect("first digest");
        let mut second = event(
            DelegationEventKind::ExecutionTerminated,
            serde_json::json!({
                "contract_digest": contract_digest,
                "terminal_state": "cancelled",
                "reason": "stop"
            }),
        );
        second.sequence = 1;
        second.prev_event_digest = Some(first.event_digest.clone());
        second.event_digest = second.compute_digest().expect("second digest");
        let replay = replay_ledger(vec![first.clone(), second.clone()]).expect("valid replay");
        assert_eq!(replay.state, DelegationExecutionState::Cancelled);

        let mut broken = second;
        broken.prev_event_digest = Some("0".repeat(64));
        broken.event_digest = broken.compute_digest().expect("recomputed digest");
        assert!(replay_ledger(vec![first, broken]).is_err());
    }

    #[gpui::test]
    async fn execution_key_is_unique_and_round_trips(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).expect("create database");
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let execution = DelegationExecution::new(
            "execution-key-1".into(),
            "contract-1".into(),
            "a".repeat(64),
            1,
            "parent-1".into(),
            "task-1".into(),
            Some("goal-1".into()),
            "{\"message\":\"work\"}".into(),
            now,
        );
        database
            .insert_delegation_execution(execution.clone())
            .await
            .expect("insert execution");
        assert!(
            database
                .insert_delegation_execution(execution.clone())
                .await
                .is_err(),
            "a duplicate execution key must be refused"
        );
        let loaded = database
            .delegation_execution("execution-key-1".into())
            .await
            .expect("load execution")
            .expect("execution exists");
        assert_eq!(loaded, execution);
        assert_eq!(loaded.child_thread_id, None);
    }

    #[gpui::test]
    async fn ledger_appends_replays_and_detects_tampering(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let contract_digest = "c".repeat(64);
        let spawned = DelegationLedgerEvent::new(
            "event-spawned".into(),
            now,
            actor(),
            DelegationEventKind::Spawned,
            serde_json::json!({
                "execution_key": "execution-1",
                "contract_digest": contract_digest,
                "child_session_id": "child-1"
            }),
            None,
            None,
            None,
        );
        let spawned = database
            .append_delegation_event(spawned)
            .await
            .expect("append spawned");
        assert_eq!(spawned.sequence, 0);
        let terminated = DelegationLedgerEvent::new(
            "event-terminated".into(),
            now,
            actor(),
            DelegationEventKind::ExecutionTerminated,
            serde_json::json!({
                "execution_key": "execution-1",
                "contract_digest": contract_digest,
                "terminal_state": "completed_worker_report",
                "reason": "worker finished"
            }),
            None,
            None,
            None,
        );
        let terminated = database
            .append_delegation_event(terminated)
            .await
            .expect("append terminal");
        assert_eq!(terminated.sequence, 1);
        assert_eq!(
            terminated.prev_event_digest.as_deref(),
            Some(spawned.event_digest.as_str())
        );

        let replay = database
            .verify_delegation_ledger("execution-1".into())
            .await
            .expect("replay ledger");
        assert_eq!(
            replay.state,
            DelegationExecutionState::CompletedWorkerReport
        );
        assert_eq!(replay.events.len(), 2);
        let by_kind = database
            .delegation_events_by_kind(DelegationEventKind::Spawned)
            .await
            .expect("query by kind");
        assert_eq!(by_kind.len(), 1);

        let checkpoint = DelegationLedgerEvent::new(
            "event-checkpoint".into(),
            now,
            actor(),
            DelegationEventKind::CheckpointRequested,
            serde_json::json!({
                "execution_key": "execution-1",
                "contract_digest": contract_digest,
                "checkpoint_id": "cp1",
                "request_id": "request-1"
            }),
            None,
            Some("cp1".into()),
            Some("request-1".into()),
        );
        database
            .append_delegation_event(checkpoint)
            .await
            .expect("append checkpoint");
        let by_checkpoint = database
            .delegation_events_by_checkpoint("cp1".into())
            .await
            .expect("query by checkpoint");
        assert_eq!(by_checkpoint.len(), 1);

        {
            let connection = database.connection().lock();
            let mut update = connection
                .exec_bound::<(String, String)>(
                    "UPDATE delegation_ledger SET payload_json = ?1
                     WHERE contract_digest = ?2 AND sequence = 0",
                )
                .unwrap();
            update((
                "{\"contract_digest\":\"tampered\"}".to_string(),
                contract_digest.clone(),
            ))
            .unwrap();
        }
        assert!(
            database
                .verify_delegation_ledger("execution-1".into())
                .await
                .is_err(),
            "tampering must break the chain"
        );
    }

    #[gpui::test]
    async fn phase_2a_database_gains_delegation_tables(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let connection = database.connection().lock();
        for table in [
            "delegation_executions",
            "delegation_ledger",
            "delegation_actions",
        ] {
            let mut select = connection
                .select_bound::<String, i64>("SELECT COUNT(*) FROM pragma_table_info(?1)")
                .unwrap();
            let count = select(table.to_string())
                .unwrap()
                .first()
                .copied()
                .unwrap_or(0);
            assert!(count > 0, "{table} must exist");
        }
    }

    fn test_execution(
        key: &str,
        digest: &str,
        state: DelegationExecutionState,
    ) -> DelegationExecution {
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let mut execution = DelegationExecution::new(
            key.into(),
            "contract-1".into(),
            digest.into(),
            1,
            "parent-1".into(),
            "task-1".into(),
            None,
            "{}".into(),
            now,
        );
        execution.state = state;
        execution
    }

    fn test_action(execution: &DelegationExecution, suffix: &str) -> DelegationActionRecord {
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        DelegationActionRecord {
            execution_key: execution.execution_key.clone(),
            action_id: format!("action-{suffix}"),
            run_index: execution.run_index,
            tool_name: "read_file".into(),
            tool_use_id: format!("tool-{suffix}"),
            state: "dispatched".into(),
            result_json: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn test_event(
        execution: &DelegationExecution,
        kind: DelegationEventKind,
        suffix: &str,
    ) -> DelegationLedgerEvent {
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        DelegationLedgerEvent::new(
            format!("event-{suffix}"),
            now,
            actor(),
            kind,
            serde_json::json!({
                "execution_key": execution.execution_key,
                "contract_digest": execution.contract_digest,
            }),
            None,
            None,
            None,
        )
    }

    #[gpui::test]
    async fn action_reservation_is_atomic_and_enforces_budget(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let digest = "d".repeat(64);
        let execution =
            test_execution("exec-actions", &digest, DelegationExecutionState::Executing);
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();

        let first = test_action(&execution, "1");
        let reserved = database
            .reserve_delegation_action(
                first.clone(),
                test_event(
                    &execution,
                    DelegationEventKind::ActionDispatched,
                    "dispatch-1",
                ),
                1,
                now,
            )
            .await
            .unwrap();
        let DelegationActionReservation::Reserved {
            execution: reserved,
        } = reserved
        else {
            panic!("first action must reserve the budget");
        };
        assert_eq!(reserved.actions, 1);

        let duplicate = database
            .reserve_delegation_action(
                first,
                test_event(
                    &execution,
                    DelegationEventKind::ActionDispatched,
                    "dispatch-dup",
                ),
                1,
                now,
            )
            .await
            .unwrap();
        assert!(matches!(
            duplicate,
            DelegationActionReservation::Duplicate { .. }
        ));

        let second = test_action(&execution, "2");
        let exhausted = database
            .reserve_delegation_action(
                second,
                test_event(
                    &execution,
                    DelegationEventKind::ActionDispatched,
                    "dispatch-2",
                ),
                1,
                now,
            )
            .await
            .unwrap();
        assert!(matches!(
            exhausted,
            DelegationActionReservation::BudgetExhausted { .. }
        ));
        let actions = database
            .delegation_actions("exec-actions".into())
            .await
            .unwrap();
        assert_eq!(actions.len(), 1, "a refused action must not be recorded");
        let stored = database
            .delegation_execution("exec-actions".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, DelegationExecutionState::BudgetExhausted);
        let replay = database
            .verify_delegation_ledger("exec-actions".into())
            .await
            .unwrap();
        assert_eq!(replay.state, DelegationExecutionState::BudgetExhausted);
    }

    #[gpui::test]
    async fn turn_and_retry_claims_are_bounded(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let digest = "e".repeat(64);
        let execution = test_execution("exec-turns", &digest, DelegationExecutionState::Executing);
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();
        assert!(matches!(
            database
                .begin_delegation_turn("exec-turns".into(), 1, now)
                .await
                .unwrap(),
            DelegationTurnStart::Started { .. }
        ));
        assert!(matches!(
            database
                .begin_delegation_turn("exec-turns".into(), 1, now)
                .await
                .unwrap(),
            DelegationTurnStart::BudgetExhausted { .. }
        ));

        let failed = test_execution("exec-retry", &digest, DelegationExecutionState::Failed);
        database
            .insert_delegation_execution(failed.clone())
            .await
            .unwrap();
        database
            .append_delegation_event(test_event(
                &failed,
                DelegationEventKind::ResumeApproved,
                "resume-approved",
            ))
            .await
            .unwrap();
        let claimed = database
            .claim_delegation_resume("exec-retry".into(), failed.run_index, 1, now)
            .await
            .unwrap();
        let DelegationResumeClaim::Claimed { execution } = claimed else {
            panic!("failed execution must be retryable within budget");
        };
        assert_eq!(execution.retries, 1);
        assert_eq!(execution.run_index, 1);
        assert_eq!(execution.state, DelegationExecutionState::Executing);
        let replay = database
            .verify_delegation_ledger("exec-retry".into())
            .await
            .unwrap();
        assert_eq!(replay.state, DelegationExecutionState::Executing);

        let mut failed_again = execution;
        failed_again.state = DelegationExecutionState::Failed;
        database
            .update_delegation_execution(failed_again.clone())
            .await
            .unwrap();
        let refused = database
            .claim_delegation_resume("exec-retry".into(), failed_again.run_index, 1, now)
            .await
            .unwrap();
        assert!(matches!(
            refused,
            DelegationResumeClaim::Refused {
                state: DelegationExecutionState::BudgetExhausted,
                ..
            }
        ));
    }

    #[gpui::test]
    async fn checkpoint_decisions_are_idempotent_and_replayable(cx: &mut gpui::TestAppContext) {
        let database = ThreadsDatabase::new(cx.executor()).unwrap();
        let now = Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap();
        let digest = "f".repeat(64);
        let execution = test_execution(
            "exec-checkpoint",
            &digest,
            DelegationExecutionState::Executing,
        );
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();
        let requested = test_event(
            &execution,
            DelegationEventKind::CheckpointRequested,
            "checkpoint-request",
        );
        let execution = database
            .begin_delegation_checkpoint(
                "exec-checkpoint".into(),
                "cp1".into(),
                "request-1".into(),
                requested,
                now,
            )
            .await
            .unwrap();
        assert_eq!(execution.state, DelegationExecutionState::CheckpointWait);

        let concurrent = database
            .begin_delegation_checkpoint(
                "exec-checkpoint".into(),
                "cp1".into(),
                "request-2".into(),
                test_event(
                    &execution,
                    DelegationEventKind::CheckpointRequested,
                    "checkpoint-request-2",
                ),
                now,
            )
            .await;
        assert!(
            concurrent.is_err(),
            "a pending checkpoint must not open a concurrent native prompt"
        );

        let receipt = DelegationCheckpointReceipt {
            checkpoint_id: "cp1".into(),
            request_id: "request-1".into(),
            decision: "approved".into(),
            approval_id: Some("approval-cp1".into()),
            native_binding: None,
            decided_at: now,
            expires_at: None,
        };
        let mut decided = test_event(
            &execution,
            DelegationEventKind::CheckpointDecided,
            "checkpoint-decided",
        );
        decided.payload["decision"] = Value::String("approved".into());
        let execution = database
            .decide_delegation_checkpoint(
                "exec-checkpoint".into(),
                receipt.clone(),
                decided,
                DelegationExecutionState::Executing,
                None,
                now,
            )
            .await
            .unwrap();
        assert_eq!(execution.state, DelegationExecutionState::Executing);
        assert_eq!(execution.checkpoint_receipts.len(), 1);

        let duplicate = database
            .decide_delegation_checkpoint(
                "exec-checkpoint".into(),
                receipt,
                test_event(
                    &execution,
                    DelegationEventKind::CheckpointDecided,
                    "checkpoint-decided-2",
                ),
                DelegationExecutionState::Executing,
                None,
                now,
            )
            .await
            .unwrap();
        assert_eq!(duplicate.checkpoint_receipts.len(), 1);
        let replay = database
            .verify_delegation_ledger("exec-checkpoint".into())
            .await
            .unwrap();
        assert_eq!(replay.state, DelegationExecutionState::Executing);
        assert_eq!(replay.events.len(), 2);
    }
}
