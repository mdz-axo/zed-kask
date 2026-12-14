//! Native human approval for bounded durable delegation.

use super::goal_tools::NativeGoalHost;
use crate::ToolCallEventStream;
use crate::delegation_ledger::{DelegationEventKind, DelegationLedgerEvent};
use agent_client_protocol::v2::schema as acp;
use chrono::Utc;
use gpui::AsyncApp;
use hkask_kata_kanban::{
    ActorKind, ApprovalDecision, ApprovalKind, ApprovedDelegation, DelegationActor,
    DelegationApproval, DelegationApprovalRevocation, DelegationContract, ManagementMode,
    NativeApprovalBinding, NativeApprovalDecision, NativeRevocationDecision, NetworkPolicy,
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
    if !contract.checkpoints.is_empty() {
        return Err(
            "Phase 2B first slice does not support delegation checkpoints; no child was created"
                .into(),
        );
    }
    if !contract.authority.write_paths.is_empty()
        || contract.authority.network != NetworkPolicy::Disabled
    {
        return Err(
            "Phase 2B first slice supports only read-only, network-disabled delegation; no child was created"
                .into(),
        );
    }
    let actor = stream.calling_actor().ok_or_else(|| {
        "Native delegation approval requires a host-authenticated thread".to_string()
    })?;
    let session_id = stream
        .calling_session_id()
        .ok_or_else(|| "Native delegation approval requires a captured session".to_string())?
        .to_string();
    let prepared = host.prepare_delegation(actor, &contract)?;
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
        cx.update(|cx| environment.cancel_subagent(acp::SessionId::new(child), cx))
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
        return Err(format!(
            "delegation {kind_name} approval was rejected or dismissed; no child was created"
        ));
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
    Ok((
        approval,
        NativeApprovalBinding {
            approval_id,
            interaction_id,
            session_id: session_id.to_string(),
        },
    ))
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
