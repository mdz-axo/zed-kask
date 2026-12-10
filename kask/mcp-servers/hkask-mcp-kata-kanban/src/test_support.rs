//! Shared fixtures for the kata-kanban integration tests — the lib-crate
//! test seam (single-sourced from the former per-file copies, test-suite
//! cleanup B2; the jscpd cross-file cluster between `board_rename.rs` and
//! `idempotent_creates.rs`). Lives in the lib — not `tests/common/mod.rs` —
//! because the fork surface forbids `mod.rs` (CI: `check-no-mod-rs.sh`);
//! `#[doc(hidden)]` keeps it out of the public docs while the integration
//! test binaries (separate crates) reach it through the lib.

use hkask_types::{InferenceError, WorktreeSpawnPort};
use std::future::Future;
use std::pin::Pin;

/// Worktree-spawn refusal fixture: no alternate executor may be started.
/// Both integration-test binaries pin the same refusal through this one copy.
pub struct UnavailableWorktreeSpawn;

impl WorktreeSpawnPort for UnavailableWorktreeSpawn {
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
                "worktree spawn unavailable (test stub)".to_string(),
            ))
        })
    }
}

// ── Server constructors ───────────────────────────────────────────────
// Two topologies, single-sourced here (audit S-07): the per-test-file
// copies had drifted — some wired the idempotency store onto a *separate*
// in-memory driver, others onto the *same* driver as the board store, with
// no marker distinguishing them.
//
// Topology A (production shape): the board store and the idempotency
// store share one driver — production clones one durable driver for both.
// Topology B: separate drivers — for tests that need board state and
// replay protection isolated from each other.

use hkask_storage::HMemStore;
use hkask_storage::database::sqlite::SqliteDriver;
use std::sync::Arc;

use crate::{KanbanServer, KanbanService};
use hkask_types::WebID;

fn server_over_driver_pair(
    board_driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
    idempotency_driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
    caller: WebID,
) -> KanbanServer {
    let store = HMemStore::from_driver(board_driver);
    let idempotency = Arc::new(
        crate::idempotency::IdempotencyStore::with_driver(idempotency_driver)
            .expect("idempotency schema"),
    );
    let goal_idempotency = Arc::clone(&idempotency);
    KanbanServer::new(
        caller,
        KanbanService::new(store),
        Arc::new(UnavailableWorktreeSpawn),
        idempotency,
        goal_idempotency,
    )
}

/// Topology B over a caller-supplied board driver, with a fresh separate
/// in-memory idempotency driver.
pub fn make_server_over_driver(
    driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
    caller: WebID,
) -> KanbanServer {
    server_over_driver_pair(driver, SqliteDriver::in_memory_driver(), caller)
}

/// Topology A: board store and idempotency store share the driver — the
/// production shape.
pub fn make_server_shared_idempotency(
    driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
    caller: WebID,
) -> KanbanServer {
    server_over_driver_pair(Arc::clone(&driver), driver, caller)
}

/// The production-shaped topology with fresh in-memory drivers and a
/// fresh WebID.
pub fn make_server() -> KanbanServer {
    make_server_with_shared_driver().0
}

/// Fresh topology-B server plus the shared driver handle, for tests that
/// simulate a second process over the same database.
pub fn make_server_with_shared_driver() -> (
    KanbanServer,
    Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
) {
    let driver = SqliteDriver::in_memory_driver();
    let server = make_server_shared_idempotency(Arc::clone(&driver), WebID::new());
    (server, driver)
}

// ── Tool-call fixtures ────────────────────────────────────────────────
// The integration tests drive the real `Parameters<T>` seam; these are the
// request/response shapes every test file repeats, single-sourced here for
// the same reason as the server constructors above (the jscpd cross-file
// cluster between `claim_and_compact.rs` and `gate_summary.rs`).

use crate::types::{BoardCreateRequest, ColumnDefInput, TaskCreateRequest, TaskMoveRequest};
use rmcp::handler::server::wrapper::Parameters;

fn parse_envelope(output: &str) -> serde_json::Value {
    hkask_types::tool_response::parse_tool_response(output)
        .unwrap_or_else(|| panic!("tool output must be valid JSON, got: {output}"))
}

/// Create a board with the server's default columns and return its id.
pub async fn create_board(server: &KanbanServer, name: &str) -> String {
    create_board_with_columns(server, name, None).await
}

/// Create a board with explicit columns (or the server default when
/// `columns` is `None`) and return its id.
pub async fn create_board_with_columns(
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

/// Create a task and return its id.
pub async fn create_task(server: &KanbanServer, board_id: &str, title: &str) -> String {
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

/// Move a task to a target status.
pub async fn move_task(server: &KanbanServer, task_id: &str, target: &str) {
    let out = server
        .kanban_task_move(Parameters(TaskMoveRequest {
            task_id: task_id.to_string(),
            target_status: target.to_string(),
        }))
        .await
        .expect("move ok");
    parse_envelope(&out);
}
