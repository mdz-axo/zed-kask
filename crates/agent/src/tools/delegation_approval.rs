//! Native human approval for bounded durable delegation.

use super::goal_tools::NativeGoalHost;
use crate::ToolCallEventStream;
use agent_client_protocol::v2::schema as acp;
use chrono::Utc;
use gpui::AsyncApp;
use hkask_kata_kanban::{
    ActorKind, ApprovalDecision, ApprovalKind, ApprovedDelegation, DelegationActor,
    DelegationApproval, DelegationContract, ManagementMode, NativeApprovalBinding,
    NativeApprovalDecision, NetworkPolicy,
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
            &prepared.board_id,
            &prepared.message,
            &stream,
            &actor,
            &session_id,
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

#[allow(clippy::too_many_arguments)]
async fn request_native_approval(
    contract: &DelegationContract,
    kind: ApprovalKind,
    board_id: &str,
    message: &str,
    stream: &ToolCallEventStream,
    actor: &hkask_types::WebID,
    session_id: &str,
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

    let interaction_id = format!("{actor}:{}:{kind_name}", stream.tool_call_id());
    let approval_id = format!("approval:{interaction_id}");
    let receipt_id = format!("native-receipt:{interaction_id}");
    let approval = DelegationApproval::issue(
        contract,
        NativeApprovalDecision {
            approval_id: approval_id.clone(),
            kind,
            decision: ApprovalDecision::Approved,
            board_id: Some(board_id.to_string()),
            task_id: Some(contract.task.reference_id.clone()),
            checkpoint_id: None,
            request_id: None,
            approver_id: "operator".into(),
            approved_at: Utc::now(),
            expires_at: None,
            supersedes_approval_id: None,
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
