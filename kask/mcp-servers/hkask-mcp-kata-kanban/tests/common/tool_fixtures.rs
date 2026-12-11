use hkask_mcp_kata_kanban::KanbanServer;
use hkask_mcp_kata_kanban::types::{
    BoardCreateRequest, ColumnDefInput, TaskCreateRequest, TaskMoveRequest,
};
use hkask_mcp_test_support::{Parameters, parse_envelope};

pub(super) async fn create_board_with_columns(
    server: &KanbanServer,
    name: &str,
    columns: Option<Vec<ColumnDefInput>>,
) -> String {
    let out = server
        .kanban_board_create(Parameters(BoardCreateRequest {
            name: name.to_string(),
            columns,
            idempotency_key: None,
            done_requires_verification: None,
        }))
        .await
        .expect("board create ok");
    parse_envelope(&out)["board_id"]
        .as_str()
        .expect("board_id in response")
        .to_string()
}

pub(super) async fn create_task(server: &KanbanServer, board_id: &str, title: &str) -> String {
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
    parse_envelope(&out)["task_id"]
        .as_str()
        .expect("task_id in response")
        .to_string()
}

pub(super) async fn move_task(server: &KanbanServer, task_id: &str, target: &str) {
    let out = server
        .kanban_task_move(Parameters(TaskMoveRequest {
            task_id: task_id.to_string(),
            target_status: target.to_string(),
        }))
        .await
        .expect("move ok");
    parse_envelope(&out);
}
