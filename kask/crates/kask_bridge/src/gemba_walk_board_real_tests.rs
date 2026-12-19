// test-pattern: cross-seam-contract
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Cross-seam board test over the real kanban tool methods and an in-memory
//! SqliteDriver. The adapter forwards tool requests; it models no kanban state.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::BoardAlertEscalationSink;
use gpui::BackgroundExecutor;
use hkask_ipc_wire::kanban_wire::{KANBAN_SERVER_NAME, is_gemba_walk_board_name};
use hkask_mcp_server::server::McpToolError;
use hkask_storage::HMemStore;
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_tool_invoker::test_support::{InvokeExpectation, check_invoke_result};
use hkask_tool_invoker::{InvokeError, ToolInvoker};
use hkask_types::tool_response::parse_tool_response;
use hkask_types::{InferenceError, McpErrorKind, WebID, WorktreeSpawnPort};
use rmcp::handler::server::wrapper::Parameters;
use serde_json::{Value, json};

use hkask_mcp_kata_kanban::types::*;
use hkask_mcp_kata_kanban::{KanbanServer, KanbanService};

struct NoWorktree;
impl WorktreeSpawnPort for NoWorktree {
    fn create_worktree_thread<'a>(
        &'a self,
        _prompt: &'a str,
        _title: &'a str,
        _worktree_name: Option<&'a str>,
        _base_ref: Option<&'a str>,
        _allowed_tools: &'a [String],
    ) -> Pin<Box<dyn Future<Output = Result<String, InferenceError>> + Send + 'a>> {
        Box::pin(async {
            Err(InferenceError::Connection(
                "no worktree in board test".into(),
            ))
        })
    }
}

fn real_kanban_server() -> Arc<KanbanServer> {
    let driver = SqliteDriver::in_memory_driver();
    let store = HMemStore::from_driver(driver.clone());
    let idempotency = Arc::new(
        hkask_mcp_kata_kanban::idempotency::IdempotencyStore::with_driver(driver)
            .expect("idempotency store"),
    );
    Arc::new(KanbanServer::new(
        WebID::new(),
        KanbanService::new(store),
        Arc::new(NoWorktree),
        idempotency.clone(),
        idempotency,
    ))
}

struct RealKanbanInvoker {
    server: Arc<KanbanServer>,
    executor: BackgroundExecutor,
}

impl ToolInvoker for RealKanbanInvoker {
    fn invoke_tool(
        &self,
        server: &str,
        tool: &str,
        args: Value,
    ) -> gpui::Task<Result<String, InvokeError>> {
        if server != KANBAN_SERVER_NAME {
            return gpui::Task::ready(Err(InvokeError::Failed {
                message: format!("wrong server: {server}"),
                kind: None,
            }));
        }
        let kanban = self.server.clone();
        let tool = tool.to_owned();
        self.executor.spawn(async move {
            // Forward the caller's JSON to the actual MCP tool, not a test
            // implementation of board creation, listing or transitions.
            macro_rules! forward {
                ($request:ty, $method:ident) => {{
                    let request: $request =
                        serde_json::from_value(args).map_err(|error| InvokeError::Failed {
                            message: error.to_string(),
                            kind: None,
                        })?;
                    kanban.$method(Parameters(request)).await
                }};
            }

            let result: Result<String, McpToolError> = match tool.as_str() {
                "kanban_board_list" => forward!(BoardListRequest, kanban_board_list),
                "kanban_board_create" => forward!(BoardCreateRequest, kanban_board_create),
                "kanban_task_list" => forward!(TaskListRequest, kanban_task_list),
                "kanban_task_create" => forward!(TaskCreateRequest, kanban_task_create),
                "kanban_task_comment" => forward!(TaskCommentRequest, kanban_task_comment),
                "kanban_task_move" => forward!(TaskMoveRequest, kanban_task_move),
                other => {
                    return Err(InvokeError::Failed {
                        message: format!("unexpected tool: {other}"),
                        kind: None,
                    });
                }
            };
            result.map_err(|error| {
                let kind = error.kind;
                InvokeError::Failed {
                    message: error.to_string(),
                    kind: Some(kind),
                }
            })
        })
    }
}

fn tool_content(result: Result<String, McpToolError>) -> Value {
    parse_tool_response(&result.expect("real kanban tool call")).expect("tool content envelope")
}

async fn assert_task_move_error(
    cx: &mut gpui::TestAppContext,
    case: &'static str,
    task_id: &'static str,
    kind: McpErrorKind,
    message: &'static str,
) {
    let invoker = RealKanbanInvoker {
        server: real_kanban_server(),
        executor: cx.background_executor.clone(),
    };
    let result = invoker
        .invoke_tool(
            KANBAN_SERVER_NAME,
            "kanban_task_move",
            json!({"task_id": task_id, "target_status": "ready"}),
        )
        .await;
    let _ = check_invoke_result(
        case,
        "kanban_task_move",
        &InvokeExpectation::Failure {
            kind,
            message_contains: Some(message),
        },
        result,
    );
}

/// expect: "A malformed task id crosses the real adapter as invalid_argument" [P9]
#[gpui::test]
async fn malformed_task_id_preserves_invalid_argument(cx: &mut gpui::TestAppContext) {
    assert_task_move_error(
        cx,
        "malformed task id",
        "not a task id",
        McpErrorKind::InvalidArgument,
        "invalid task_id",
    )
    .await;
}

/// expect: "A well-formed but absent task id crosses the real adapter as not_found" [P9]
#[gpui::test]
async fn absent_task_id_preserves_not_found(cx: &mut gpui::TestAppContext) {
    assert_task_move_error(
        cx,
        "absent task",
        "00000000-0000-0000-0000-000000000000",
        McpErrorKind::NotFound,
        "task not found",
    )
    .await;
}

/// expect: "One real board keeps a persisting alert on one card without
/// repeat comments through self-recovery; only verification moves its card to
/// Done" [P9]
#[gpui::test]
async fn alert_to_real_board_persists_recovers_and_requires_verification(
    cx: &mut gpui::TestAppContext,
) {
    use hkask_regulation::AlertEscalationSink;

    let server = real_kanban_server();
    let invoker: Arc<dyn ToolInvoker> = Arc::new(RealKanbanInvoker {
        server: server.clone(),
        executor: cx.background_executor.clone(),
    });
    let sink = BoardAlertEscalationSink::new(invoker);
    let now = chrono::Utc::now();
    let trigger: hkask_regulation::Signal = serde_json::from_value(json!({
        "source": "cybernetics", "metric": "tool_reliability", "value": 0.4,
        "set_point": 0.8, "timestamp": now,
    }))
    .expect("trigger");
    let recovered: hkask_regulation::Signal = serde_json::from_value(json!({
        "source": "cybernetics", "metric": "tool_reliability", "value": 0.95,
        "set_point": 0.8, "timestamp": now,
    }))
    .expect("recovery");
    let first = sink
        .try_persist_alert(
            "degraded — value 40",
            0.5,
            &json!({"recovery_signal": trigger}).to_string(),
        )
        .await
        .expect("new alert");
    let task_id = match first {
        hkask_regulation::AlertDeliveryOutcome::Confirmed(Some(id)) => id,
        other => panic!("new alert must create a card: {other:?}"),
    };
    assert_eq!(
        sink.try_persist_alert("degraded — value 30", 0.5, "{}")
            .await
            .expect("persisting condition"),
        hkask_regulation::AlertDeliveryOutcome::Confirmed(None)
    );
    assert_eq!(
        sink.try_persist_alert("degraded — value 30", 0.5, "{}")
            .await
            .expect("identical tick"),
        hkask_regulation::AlertDeliveryOutcome::Confirmed(None)
    );
    assert_eq!(
        sink.try_persist_alert("degraded — value 20", 0.5, "{}")
            .await
            .expect("changed observation"),
        hkask_regulation::AlertDeliveryOutcome::Confirmed(None)
    );
    let boards = tool_content(
        server
            .kanban_board_list(Parameters(BoardListRequest {}))
            .await,
    );
    let matches: Vec<&Value> = boards["boards"]
        .as_array()
        .expect("boards")
        .iter()
        .filter(|board| board["name"].as_str().is_some_and(is_gemba_walk_board_name))
        .collect();
    assert_eq!(matches.len(), 1, "one review board, not one per alert");
    let board_id = matches[0]["board_id"].as_str().expect("board id");
    let tasks = tool_content(
        server
            .kanban_task_list(Parameters(TaskListRequest {
                board_id: board_id.to_string(),
                status: None,
                view: Some("full".into()),
            }))
            .await,
    );
    assert_eq!(tasks["tasks"].as_array().expect("tasks").len(), 1);
    assert_eq!(sink.awaiting_review_count().await.expect("status count"), 1);
    tool_content(
        server
            .kanban_task_create(Parameters(TaskCreateRequest {
                board_id: board_id.to_string(),
                title: "Skill change proposal".into(),
                description: Some("Proposal evidence and verification criteria".into()),
                criteria: None,
                advances: Vec::new(),
                idempotency_key: None,
            }))
            .await,
    );
    assert_eq!(
        sink.awaiting_review_count()
            .await
            .expect("alert plus proposal"),
        2
    );
    let comments = tool_content(
        server
            .kanban_task_comments_since(Parameters(
                serde_json::from_value(json!({ "task_id": task_id, "since_index": 0 }))
                    .expect("comments request"),
            ))
            .await,
    );
    let repeat_comments = comments["comments"].as_array().expect("comments");
    assert!(
        repeat_comments.is_empty(),
        "a persisting condition adds no repeat comment before recovery"
    );

    sink.reconcile(std::slice::from_ref(&recovered), &[])
        .await
        .expect("self-recovery");
    let review = tool_content(
        server
            .kanban_task_list(Parameters(TaskListRequest {
                board_id: board_id.to_string(),
                status: Some("review".into()),
                view: Some("full".into()),
            }))
            .await,
    );
    assert_eq!(review["tasks"].as_array().expect("review cards").len(), 1);
    let comments = tool_content(
        server
            .kanban_task_comments_since(Parameters(
                serde_json::from_value(json!({ "task_id": task_id, "since_index": 0 }))
                    .expect("comments request"),
            ))
            .await,
    );
    assert!(
        comments["comments"]
            .as_array()
            .expect("comments")
            .iter()
            .any(|comment| comment["body"]
                .as_str()
                .is_some_and(|body| body.contains("Self-recovered")))
    );
    // A fresh bad observation invalidates an unverified recovery. The
    // existing card must leave Review, not invite a stale Done verdict.
    assert_eq!(
        sink.try_persist_alert("degraded — recurrence after recovery", 0.5, "{}")
            .await
            .expect("recurrence"),
        hkask_regulation::AlertDeliveryOutcome::Confirmed(None)
    );
    let in_progress = tool_content(
        server
            .kanban_task_list(Parameters(TaskListRequest {
                board_id: board_id.to_string(),
                status: Some("in_progress".into()),
                view: Some("full".into()),
            }))
            .await,
    );
    assert_eq!(
        in_progress["tasks"]
            .as_array()
            .expect("reopened cards")
            .len(),
        1,
        "a fresh degradation must remove the card from Review"
    );
    sink.reconcile(&[recovered], &[])
        .await
        .expect("recovered again");
    assert!(
        server
            .kanban_task_move(Parameters(TaskMoveRequest {
                task_id: task_id.clone(),
                target_status: "done".into(),
            }))
            .await
            .is_err(),
        "ordinary move cannot bypass verification"
    );
    let verified = tool_content(
        server
            .kanban_task_verify(Parameters(
                serde_json::from_value(json!({
                    "task_id": task_id, "evidence": "Reviewer checked the recovered observation",
                }))
                .expect("verify request"),
            ))
            .await,
    );
    assert_eq!(verified["new_status"], "done");
    assert_eq!(
        sink.awaiting_review_count()
            .await
            .expect("after verification"),
        1
    );
}
