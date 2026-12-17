//! Native human approval for bounded durable delegation.

use super::goal_tools::NativeGoalHost;
use crate::ToolCallEventStream;
use crate::delegation_ledger::{
    DelegationCheckpointReceipt, DelegationEventKind, DelegationExecution,
    DelegationExecutionState, DelegationLedgerEvent,
};
use agent_client_protocol::v2::schema as acp;
use chrono::Utc;
use futures::FutureExt as _;
use gpui::AsyncApp;
use hkask_kata_kanban::{
    ActorKind, ApprovalDecision, ApprovalKind, ApprovedDelegation, DelegationActor,
    DelegationApproval, DelegationApprovalRevocation, DelegationCheckpoint, DelegationContract,
    ManagementMode, NativeApprovalBinding, NativeApprovalDecision, NativeRevocationDecision,
    TimeoutDisposition,
};
use std::sync::Arc;

/// A verified contract summary prepared by the host before any human prompt.
#[derive(Debug, Clone)]
pub struct NativeDelegationPrompt {
    pub message: String,
    pub board_id: String,
    pub goal_id: String,
    pub spec_digest: String,
}

/// Verify a durable contract and obtain every required native human decision
/// before the caller creates a subagent. Model input never supplies an approver,
/// native receipt, interaction ID, or session ID.
///
/// This entry point keeps the Phase 2A behavior for callers that do not have a
/// durable execution claim (including tests). The spawn tool uses
/// [`approve_delegation_with_execution`] to persist the approvals.
pub async fn approve_delegation(
    contract: DelegationContract,
    stream: ToolCallEventStream,
    host: Arc<dyn NativeGoalHost>,
    cx: &mut AsyncApp,
) -> Result<ApprovedDelegation, String> {
    approve_delegation_with_execution(contract, stream, host, None, cx).await
}

/// As [`approve_delegation`], but also records the approved envelope/assignment
/// into the durable ledger under `execution_key` before returning.
pub async fn approve_delegation_with_execution(
    contract: DelegationContract,
    stream: ToolCallEventStream,
    host: Arc<dyn NativeGoalHost>,
    execution_key: Option<String>,
    cx: &mut AsyncApp,
) -> Result<ApprovedDelegation, String> {
    contract.validate().map_err(|error| error.to_string())?;
    crate::delegation_boundary::validate_runtime_contract(&contract)?;
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native delegation approval requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native delegation approval requires a captured session".to_string())?
        .to_string();
    let prepared = host.prepare_delegation(actor, true, &contract)?;
    if prepared.spec_digest != contract.task.specification_digest {
        return Err("native host returned a different specification digest".into());
    }

    let required: &[ApprovalKind] = match contract.management_mode {
        ManagementMode::CuratorManaged => &[ApprovalKind::Envelope],
        ManagementMode::CoManaged => &[ApprovalKind::Envelope, ApprovalKind::Assignment],
    };
    let mut approvals = Vec::with_capacity(required.len());
    let mut native_bindings = Vec::with_capacity(required.len());

    for kind in required {
        let (approval, binding) = request_native_approval(
            &contract,
            *kind,
            Some(prepared.board_id.clone()),
            &prepared.message,
            &stream,
            &actor,
            &session_id,
            None,
            None,
            None,
            None,
            cx,
        )
        .await?;
        approvals.push(approval);
        native_bindings.push(binding);
    }

    let approved = ApprovedDelegation {
        contract: contract.clone(),
        approvals: approvals.clone(),
        native_bindings: native_bindings.clone(),
    };
    approved.validate().map_err(|error| error.to_string())?;

    if let Some(execution_key) = execution_key {
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .map_err(|error| error.to_string())?;
        let contract_digest = contract.digest().map_err(|error| error.to_string())?;
        let execution = database
            .delegation_execution(execution_key.clone())
            .await
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "delegation execution claim is missing".to_string())?;
        if execution.contract_digest != contract_digest {
            return Err("delegation execution claim does not match the contract".into());
        }
        database
            .append_delegation_approvals(
                execution_key.clone(),
                contract_digest.clone(),
                approvals,
                native_bindings,
                DelegationActor {
                    kind: ActorKind::Human,
                    id: "operator".into(),
                },
                Utc::now(),
            )
            .await
            .map_err(|error| error.to_string())?;
        database
            .verify_delegation_ledger(execution_key)
            .await
            .map_err(|error| error.to_string())?;
    }
    Ok(approved)
}

/// Issue and record a fresh native resume approval for an existing durable
/// execution. The approval binds the contract digest, resume request ID, and
/// host-captured interaction/session.
pub async fn approve_resume_with_execution(
    contract: DelegationContract,
    execution_key: String,
    request_id: String,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<(DelegationApproval, NativeApprovalBinding), String> {
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native delegation approval requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native delegation approval requires a captured session".to_string())?
        .to_string();
    let (approval, binding) = request_native_approval(
        &contract,
        ApprovalKind::Resume,
        None,
        "Resume the durable delegation under its original contract.",
        &stream,
        &actor,
        &session_id,
        None,
        Some(request_id.clone()),
        None,
        Some(format!("resume:{request_id}")),
        cx,
    )
    .await?;
    let contract_digest = contract.digest().map_err(|error| error.to_string())?;
    let payload = serde_json::json!({
        "execution_key": execution_key,
        "contract_digest": contract_digest,
        "request_id": request_id,
        "approval": approval,
        "native_binding": binding,
    });
    let event = DelegationLedgerEvent::new(
        format!(
            "ledger:{contract_digest}:resume:{request_id}:{}",
            approval.approval_id
        ),
        Utc::now(),
        human_actor(),
        DelegationEventKind::ResumeApproved,
        payload,
        Some(approval.approval_id.clone()),
        None,
        Some(request_id),
    );
    append_execution_ledger_event(execution_key, contract_digest, event, cx).await?;
    Ok((approval, binding))
}

/// Renew an expired envelope/assignment approval for the same contract digest.
/// The renewal is a fresh native decision and records the superseded approval.
pub async fn renew_approval_with_execution(
    contract: DelegationContract,
    execution_key: String,
    previous: DelegationApproval,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<(DelegationApproval, NativeApprovalBinding), String> {
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native delegation approval requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native delegation approval requires a captured session".to_string())?
        .to_string();
    let kind = previous.kind;
    let kind_name = approval_kind_name(kind);
    let suffix = format!("renew:{kind_name}:{}", previous.approval_id);
    let message = format!(
        "Renew the expired {kind_name} approval for contract {}.",
        contract.contract_id
    );
    let (approval, binding) = request_native_approval(
        &contract,
        kind,
        None,
        &message,
        &stream,
        &actor,
        &session_id,
        None,
        None,
        Some(previous.approval_id.clone()),
        Some(suffix),
        cx,
    )
    .await?;
    let contract_digest = contract.digest().map_err(|error| error.to_string())?;
    let payload = serde_json::json!({
        "execution_key": execution_key,
        "contract_digest": contract_digest,
        "superseded_approval_id": previous.approval_id,
        "approval": approval,
        "native_binding": binding,
    });
    let event = DelegationLedgerEvent::new(
        format!(
            "ledger:{contract_digest}:{}:{}",
            "approval_renewed", approval.approval_id
        ),
        Utc::now(),
        human_actor(),
        DelegationEventKind::ApprovalRenewed,
        payload,
        Some(approval.approval_id.clone()),
        None,
        None,
    );
    append_execution_ledger_event(execution_key, contract_digest, event, cx).await?;
    Ok((approval, binding))
}

/// Native, host-only revocation of a previously approved delegation. The
/// caller must be a native UI path; this is not exposed as a model tool.
pub async fn revoke_delegation_approval(
    contract: DelegationContract,
    execution_key: String,
    target_approval_id: String,
    reason: String,
    environment: std::rc::Rc<dyn crate::ThreadEnvironment>,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<DelegationApprovalRevocation, String> {
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native delegation revocation requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native delegation revocation requires a captured session".to_string())?
        .to_string();
    let approve_id = "revoke_approval";
    let options = vec![
        acp::PermissionOption::new(
            approve_id,
            "Revoke the prior approval; stop continuation",
            acp::PermissionOptionKind::AllowOnce,
        ),
        acp::PermissionOption::new(
            "cancel_revocation",
            "Keep the approval unchanged",
            acp::PermissionOptionKind::RejectOnce,
        ),
    ];
    let selected = cx
        .update(|cx| {
            stream.prompt_for_decision(
                Some("Delegation revocation".into()),
                Some(format!(
                    "Revoke approval {target_approval_id} for contract {}. Reason: {reason}",
                    contract.contract_id
                )),
                options,
                cx,
            )
        })
        .await
        .map_err(|error| error.to_string())?;
    if selected.0.as_ref() != approve_id {
        return Err("delegation revocation was dismissed; no change was made".into());
    }

    let now = Utc::now();
    let interaction_id = format!(
        "{actor}:{}:revoke:{target_approval_id}",
        stream.tool_call_id()
    );
    let revocation = DelegationApprovalRevocation::issue(
        &contract,
        NativeRevocationDecision {
            revocation_id: format!("revocation:{interaction_id}"),
            target_approval_id: target_approval_id.clone(),
            reason: reason.clone(),
            approver_id: "operator".into(),
            revoked_at: now,
            receipt_id: format!("native-receipt:{interaction_id}"),
            interaction_id,
            session_id: session_id.clone(),
        },
    )
    .map_err(|error| error.to_string())?;
    revocation
        .verify(&contract)
        .map_err(|error| error.to_string())?;

    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    let mut execution = database
        .delegation_execution(execution_key.clone())
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "delegation execution is missing".to_string())?;
    if execution.contract_digest != revocation.contract_digest {
        return Err("delegation execution does not match the revocation".into());
    }
    if let Some(child) = execution.child_thread_id.clone() {
        environment
            .cancel_subagent(acp::SessionId::new(child), cx)
            .await
            .map_err(|error| error.to_string())?;
    }
    execution.state = crate::delegation_ledger::DelegationExecutionState::Revoked;
    execution.terminal_receipt_json = Some(reason);
    execution.updated_at = now;
    let event = DelegationLedgerEvent::new(
        format!(
            "ledger:{}:approval_revoked:{}",
            revocation.contract_digest, revocation.revocation_id
        ),
        now,
        human_actor(),
        DelegationEventKind::ApprovalRevoked,
        serde_json::json!({
            "execution_key": execution_key,
            "contract_digest": revocation.contract_digest,
            "target_approval_id": target_approval_id,
            "revocation": revocation,
        }),
        Some(revocation.revocation_id.clone()),
        None,
        None,
    );
    database
        .update_delegation_execution_with_event(execution, event)
        .await
        .map_err(|error| error.to_string())?;
    Ok(revocation)
}

fn human_actor() -> DelegationActor {
    DelegationActor {
        kind: ActorKind::Human,
        id: "operator".into(),
    }
}

async fn append_execution_ledger_event(
    execution_key: String,
    contract_digest: String,
    event: DelegationLedgerEvent,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    let execution = database
        .delegation_execution(execution_key)
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "delegation execution claim is missing".to_string())?;
    if execution.contract_digest != contract_digest {
        return Err("delegation execution claim does not match the contract".into());
    }
    database
        .append_delegation_event(event)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct CheckpointDecisionOutcome {
    pub(crate) execution: DelegationExecution,
    pub(crate) approved: bool,
}

/// Request one native checkpoint decision and persist both the request and
/// the outcome. A timeout is a recorded decision (suspend or terminate), never
/// a silent continuation.
pub(crate) async fn request_checkpoint_decision(
    contract: DelegationContract,
    execution_key: String,
    checkpoint: DelegationCheckpoint,
    request_id: String,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<CheckpointDecisionOutcome, String> {
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native checkpoint approval requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native checkpoint approval requires a captured session".to_string())?
        .to_string();
    let now = Utc::now();
    let contract_digest = contract.digest().map_err(|error| error.to_string())?;
    let requested_event = DelegationLedgerEvent::new(
        format!("ledger:{contract_digest}:checkpoint_requested:{request_id}"),
        now,
        DelegationActor {
            kind: ActorKind::NativeHost,
            id: "delegation-runtime".into(),
        },
        DelegationEventKind::CheckpointRequested,
        serde_json::json!({
            "execution_key": execution_key,
            "contract_digest": contract_digest,
            "checkpoint_id": checkpoint.checkpoint_id,
            "request_id": request_id,
        }),
        None,
        Some(checkpoint.checkpoint_id.clone()),
        Some(request_id.clone()),
    );
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    let execution = database
        .begin_delegation_checkpoint(
            execution_key.clone(),
            checkpoint.checkpoint_id.clone(),
            request_id.clone(),
            requested_event,
            now,
        )
        .await
        .map_err(|error| error.to_string())?;
    if let Some(receipt) = execution
        .checkpoint_receipts
        .iter()
        .find(|receipt| receipt.request_id == request_id)
        .cloned()
    {
        return Ok(CheckpointDecisionOutcome {
            approved: receipt.decision == "approved",
            execution,
        });
    }

    let message = format!(
        "Checkpoint `{}`: {}\n\nApprove to continue this durable delegation.",
        checkpoint.checkpoint_id, checkpoint.description
    );
    let executor = cx.background_executor().clone();
    let timer = checkpoint.timeout_seconds.map(|seconds| {
        executor
            .timer(std::time::Duration::from_secs(seconds))
            .fuse()
    });
    let prompt = request_native_decision(
        &contract,
        ApprovalKind::Checkpoint,
        None,
        &message,
        &stream,
        &actor,
        &session_id,
        Some(checkpoint.checkpoint_id.clone()),
        Some(request_id.clone()),
        None,
        Some(format!("checkpoint:{request_id}")),
        cx,
    )
    .fuse();
    futures::pin_mut!(prompt);
    let decision = match timer {
        Some(timer) => {
            futures::pin_mut!(timer);
            futures::select_biased! {
                result = prompt => Some(result?),
                _ = timer => None,
            }
        }
        None => Some(prompt.await?),
    };

    let now = Utc::now();
    let (decision_name, next_state, terminal_reason, approval_id, native_binding, expires_at) =
        match decision {
            Some(Some((approval, binding))) => {
                let expires_at = approval.expires_at;
                (
                    "approved",
                    DelegationExecutionState::Executing,
                    None,
                    Some(approval.approval_id),
                    Some(binding),
                    expires_at,
                )
            }
            Some(None) => (
                "rejected",
                DelegationExecutionState::Cancelled,
                Some(format!(
                    "checkpoint `{}` was rejected or dismissed; no further action was taken",
                    checkpoint.checkpoint_id
                )),
                None,
                None,
                None,
            ),
            None => match checkpoint.on_timeout {
                TimeoutDisposition::Suspend => (
                    "suspended",
                    DelegationExecutionState::Suspended,
                    Some(format!(
                        "checkpoint `{}` timed out; the delegation is suspended pending a native resume",
                        checkpoint.checkpoint_id
                    )),
                    None,
                    None,
                    None,
                ),
                TimeoutDisposition::Terminate => (
                    "rejected",
                    DelegationExecutionState::Cancelled,
                    Some(format!(
                        "checkpoint `{}` timed out; the delegation was terminated",
                        checkpoint.checkpoint_id
                    )),
                    None,
                    None,
                    None,
                ),
            },
        };

    let receipt = DelegationCheckpointReceipt {
        checkpoint_id: checkpoint.checkpoint_id.clone(),
        request_id: request_id.clone(),
        decision: decision_name.to_string(),
        approval_id,
        native_binding,
        decided_at: now,
        expires_at,
    };
    let decision_event = DelegationLedgerEvent::new(
        format!("ledger:{contract_digest}:checkpoint_decided:{request_id}"),
        now,
        DelegationActor {
            kind: ActorKind::Human,
            id: "operator".into(),
        },
        DelegationEventKind::CheckpointDecided,
        serde_json::json!({
            "execution_key": execution_key,
            "contract_digest": contract_digest,
            "checkpoint_id": checkpoint.checkpoint_id,
            "request_id": request_id,
            "decision": decision_name,
        }),
        receipt.approval_id.clone(),
        Some(checkpoint.checkpoint_id.clone()),
        Some(request_id.clone()),
    );
    let execution = database
        .decide_delegation_checkpoint(
            execution_key,
            receipt.clone(),
            decision_event,
            next_state,
            terminal_reason,
            now,
        )
        .await
        .map_err(|error| error.to_string())?;
    Ok(CheckpointDecisionOutcome {
        execution,
        approved: decision_name == "approved",
    })
}

#[allow(clippy::too_many_arguments)]
async fn request_native_approval(
    contract: &DelegationContract,
    kind: ApprovalKind,
    board_id: Option<String>,
    message: &str,
    stream: &ToolCallEventStream,
    actor: &hkask_types::WebID,
    session_id: &str,
    checkpoint_id: Option<String>,
    request_id: Option<String>,
    supersedes_approval_id: Option<String>,
    interaction_suffix: Option<String>,
    cx: &mut AsyncApp,
) -> Result<(DelegationApproval, NativeApprovalBinding), String> {
    let kind_name = approval_kind_name(kind);
    request_native_decision(
        contract,
        kind,
        board_id,
        message,
        stream,
        actor,
        session_id,
        checkpoint_id,
        request_id,
        supersedes_approval_id,
        interaction_suffix,
        cx,
    )
    .await?
    .ok_or_else(|| {
        format!("delegation {kind_name} approval was rejected or dismissed; no child was created")
    })
}

#[allow(clippy::too_many_arguments)]
async fn request_native_decision(
    contract: &DelegationContract,
    kind: ApprovalKind,
    board_id: Option<String>,
    message: &str,
    stream: &ToolCallEventStream,
    actor: &hkask_types::WebID,
    session_id: &str,
    checkpoint_id: Option<String>,
    request_id: Option<String>,
    supersedes_approval_id: Option<String>,
    interaction_suffix: Option<String>,
    cx: &mut AsyncApp,
) -> Result<Option<(DelegationApproval, NativeApprovalBinding)>, String> {
    let kind_name = approval_kind_name(kind);
    let approve_id = format!("approve_{kind_name}");
    let reject_id = format!("reject_{kind_name}");
    let options = vec![
        acp::PermissionOption::new(
            approve_id.clone(),
            format!("Approve {kind_name}"),
            acp::PermissionOptionKind::AllowOnce,
        ),
        acp::PermissionOption::new(
            reject_id,
            format!("Reject {kind_name}; create no child"),
            acp::PermissionOptionKind::RejectOnce,
        ),
    ];
    let selected = cx
        .update(|cx| {
            stream.prompt_for_decision(
                Some(format!("Delegation {kind_name} approval")),
                Some(message.to_string()),
                options,
                cx,
            )
        })
        .await
        .map_err(|error| error.to_string())?;
    if selected.0.as_ref() != approve_id {
        return Ok(None);
    }

    let interaction_id = format!(
        "{actor}:{}:{}",
        stream.tool_call_id(),
        interaction_suffix.unwrap_or_else(|| kind_name.to_string())
    );
    let approval_id = format!("approval:{interaction_id}");
    let receipt_id = format!("native-receipt:{interaction_id}");
    let now = Utc::now();
    let expires_at = contract
        .approval_ttl_seconds
        .map(|seconds| now + chrono::Duration::seconds(seconds as i64));
    let approval = DelegationApproval::issue(
        contract,
        NativeApprovalDecision {
            approval_id: approval_id.clone(),
            kind,
            decision: ApprovalDecision::Approved,
            board_id,
            task_id: Some(contract.task.reference_id.clone()),
            checkpoint_id,
            request_id,
            approver_id: "operator".into(),
            approved_at: now,
            expires_at,
            supersedes_approval_id,
            receipt_id,
            interaction_id: interaction_id.clone(),
            session_id: session_id.to_string(),
            notes: Some(format!(
                "Native {kind_name} approval for contract {}",
                contract.contract_id
            )),
        },
    )
    .map_err(|error| error.to_string())?;
    Ok(Some((
        approval,
        NativeApprovalBinding {
            approval_id,
            interaction_id,
            session_id: session_id.to_string(),
        },
    )))
}

fn approval_kind_name(kind: ApprovalKind) -> &'static str {
    match kind {
        ApprovalKind::Envelope => "envelope",
        ApprovalKind::Assignment => "assignment",
        ApprovalKind::Checkpoint => "checkpoint",
        ApprovalKind::Resume => "resume",
        ApprovalKind::Export => "export",
        ApprovalKind::Publication => "publication",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract_with_checkpoint(
        timeout_seconds: Option<u64>,
        on_timeout: &str,
    ) -> (DelegationContract, DelegationCheckpoint) {
        let mut contract: DelegationContract = serde_json::from_str(include_str!(
            "../../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
        ))
        .unwrap();
        let checkpoint: DelegationCheckpoint = serde_json::from_value(serde_json::json!({
            "checkpoint_id": "cp-runtime",
            "description": "Approve the read before it runs",
            "consequential": true,
            "required_approver": "human",
            "evidence_required": [],
            "on_timeout": on_timeout,
            "trigger": {
                "kind": "before_tool",
                "tool": {"kind": "builtin", "name": "read_file"},
                "once": true
            },
            "timeout_seconds": timeout_seconds,
        }))
        .unwrap();
        contract.checkpoints = vec![checkpoint.clone()];
        (contract, checkpoint)
    }

    fn execution_for(contract: &DelegationContract, key: &str) -> DelegationExecution {
        let mut execution = DelegationExecution::new(
            key.into(),
            contract.contract_id.clone(),
            contract.digest().unwrap(),
            contract.revision,
            "parent-checkpoint".into(),
            contract.task.reference_id.clone(),
            None,
            "{}".into(),
            Utc::now(),
        );
        execution.state = DelegationExecutionState::Executing;
        execution
    }

    #[gpui::test]
    async fn checkpoint_approval_persists_receipt_and_resumes_execution(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::tests::init_test(cx);
        let (contract, checkpoint) = contract_with_checkpoint(None, "suspend");
        let execution = execution_for(&contract, "exec-checkpoint-approve");
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .unwrap();
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();
        let (stream, mut receiver) = ToolCallEventStream::test_for_actor(
            hkask_types::WebID::for_agent_name("checkpoint-parent"),
        );
        let task = cx.spawn({
            let contract = contract.clone();
            let checkpoint = checkpoint.clone();
            let stream = stream.clone();
            async move |mut cx| {
                request_checkpoint_decision(
                    contract,
                    "exec-checkpoint-approve".into(),
                    checkpoint,
                    "request-approve".into(),
                    stream,
                    &mut cx,
                )
                .await
            }
        });
        let authorization = receiver.expect_authorization().await;
        authorization
            .response
            .send(acp_thread::SelectedPermissionOutcome::new(
                acp::PermissionOptionId::new("approve_checkpoint"),
                acp::PermissionOptionKind::AllowOnce,
            ))
            .unwrap();
        let outcome = task.await.unwrap();
        assert!(outcome.approved);
        assert_eq!(outcome.execution.state, DelegationExecutionState::Executing);
        assert_eq!(outcome.execution.checkpoint_receipts.len(), 1);
        let replay = database
            .verify_delegation_ledger("exec-checkpoint-approve".into())
            .await
            .unwrap();
        assert_eq!(replay.state, DelegationExecutionState::Executing);
    }

    #[gpui::test]
    async fn checkpoint_timeout_suspends_without_silent_continuation(
        cx: &mut gpui::TestAppContext,
    ) {
        crate::tests::init_test(cx);
        let (contract, checkpoint) = contract_with_checkpoint(Some(1), "suspend");
        let execution = execution_for(&contract, "exec-checkpoint-timeout");
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .unwrap();
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();
        let (stream, _receiver) = ToolCallEventStream::test_for_actor(
            hkask_types::WebID::for_agent_name("checkpoint-parent"),
        );
        let task = cx.spawn({
            let contract = contract.clone();
            let checkpoint = checkpoint.clone();
            let stream = stream.clone();
            async move |mut cx| {
                request_checkpoint_decision(
                    contract,
                    "exec-checkpoint-timeout".into(),
                    checkpoint,
                    "request-timeout".into(),
                    stream,
                    &mut cx,
                )
                .await
            }
        });
        cx.run_until_parked();
        let outcome = task.await.unwrap();
        assert!(!outcome.approved);
        assert_eq!(outcome.execution.state, DelegationExecutionState::Suspended);
        let stored = database
            .delegation_execution("exec-checkpoint-timeout".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, DelegationExecutionState::Suspended);
        assert_eq!(stored.checkpoint_receipts.len(), 1);
        assert_eq!(stored.checkpoint_receipts[0].decision, "suspended");
        let replay = database
            .verify_delegation_ledger("exec-checkpoint-timeout".into())
            .await
            .unwrap();
        assert_eq!(replay.state, DelegationExecutionState::Suspended);
    }
}
