//! Async runtime enforcement for durable delegations.
//!
//! The synchronous policy lives in `delegation_boundary`; this module is the
//! bridge to the durable execution row, native checkpoint prompts, and the
//! live thread. Every consequential tool call passes through
//! [`authorize_tool_action`] before `tool.run` is invoked.

use chrono::Utc;
use gpui::{AsyncApp, WeakEntity};
use hkask_kata_kanban::{ActorKind, DelegationActor, DelegationCheckpoint, DelegationToolIdentity};

use crate::delegation_boundary::{DelegationProjectRoot, DelegationRuntime, ToolBoundaryRequest};
use crate::delegation_ledger::{
    DelegationActionRecord, DelegationActionReservation, DelegationEventKind, DelegationExecution,
    DelegationExecutionState, DelegationLedgerEvent,
};
use crate::thread::{Thread, ToolCallEventStream};

pub(crate) struct ToolActionPermit {
    pub(crate) runtime: DelegationRuntime,
    pub(crate) action: DelegationActionRecord,
}

pub(crate) fn runtime_event(
    execution: &DelegationExecution,
    event_id: String,
    kind: DelegationEventKind,
    payload: serde_json::Value,
    approval_id: Option<String>,
    checkpoint_id: Option<String>,
    request_id: Option<String>,
) -> DelegationLedgerEvent {
    let mut payload = payload;
    payload["execution_key"] = serde_json::Value::String(execution.execution_key.clone());
    payload["contract_digest"] = serde_json::Value::String(execution.contract_digest.clone());
    DelegationLedgerEvent::new(
        event_id,
        Utc::now(),
        DelegationActor {
            kind: ActorKind::NativeHost,
            id: "delegation-runtime".into(),
        },
        kind,
        payload,
        approval_id,
        checkpoint_id,
        request_id,
    )
}

pub(crate) fn checkpoint_is_satisfied(
    execution: &DelegationExecution,
    checkpoint: &DelegationCheckpoint,
    now: chrono::DateTime<Utc>,
) -> bool {
    execution.checkpoint_receipts.iter().any(|receipt| {
        receipt.checkpoint_id == checkpoint.checkpoint_id
            && receipt.decision == "approved"
            && receipt.expires_at.is_none_or(|expires_at| expires_at > now)
    })
}

fn manual_checkpoint_for_tool(
    runtime: &DelegationRuntime,
    tool_name: &str,
) -> Option<DelegationCheckpoint> {
    if tool_name != "ask_user" {
        return None;
    }
    let now = Utc::now();
    runtime
        .approved
        .contract
        .checkpoints
        .iter()
        .find(|checkpoint| {
            matches!(
                checkpoint.trigger,
                hkask_kata_kanban::CheckpointTrigger::Manual
            ) && !checkpoint_is_satisfied(&runtime.execution, checkpoint, now)
        })
        .cloned()
}

fn before_tool_checkpoint(
    runtime: &DelegationRuntime,
    tool_name: &str,
) -> Option<DelegationCheckpoint> {
    let now = Utc::now();
    runtime
        .approved
        .contract
        .checkpoints
        .iter()
        .find(|checkpoint| {
            let DelegationCheckpoint {
                trigger: hkask_kata_kanban::CheckpointTrigger::BeforeTool { tool, once },
                ..
            } = checkpoint
            else {
                return false;
            };
            let matches_tool = matches!(
                tool,
                DelegationToolIdentity::Builtin { name } if name == tool_name
            );
            if !matches_tool {
                return false;
            }
            // `once` checkpoints are satisfied by an unexpired approval.
            // A checkpoint without `once` is requested for every matching
            // tool call.
            !*once || !checkpoint_is_satisfied(&runtime.execution, checkpoint, now)
        })
        .cloned()
}

pub(crate) fn before_completion_checkpoint(
    runtime: &DelegationRuntime,
) -> Option<DelegationCheckpoint> {
    runtime
        .approved
        .contract
        .checkpoints
        .iter()
        .find(|checkpoint| {
            matches!(
                checkpoint.trigger,
                hkask_kata_kanban::CheckpointTrigger::BeforeCompletion
            )
        })
        .filter(|checkpoint| {
            let request_id = completion_request_id(&runtime.execution, checkpoint);
            !runtime
                .execution
                .checkpoint_receipts
                .iter()
                .any(|receipt| receipt.request_id == request_id)
        })
        .cloned()
}

pub(crate) fn completion_request_id(
    execution: &DelegationExecution,
    checkpoint: &DelegationCheckpoint,
) -> String {
    format!(
        "checkpoint:{}:{}:completion",
        checkpoint.checkpoint_id, execution.run_index
    )
}

pub(crate) fn before_tool_request_id(
    execution: &DelegationExecution,
    checkpoint: &DelegationCheckpoint,
    tool_use_id: &str,
) -> String {
    format!(
        "checkpoint:{}:{}:{tool_use_id}",
        checkpoint.checkpoint_id, execution.run_index
    )
}

fn update_thread_runtime(
    thread: &WeakEntity<Thread>,
    runtime: &DelegationRuntime,
    cx: &mut AsyncApp,
) {
    let runtime = runtime.clone();
    let _ = thread.update(cx, |thread, _cx| {
        if let Some(current) = thread.kask.delegation_runtime_mut().as_mut() {
            *current = runtime;
        }
    });
}

pub(crate) async fn record_tool_denied(
    execution: &DelegationExecution,
    tool_name: &str,
    tool_use_id: &str,
    reason: &str,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let now = Utc::now();
    let event = runtime_event(
        execution,
        format!(
            "ledger:{}:tool_denied:{}:{}:{}",
            execution.contract_digest,
            execution.run_index,
            tool_use_id,
            now.timestamp_nanos_opt().unwrap_or_default()
        ),
        DelegationEventKind::ToolDenied,
        serde_json::json!({
            "tool_name": tool_name,
            "tool_use_id": tool_use_id,
            "reason": reason,
        }),
        None,
        None,
        None,
    );
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    database
        .append_delegation_event(event)
        .await
        .map_err(|error| error.to_string())?;
    Ok(())
}

pub(crate) async fn persist_runtime(
    runtime: &DelegationRuntime,
    cx: &mut AsyncApp,
) -> Result<DelegationExecution, String> {
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    database
        .merge_delegation_runtime(runtime.execution.clone())
        .await
        .map_err(|error| error.to_string())
}

/// Authorize one tool call at the native boundary. The caller must not invoke
/// the tool until this returns a permit.
pub(crate) async fn authorize_tool_action(
    thread: WeakEntity<Thread>,
    mut runtime: DelegationRuntime,
    tool_name: String,
    tool_use_id: String,
    input: serde_json::Value,
    roots: Vec<DelegationProjectRoot>,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<ToolActionPermit, String> {
    if let Err(reason) = runtime.is_tool_execution_allowed() {
        return Err(reason);
    }
    let boundary = ToolBoundaryRequest::for_builtin_tool(&tool_name, &input)?;
    if let Err(reason) = runtime.policy.check_tool(&boundary, &roots) {
        if let Err(error) =
            record_tool_denied(&runtime.execution, &tool_name, &tool_use_id, &reason, cx).await
        {
            // The denial itself is returned to the caller; the ledger write
            // is the durable record of it, so a persistence failure must not
            // disappear silently.
            log::warn!(
                "failed to record denied tool call {tool_name} in the delegation ledger: {error}"
            );
        }
        return Err(reason);
    }

    if let Some(checkpoint) = before_tool_checkpoint(&runtime, &tool_name)
        .or_else(|| manual_checkpoint_for_tool(&runtime, &tool_name))
    {
        let request_id = before_tool_request_id(&runtime.execution, &checkpoint, &tool_use_id);
        let outcome = crate::tools::delegation_approval::request_checkpoint_decision(
            runtime.approved.contract.clone(),
            runtime.execution.execution_key.clone(),
            checkpoint.clone(),
            request_id,
            stream,
            cx,
        )
        .await?;
        runtime.execution = outcome.execution;
        update_thread_runtime(&thread, &runtime, cx);
        if !outcome.approved || runtime.execution.state != DelegationExecutionState::Executing {
            return Err(runtime
                .execution
                .terminal_receipt_json
                .clone()
                .unwrap_or_else(|| {
                    format!(
                        "checkpoint `{}` did not approve continuation; no tool was run",
                        checkpoint.checkpoint_id
                    )
                }));
        }
    }

    let now = Utc::now();
    let action_id = format!(
        "action:{}:{}:{tool_use_id}",
        runtime.execution.execution_key, runtime.execution.run_index
    );
    let action = DelegationActionRecord {
        execution_key: runtime.execution.execution_key.clone(),
        action_id: action_id.clone(),
        run_index: runtime.execution.run_index,
        tool_name: tool_name.clone(),
        tool_use_id: tool_use_id.clone(),
        state: "dispatched".into(),
        result_json: None,
        created_at: now,
        updated_at: now,
    };
    let dispatch_event = runtime_event(
        &runtime.execution,
        format!(
            "ledger:{}:action_dispatched:{action_id}",
            runtime.execution.contract_digest
        ),
        DelegationEventKind::ActionDispatched,
        serde_json::json!({
            "action_id": action_id,
            "tool_name": tool_name,
            "tool_use_id": tool_use_id,
            "run_index": runtime.execution.run_index,
        }),
        None,
        None,
        None,
    );
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    let reservation = database
        .reserve_delegation_action(
            action.clone(),
            dispatch_event,
            runtime.limits().max_actions,
            now,
        )
        .await
        .map_err(|error| error.to_string())?;
    match reservation {
        DelegationActionReservation::Reserved { execution } => {
            runtime.execution = execution;
            update_thread_runtime(&thread, &runtime, cx);
            Ok(ToolActionPermit { runtime, action })
        }
        DelegationActionReservation::Duplicate { action } => Err(format!(
            "duplicate tool action `{}` was not re-executed; its prior outcome is `{}`",
            action.action_id, action.state
        )),
        DelegationActionReservation::Refused { reason, .. } => Err(reason),
        DelegationActionReservation::BudgetExhausted { execution, reason } => {
            runtime.execution = execution;
            update_thread_runtime(&thread, &runtime, cx);
            Err(reason)
        }
    }
}

pub(crate) async fn complete_tool_action(
    mut permit: ToolActionPermit,
    tool_name: &str,
    tool_use_id: &str,
    is_error: bool,
    result_json: serde_json::Value,
    cx: &mut AsyncApp,
) -> Result<(), String> {
    let now = Utc::now();
    permit.action.state = if is_error {
        "completed_error"
    } else {
        "completed"
    }
    .into();
    permit.action.result_json = Some(result_json.to_string());
    permit.action.updated_at = now;
    let event = runtime_event(
        &permit.runtime.execution,
        format!(
            "ledger:{}:action_completed:{}",
            permit.runtime.execution.contract_digest, permit.action.action_id
        ),
        DelegationEventKind::ActionCompleted,
        serde_json::json!({
            "action_id": permit.action.action_id,
            "tool_name": tool_name,
            "tool_use_id": tool_use_id,
            "is_error": is_error,
        }),
        None,
        None,
        None,
    );
    let database = cx
        .update(|cx| crate::db::ThreadsDatabase::connect(cx))
        .await
        .map_err(|error| error.to_string())?;
    database
        .complete_delegation_action(permit.action, event)
        .await
        .map_err(|error| error.to_string())
}

pub(crate) async fn request_completion_checkpoint(
    mut runtime: DelegationRuntime,
    checkpoint: DelegationCheckpoint,
    stream: ToolCallEventStream,
    cx: &mut AsyncApp,
) -> Result<(DelegationRuntime, bool), String> {
    let request_id = completion_request_id(&runtime.execution, &checkpoint);
    let outcome = crate::tools::delegation_approval::request_checkpoint_decision(
        runtime.approved.contract.clone(),
        runtime.execution.execution_key.clone(),
        checkpoint,
        request_id,
        stream,
        cx,
    )
    .await?;
    runtime.execution = outcome.execution;
    Ok((runtime, outcome.approved))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delegation_boundary::DelegationBoundaryPolicy;
    use futures::FutureExt as _;

    fn checkpoint(
        trigger: hkask_kata_kanban::CheckpointTrigger,
        once: bool,
    ) -> DelegationCheckpoint {
        let mut checkpoint: DelegationCheckpoint = serde_json::from_value(serde_json::json!({
            "checkpoint_id": "cp",
            "description": "test",
            "consequential": true,
            "required_approver": "human",
            "evidence_required": [],
            "on_timeout": "suspend",
            "trigger": trigger,
        }))
        .unwrap();
        if let hkask_kata_kanban::CheckpointTrigger::BeforeTool { once: value, .. } =
            &mut checkpoint.trigger
        {
            *value = once;
        }
        checkpoint
    }

    #[test]
    fn manual_checkpoints_are_requested_through_ask_user() {
        let mut contract: hkask_kata_kanban::DelegationContract = serde_json::from_str(
            include_str!(
                "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
            ),
        )
        .unwrap();
        contract.checkpoints = serde_json::from_value(serde_json::json!([{
            "checkpoint_id": "cp-manual",
            "description": "manual gate",
            "consequential": true,
            "required_approver": "human",
            "evidence_required": [],
            "on_timeout": "suspend"
        }]))
        .unwrap();
        let execution = DelegationExecution::new(
            "execution".into(),
            contract.contract_id.clone(),
            contract.digest().unwrap(),
            contract.revision,
            "parent".into(),
            contract.task.reference_id.clone(),
            None,
            "{}".into(),
            Utc::now(),
        );
        let runtime = DelegationRuntime::new(
            execution,
            hkask_kata_kanban::ApprovedDelegation {
                contract,
                approvals: Vec::new(),
                native_bindings: Vec::new(),
            },
        )
        .unwrap();
        assert!(manual_checkpoint_for_tool(&runtime, "read_file").is_none());
        assert!(
            manual_checkpoint_for_tool(&runtime, "ask_user").is_some(),
            "manual checkpoints use the human-facing ask_user path"
        );
    }

    #[test]
    fn checkpoint_satisfaction_requires_unexpired_approval() {
        let execution = DelegationExecution::new(
            "execution".into(),
            "contract".into(),
            "digest".into(),
            1,
            "parent".into(),
            "task".into(),
            None,
            "{}".into(),
            Utc::now(),
        );
        let cp = checkpoint(hkask_kata_kanban::CheckpointTrigger::Manual, true);
        assert!(!checkpoint_is_satisfied(&execution, &cp, Utc::now()));
    }

    #[gpui::test]
    async fn network_policy_denies_unapproved_hosts_at_sandbox_seam(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        let (mut stream, _receiver) = ToolCallEventStream::test_for_actor(
            hkask_types::WebID::for_agent_name("network-parent"),
        );
        let policy = DelegationBoundaryPolicy {
            read_paths: Vec::new(),
            write_paths: Vec::new(),
            network: hkask_kata_kanban::NetworkPolicy::Allowlisted,
            network_allowlist: vec![http_proxy::HostPattern::parse("*.example.com").unwrap()],
        };
        stream.set_delegation_network_policy(policy);
        let request = crate::sandboxing::SandboxRequest {
            network: crate::sandboxing::NetworkRequest::Hosts(vec![
                http_proxy::HostPattern::parse("evil.test").unwrap(),
            ]),
            ..Default::default()
        };
        let result = cx.update(|cx| stream.authorize_sandbox(request, String::new(), cx));
        let result = result
            .now_or_never()
            .expect("an allowlist denial must be immediate");
        assert!(result.is_err(), "unapproved host must be denied");

        let any_host = crate::sandboxing::SandboxRequest {
            network: crate::sandboxing::NetworkRequest::AnyHost,
            ..Default::default()
        };
        let result = cx.update(|cx| stream.authorize_sandbox(any_host, String::new(), cx));
        assert!(
            result
                .now_or_never()
                .expect("an arbitrary-host denial must be immediate")
                .is_err()
        );
    }

    #[gpui::test]
    async fn tool_boundary_denies_paths_and_enforces_action_budget(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        let dir = tempfile::tempdir().unwrap();
        let allowed_dir = dir.path().join("allowed");
        let outside_dir = dir.path().join("outside");
        std::fs::create_dir_all(&allowed_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(allowed_dir.join("file.txt"), "ok").unwrap();
        std::fs::write(outside_dir.join("secret.txt"), "no").unwrap();

        let mut contract: hkask_kata_kanban::DelegationContract = serde_json::from_str(
            include_str!(
                "../../../kask/registry/evals/kanban-task-management/delegation/stage-a/base/contract.co-managed.json"
            ),
        )
        .unwrap();
        contract.authority.tools = vec![DelegationToolIdentity::Builtin {
            name: "read_file".into(),
        }];
        contract.authority.read_paths = vec![allowed_dir.to_string_lossy().to_string()];
        contract.resources.max_actions = 1;
        let digest = contract.digest().unwrap();
        let mut execution = DelegationExecution::new(
            "exec-runtime-boundary".into(),
            contract.contract_id.clone(),
            digest,
            contract.revision,
            "parent-runtime".into(),
            contract.task.reference_id.clone(),
            None,
            "{}".into(),
            Utc::now(),
        );
        execution.state = DelegationExecutionState::Executing;
        let database = cx
            .update(|cx| crate::db::ThreadsDatabase::connect(cx))
            .await
            .unwrap();
        database
            .insert_delegation_execution(execution.clone())
            .await
            .unwrap();
        let runtime = DelegationRuntime::new(
            execution,
            hkask_kata_kanban::ApprovedDelegation {
                contract,
                approvals: Vec::new(),
                native_bindings: Vec::new(),
            },
        )
        .unwrap();
        let roots = vec![DelegationProjectRoot {
            name: "root".into(),
            path: dir.path().to_path_buf(),
        }];
        let (stream, _receiver) = ToolCallEventStream::test_for_actor(
            hkask_types::WebID::for_agent_name("runtime-parent"),
        );
        let mut async_cx = cx.to_async();

        let denied = authorize_tool_action(
            WeakEntity::new_invalid(),
            runtime.clone(),
            "read_file".into(),
            "tool-denied".into(),
            serde_json::json!({"path": outside_dir.join("secret.txt").to_string_lossy()}),
            roots.clone(),
            stream.clone(),
            &mut async_cx,
        )
        .await;
        assert!(
            denied.is_err(),
            "a path outside the read roots must be denied"
        );

        let permit = authorize_tool_action(
            WeakEntity::new_invalid(),
            runtime,
            "read_file".into(),
            "tool-allowed-1".into(),
            serde_json::json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
            roots.clone(),
            stream.clone(),
            &mut async_cx,
        )
        .await
        .expect("first allowed action reserves the budget");
        assert_eq!(permit.runtime.execution.actions, 1);

        let exhausted = authorize_tool_action(
            WeakEntity::new_invalid(),
            permit.runtime,
            "read_file".into(),
            "tool-allowed-2".into(),
            serde_json::json!({"path": allowed_dir.join("file.txt").to_string_lossy()}),
            roots,
            stream,
            &mut async_cx,
        )
        .await;
        assert!(exhausted.is_err(), "the second action exceeds max_actions");
        let stored = database
            .delegation_execution("exec-runtime-boundary".into())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.state, DelegationExecutionState::BudgetExhausted);
        assert_eq!(stored.actions, 1);
    }
}
