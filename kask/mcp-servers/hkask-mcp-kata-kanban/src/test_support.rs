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
    let store = HMemStore::from_driver(board_driver).expect("hmem store init");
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
