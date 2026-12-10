//! Gate-summary pins for the algedonic review's ALG-2/ALG-3 gates.
//!
//! The gates are pure functions of board state; the summary tool computes
//! their env server-side so no caller has to collate task rows. These tests
//! pin the summary against the full task listing (the oracle): status counts
//! must equal a count over `kanban_task_list view=full`, reserved tasks must
//! be counted (unlike the compact view), and open-task activity must match
//! the presence of comments.

#![cfg(test)]

use hkask_mcp_kata_kanban::KanbanServer;
use hkask_mcp_kata_kanban::types::*;
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_types::WebID;
use rmcp::handler::server::wrapper::Parameters;

use hkask_mcp_kata_kanban::test_support::make_server_shared_idempotency;
use hkask_mcp_test_support::parse_envelope as parse;

fn make_server() -> KanbanServer {
    make_server_shared_idempotency(SqliteDriver::in_memory_driver(), WebID::new())
}

async fn create_board(server: &KanbanServer, name: &str) -> String {
    let out = server
        .kanban_board_create(Parameters(BoardCreateRequest {
            name: name.to_string(),
            columns: None,
            idempotency_key: None,
            done_requires_verification: None,
        }))
        .await
        .expect("board create ok");
    parse(&out)["board_id"]
        .as_str()
        .expect("board_id in response")
        .to_string()
}

async fn create_task(server: &KanbanServer, board_id: &str, title: &str) -> String {
    let out = server
        .kanban_task_create(Parameters(TaskCreateRequest {
            board_id: board_id.to_string(),
            title: title.to_string(),
            description: None,
            criteria: None,
            advances: Vec::new(),
            idempotency_key: None,
        }))
        .await
        .expect("task create ok");
    parse(&out)["task_id"]
        .as_str()
        .expect("task_id in response")
        .to_string()
}

async fn move_task(server: &KanbanServer, task_id: &str, target: &str) {
    let out = server
        .kanban_task_move(Parameters(TaskMoveRequest {
            task_id: task_id.to_string(),
            target_status: target.to_string(),
        }))
        .await
        .expect("move ok");
    parse(&out);
}

async fn comment_task(server: &KanbanServer, task_id: &str, body: &str) {
    let out = server
        .kanban_task_comment(Parameters(TaskCommentRequest {
            task_id: task_id.to_string(),
            body: body.to_string(),
        }))
        .await
        .expect("comment ok");
    parse(&out);
}

async fn set_reserved(server: &KanbanServer, task_id: &str) {
    let out = server
        .kanban_task_update(Parameters(TaskUpdateRequest {
            task_id: task_id.to_string(),
            title: None,
            description: None,
            criteria: None,
            priority: None,
            labels: None,
            advances: None,
            reserved: Some(true),
        }))
        .await
        .expect("reserve ok");
    parse(&out);
}

async fn gate_summary(server: &KanbanServer) -> serde_json::Value {
    let out = server
        .kanban_board_gate_summary(Parameters(BoardGateSummaryRequest {}))
        .await
        .expect("gate summary ok");
    parse(&out)
}

/// Count statuses from the full task listing — the oracle the summary must
/// match. This is the collation the tool exists to remove from callers;
/// here it is the test's independent check.
async fn full_status_counts(server: &KanbanServer, board_id: &str) -> serde_json::Value {
    let out = server
        .kanban_task_list(Parameters(TaskListRequest {
            board_id: board_id.to_string(),
            status: None,
            view: Some("full".into()),
        }))
        .await
        .expect("full list ok");
    let value = parse(&out);
    let mut counts = serde_json::json!({
        "backlog": 0,
        "ready": 0,
        "in_progress": 0,
        "review": 0,
        "done": 0,
    });
    for task in value["tasks"].as_array().expect("tasks array") {
        let status = task["status"].as_str().expect("status string");
        counts[status] = serde_json::json!(counts[status].as_u64().unwrap() + 1);
    }
    counts
}

#[tokio::test]
async fn gate_summary_matches_the_full_listing_and_flags_activity() {
    let server = make_server();
    let board_id = create_board(&server, "Gate Board").await;

    let _backlog = create_task(&server, &board_id, "backlog task").await;
    let ready = create_task(&server, &board_id, "ready task").await;
    let in_progress = create_task(&server, &board_id, "in-progress task").await;
    let review = create_task(&server, &board_id, "review task").await;
    let done = create_task(&server, &board_id, "done task").await;

    move_task(&server, &ready, "ready").await;
    move_task(&server, &in_progress, "ready").await;
    move_task(&server, &in_progress, "in_progress").await;
    move_task(&server, &review, "ready").await;
    move_task(&server, &review, "in_progress").await;
    move_task(&server, &review, "review").await;
    move_task(&server, &done, "ready").await;
    move_task(&server, &done, "in_progress").await;
    move_task(&server, &done, "review").await;
    move_task(&server, &done, "done").await;

    comment_task(&server, &review, "observed: settling evidence").await;

    let summary = gate_summary(&server).await;
    let board = summary["boards"]
        .as_array()
        .expect("boards array")
        .iter()
        .find(|b| b["board_id"] == board_id.as_str())
        .expect("created board in summary");

    // The summary's counts equal the full listing's counts (the oracle).
    let expected = full_status_counts(&server, &board_id).await;
    assert_eq!(board["status_counts"], expected);
    assert_eq!(board["status_counts"]["backlog"], 1);
    assert_eq!(board["status_counts"]["ready"], 1);
    assert_eq!(board["status_counts"]["in_progress"], 1);
    assert_eq!(board["status_counts"]["review"], 1);
    assert_eq!(board["status_counts"]["done"], 1);
    assert_eq!(board["undecodable_tasks"], 0);

    // Open tasks exclude Done; activity presence matches the comment.
    let open = board["open_tasks"].as_array().expect("open_tasks array");
    assert_eq!(open.len(), 4, "done is not an open task: {open:?}");
    let review_row = open
        .iter()
        .find(|t| t["task_id"] == review.as_str())
        .expect("review task in open_tasks");
    assert_eq!(review_row["status"], "review");
    assert_eq!(review_row["has_activity"], true);
    for task in open {
        if task["task_id"] != review.as_str() {
            assert_eq!(
                task["has_activity"], false,
                "no comment means no activity: {task}"
            );
        }
    }
}

#[tokio::test]
async fn gate_summary_counts_reserved_tasks_unlike_the_compact_view() {
    let server = make_server();
    let board_id = create_board(&server, "Reserved Board").await;
    let reserved = create_task(&server, &board_id, "operator's own").await;
    set_reserved(&server, &reserved).await;

    // The compact view skips the reserved task and discloses the count.
    let out = server
        .kanban_task_list(Parameters(TaskListRequest {
            board_id: board_id.clone(),
            status: None,
            view: Some("compact".into()),
        }))
        .await
        .expect("compact list ok");
    let compact = parse(&out);
    assert_eq!(compact["reserved_not_shown"], 1);
    // Empty `compact_tasks` is omitted on the wire (skip_serializing_if),
    // so absence reads as zero.
    assert_eq!(
        compact
            .get("compact_tasks")
            .and_then(|tasks| tasks.as_array())
            .map_or(0, Vec::len),
        0
    );

    // The gate summary counts it: ALG-3 reads full-view semantics, where a
    // reserved task is still a task on the board.
    let summary = gate_summary(&server).await;
    let board = summary["boards"]
        .as_array()
        .expect("boards array")
        .iter()
        .find(|b| b["board_id"] == board_id.as_str())
        .expect("created board in summary");
    assert_eq!(board["status_counts"]["backlog"], 1);
    assert_eq!(
        board["open_tasks"].as_array().expect("open_tasks").len(),
        1,
        "a reserved task is still open work on the board"
    );
}
