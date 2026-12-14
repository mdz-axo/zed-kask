//! Native human approval for bounded durable delegation.

use super::goal_tools::NativeGoalHost;
use crate::ToolCallEventStream;
use agent_client_protocol::v2::schema as acp;
use chrono::Utc;
use gpui::AsyncApp;
use hkask_kata_kanban::{
    ApprovalDecision, ApprovalKind, ApprovedDelegation, DelegationApproval, DelegationContract,
    ManagementMode, NativeApprovalBinding, NativeApprovalDecision, NetworkPolicy,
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
pub async fn approve_delegation(
    contract: DelegationContract,
    stream: ToolCallEventStream,
    host: Arc<dyn NativeGoalHost>,
    cx: &mut AsyncApp,
) -> Result<ApprovedDelegation, String> {
    contract.validate().map_err(|error| error.to_string())?;
    if !contract.checkpoints.is_empty() {
        return Err(
            "Phase 2A does not support delegation checkpoints; no child was created".into(),
        );
    }
    if !contract.authority.write_paths.is_empty()
        || contract.authority.network != NetworkPolicy::Disabled
    {
        return Err(
            "Phase 2A supports only read-only, network-disabled delegation; no child was created"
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
        let kind_name = approval_kind_name(*kind);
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
                    Some(prepared.message.clone()),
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
            &contract,
            NativeApprovalDecision {
                approval_id: approval_id.clone(),
                kind: *kind,
                decision: ApprovalDecision::Approved,
                board_id: Some(prepared.board_id.clone()),
                task_id: Some(contract.task.reference_id.clone()),
                checkpoint_id: None,
                request_id: None,
                approver_id: "operator".into(),
                approved_at: Utc::now(),
                expires_at: None,
                supersedes_approval_id: None,
                receipt_id,
                interaction_id: interaction_id.clone(),
                session_id: session_id.clone(),
                notes: Some(format!(
                    "Native {kind_name} approval for contract {}",
                    contract.contract_id
                )),
            },
        )
        .map_err(|error| error.to_string())?;
        approvals.push(approval);
        native_bindings.push(NativeApprovalBinding {
            approval_id,
            interaction_id,
            session_id: session_id.clone(),
        });
    }

    let approved = ApprovedDelegation {
        contract,
        approvals,
        native_bindings,
    };
    approved.validate().map_err(|error| error.to_string())?;
    Ok(approved)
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
