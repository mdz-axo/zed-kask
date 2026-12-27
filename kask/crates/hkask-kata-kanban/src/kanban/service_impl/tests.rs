use super::service::KanbanService;
use crate::VerificationCriterion;
use crate::kanban::mermaid::{export_board_to_mermaid, parse_mermaid_kanban};
use crate::kanban::{
    Board, BoardMode, ColumnDef, CriterionCitation, ImportedCard, KataExperimentRecord,
    NostrBoardLink, Task, TaskSpec, TaskStatus,
};
use hkask_ipc_wire::kanban_wire::{
    GEMBA_WALK_BOARD_NAME, KANBAN_BOARD_NAME_MAX_CHARS, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME,
};
use hkask_storage::HMemStore;
use hkask_types::WebID;
use hkask_types::id::BoardId;

use super::kata::KataStateUpdate;
use super::types::KanbanError;

fn make_store() -> HMemStore {
    let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
    HMemStore::from_driver(driver)
}

fn make_default_columns() -> Vec<ColumnDef> {
    KanbanService::standard_columns()
}

fn make_service_with_board() -> (KanbanService, Board, WebID) {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc
        .board_create(owner, "Test Board", &make_default_columns())
        .unwrap();
    (svc, board, owner)
}

/// Test-only fixture for a pre-migration row. Production create/import/rename
/// paths refuse the legacy name; this direct row edit simulates a record that
/// already exists and lets the compatibility tests vary its old structural flag.
fn make_existing_review_record(
    svc: &KanbanService,
    owner: WebID,
    name: &str,
    done_requires_verification: bool,
) -> anyhow::Result<Board> {
    let board = svc.board_create_with_policy(
        owner,
        "Existing review record",
        &make_default_columns(),
        Some(done_requires_verification),
    )?;
    let mut existing = board.clone();
    existing.name = name.to_string();
    existing.done_requires_verification = done_requires_verification;
    let value = serde_json::to_value(&existing)?;
    svc.store
        .update_value_atomic::<(), hkask_storage::HMemError>(
            &hkask_storage::EntityRef::from("kanban:board"),
            &board.id.to_string(),
            |_| Ok((Some(value), ())),
        )?
        .expect("existing board row");
    Ok(existing)
}

/// A service over a three-column board (Backlog, In Progress, Done) — the
/// custom-column arrangement the column-order and round-trip tests share.
/// The board name is the caller's own (each test's fixture name); the
/// columns are the shared intent.
fn make_service_with_three_column_board(name: &str) -> (KanbanService, Board, WebID) {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let columns = vec![
        ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 0),
        ColumnDef::new("In Progress".into(), TaskStatus::InProgress, 1),
        ColumnDef::new("Done".into(), TaskStatus::Done, 2),
    ];
    let board = svc
        .board_create(owner, name, &columns)
        .expect("board create");
    (svc, board, owner)
}

/// The owner-isolation body shared by `board_list_by_owner` and
/// `board_isolation` — two named intents (whose list, and isolation of
/// owners) carried by the test names, one body: two owners' boards, and
/// each owner's list shows only their own.
fn assert_boards_isolated_by_owner() {
    let svc = KanbanService::new(make_store());
    let alice = WebID::new();
    let bob = WebID::new();

    svc.board_create(alice, "Alice's Board", &make_default_columns())
        .unwrap();
    svc.board_create(bob, "Bob's Board", &make_default_columns())
        .unwrap();

    let alice_boards = svc.board_list(&alice).unwrap().boards;
    assert_eq!(alice_boards.len(), 1);
    assert_eq!(alice_boards[0].name, "Alice's Board");
}

/// The fault-injection test environment: the in-memory driver (the
/// trigger-injection site), its store (the row-count/query oracle), a
/// service over a store clone, an owner, and a board — the arrangement the
/// four atomicity tests share. The task each test creates and the injected
/// SQL stay per-test: they are the pre-condition each test varies.
struct FaultEnv {
    driver: std::sync::Arc<dyn hkask_storage::database::driver::DatabaseDriver>,
    store: HMemStore,
    service: KanbanService,
    owner: WebID,
    board: Board,
}

/// The shared post-condition of the board-delete failure tests: the failed
/// delete leaves the board, its task, and the board index all readable, and
/// no rows were removed. The two board-delete fault tests assert this tail
/// identically (their pre-conditions differ only in the injected SQL);
/// `task_delete_atomic` keeps its own tail (its arrangement differs).
fn assert_board_and_task_retained(env: &FaultEnv, task: &Task) -> anyhow::Result<()> {
    assert!(env.service.board_get(env.board.id)?.is_some());
    assert!(env.service.task_get(task.id)?.is_some());
    assert_eq!(env.service.task_list(env.board.id, None)?.tasks.len(), 1);
    assert_eq!(
        env.store.count()?,
        // board + task + index rows, plus the P1 change-counter row the
        // first board_create minted.
        4
    );
    Ok(())
}

fn fault_env() -> anyhow::Result<FaultEnv> {
    let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
    let store = HMemStore::from_driver(driver.clone());
    let service = KanbanService::new(store.clone());
    let owner = WebID::new();
    let board = service.board_create(owner, "Board", &make_default_columns())?;
    Ok(FaultEnv {
        driver,
        store,
        service,
        owner,
        board,
    })
}

#[test]
fn board_create_succeeds() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc
        .board_create(owner, "My Board", &make_default_columns())
        .unwrap();
    assert_eq!(board.name, "My Board");
    assert_eq!(board.owner, owner);
    assert_eq!(board.columns.len(), 5);
}

#[test]
fn board_create_rejects_empty_name() {
    let svc = KanbanService::new(make_store());
    let result = svc.board_create(WebID::new(), "", &make_default_columns());
    assert!(result.is_err());
}

#[test]
fn board_create_rejects_empty_columns() {
    let svc = KanbanService::new(make_store());
    let result = svc.board_create(WebID::new(), "Board", &[]);
    assert!(result.is_err());
}

/// expect: "A board schema represents every new task in exactly one initial column."
/// [P3] Motivating: Generative Space — every created task is visible and movable on its board.
/// [P4] Constraining: Clear Boundaries — column statuses identify one unambiguous workflow position.
/// pre: a custom schema either omits Backlog or assigns Backlog to two columns
/// post: board creation rejects both schemas without writing a board
#[test]
fn board_create_rejects_unrepresentable_column_sets() {
    let svc = KanbanService::new(make_store());
    let missing_backlog = vec![ColumnDef::new("Ready".into(), TaskStatus::Ready, 0)];
    assert!(
        svc.board_create(WebID::new(), "No backlog", &missing_backlog)
            .is_err()
    );

    let duplicate_status = vec![
        ColumnDef::new("Inbox".into(), TaskStatus::Backlog, 0),
        ColumnDef::new("Also inbox".into(), TaskStatus::Backlog, 1),
    ];
    assert!(
        svc.board_create(WebID::new(), "Duplicate", &duplicate_status)
            .is_err()
    );
}

// ── Board name validation (reference model R1) ──────────────────────────
//
// The service boundary is the single enforcement point for every caller
// (panel, MCP agents, import). Before the trim landed here, an MCP caller
// could create a `"   "` board and the panel could store `"  My Board  "`
// — while the mermaid import path already trimmed. Falsifier for the
// pre-fix code: `board_create("   ")` succeeded.

/// A whitespace-only name is rejected after trimming.
#[test]
fn board_create_rejects_whitespace_only_name() {
    let svc = KanbanService::new(make_store());
    assert!(
        svc.board_create(WebID::new(), "   \t ", &make_default_columns())
            .is_err()
    );
}

/// A padded name is stored trimmed — the stored name is the identity
/// every surface (board_list, export, steer prompt) addresses the board by.
#[test]
fn board_create_stores_trimmed_name() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc
        .board_create(owner, "  Padded Board  ", &make_default_columns())
        .unwrap();
    assert_eq!(board.name, "Padded Board");
    assert_eq!(
        svc.board_list(&owner).unwrap().boards[0].name,
        "Padded Board"
    );
}

#[test]
fn gemba_walk_create_and_import_always_stamp_the_done_gate() -> anyhow::Result<()> {
    for policy in [None, Some(false), Some(true)] {
        let svc = KanbanService::new(make_store());
        let board = svc.board_create_with_policy(
            WebID::new(),
            GEMBA_WALK_BOARD_NAME,
            &make_default_columns(),
            policy,
        )?;
        assert!(
            board.done_requires_verification,
            "canonical reserved creation ignores an attempted opt-out: {policy:?}"
        );
    }

    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut parsed =
        parse_mermaid_kanban("kanban\n%% kanban column status: backlog\n  section Backlog\n")?;
    parsed.done_requires_verification = Some(false);
    let (imported, _) = svc.board_import(owner, GEMBA_WALK_BOARD_NAME, &parsed)?;
    assert!(imported.done_requires_verification);

    // Each import path gets a fresh store: a second review identity in one
    // store is now correctly refused as a duplicate.
    let svc = KanbanService::new(make_store());
    let (mirrored, _) = svc.board_import_cards(
        owner,
        GEMBA_WALK_BOARD_NAME,
        &make_default_columns(),
        &[],
        Some(false),
        BoardMode::ReadOnlyMirror,
        None,
    )?;
    assert!(
        mirrored.done_requires_verification,
        "NIP-100 import cannot opt the canonical reserved identity out"
    );
    Ok(())
}

#[test]
fn legacy_review_name_writes_fail_with_teaching_error_and_create_nothing() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let parsed =
        parse_mermaid_kanban("kanban\n%% kanban column status: backlog\n  section Backlog\n")?;
    let errors = [
        svc.board_create(
            owner,
            LEGACY_ALGEDONIC_REVIEW_BOARD_NAME,
            &make_default_columns(),
        )
        .unwrap_err(),
        svc.board_import(owner, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME, &parsed)
            .unwrap_err(),
        svc.board_import_cards(
            owner,
            LEGACY_ALGEDONIC_REVIEW_BOARD_NAME,
            &make_default_columns(),
            &[],
            Some(false),
            BoardMode::ReadOnlyMirror,
            None,
        )
        .unwrap_err(),
        svc.board_rename(board.owner, board.id, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME)
            .unwrap_err(),
    ];
    for error in errors {
        match error {
            KanbanError::InvalidInput(message) => {
                assert!(message.contains(GEMBA_WALK_BOARD_NAME), "{message}");
                assert!(
                    message.contains(LEGACY_ALGEDONIC_REVIEW_BOARD_NAME),
                    "{message}"
                );
            }
            other => panic!("legacy write must be invalid input, got: {other:?}"),
        }
    }
    let boards = svc.board_list(&owner)?.boards;
    assert_eq!(
        boards.len(),
        1,
        "refused writes create no duplicate identity"
    );
    assert_eq!(boards[0].name, "Test Board");
    Ok(())
}

#[test]
fn existing_legacy_review_record_keeps_reserved_done_and_local_only_behavior() -> anyhow::Result<()>
{
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let legacy =
        make_existing_review_record(&svc, owner, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME, false)?;
    assert!(!legacy.done_requires_verification);

    let task = svc.task_create(legacy.id, TaskSpec::new("Legacy alert".into()), owner)?;
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
    ] {
        svc.task_move(task.id, status, owner)?;
    }
    assert!(
        matches!(
            svc.task_move(task.id, TaskStatus::Done, owner),
            Err(KanbanError::InvalidTransition {
                to: TaskStatus::Done,
                ..
            })
        ),
        "the legacy name alone must preserve the Done gate"
    );
    let (verified, _) = svc.task_verify(task.id, "reviewed at gemba", owner)?;
    assert_eq!(verified.status, TaskStatus::Done);
    assert!(matches!(
        svc.board_set_nostr_link(legacy.owner, legacy.id, BoardMode::NostrPublic, None),
        Err(KanbanError::PermissionDenied(_))
    ));
    Ok(())
}

#[test]
fn duplicate_review_identity_writes_are_refused() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let _legacy =
        make_existing_review_record(&svc, owner, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME, false)?;

    let create_error = svc
        .board_create(owner, GEMBA_WALK_BOARD_NAME, &make_default_columns())
        .expect_err("a second review identity must be refused");
    assert!(
        matches!(create_error, KanbanError::InvalidInput(message) if message.contains("already exists"))
    );

    let parsed =
        parse_mermaid_kanban("kanban\n%% kanban column status: backlog\n  section Backlog\n")?;
    assert!(
        svc.board_import(owner, GEMBA_WALK_BOARD_NAME, &parsed)
            .is_err()
    );
    assert!(
        svc.board_import_cards(
            owner,
            GEMBA_WALK_BOARD_NAME,
            &make_default_columns(),
            &[],
            Some(false),
            BoardMode::ReadOnlyMirror,
            None,
        )
        .is_err()
    );

    let other = svc.board_create(owner, "Other Board", &make_default_columns())?;
    let rename_error = svc
        .board_rename(other.owner, other.id, GEMBA_WALK_BOARD_NAME)
        .expect_err("rename cannot introduce a second review identity");
    assert!(
        matches!(rename_error, KanbanError::InvalidInput(message) if message.contains("already exists"))
    );
    assert_eq!(svc.board_list(&owner)?.boards.len(), 2);
    Ok(())
}

#[test]
fn rename_away_from_legacy_review_preserves_done_and_local_only_protection() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let legacy =
        make_existing_review_record(&svc, owner, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME, false)?;
    assert!(!legacy.done_requires_verification);

    let renamed = svc.board_rename(legacy.owner, legacy.id, "Ordinary Name")?;
    assert!(
        renamed.done_requires_verification,
        "review protection must survive a display-name change"
    );
    let task = svc.task_create(legacy.id, TaskSpec::new("Legacy alert".into()), owner)?;
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
    ] {
        svc.task_move(task.id, status, owner)?;
    }
    assert!(matches!(
        svc.task_move(task.id, TaskStatus::Done, owner),
        Err(KanbanError::InvalidTransition {
            to: TaskStatus::Done,
            ..
        })
    ));
    assert!(matches!(
        svc.board_set_nostr_link(legacy.owner, legacy.id, BoardMode::NostrPublic, None),
        Err(KanbanError::PermissionDenied(_))
    ));
    Ok(())
}

#[test]
fn verification_gated_card_import_refuses_done_without_a_receipt() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let card = ImportedCard {
        title: "Unverified done card".into(),
        description: None,
        status: TaskStatus::Done,
        labels: vec![],
        deliverables: vec![],
        kata_state: None,
    };
    let error = svc
        .board_import_cards(
            owner,
            GEMBA_WALK_BOARD_NAME,
            &make_default_columns(),
            &[card],
            Some(false),
            BoardMode::ReadOnlyMirror,
            None,
        )
        .expect_err("a gated import cannot create Done without verification");
    assert!(
        matches!(error, KanbanError::InvalidInput(message) if message.contains("kanban_task_verify"))
    );
    assert!(
        svc.board_list(&owner)?.boards.is_empty(),
        "a refused import must not leave a board or cards behind"
    );
    Ok(())
}

/// The 128-character cap (operator decision 2026-09-18; Planka
/// `maxLength={128}` — §6.6). A name over the cap is rejected at the
/// single enforcement point, and the error names the cap.
#[test]
fn board_create_rejects_name_over_the_cap() {
    let svc = KanbanService::new(make_store());
    let over_cap = "x".repeat(KANBAN_BOARD_NAME_MAX_CHARS + 1);
    let err = svc
        .board_create(WebID::new(), &over_cap, &make_default_columns())
        .unwrap_err();
    assert!(
        matches!(&err, KanbanError::InvalidInput(msg) if msg.contains("longer than 128")),
        "the error must name the cap, got: {err:?}"
    );
}

/// The cap boundary: exactly 128 characters is valid. The cap bounds, it
/// never truncates — a silent truncation would address the board by a
/// name the caller never typed.
#[test]
fn board_create_accepts_name_at_the_cap() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let at_cap = "x".repeat(KANBAN_BOARD_NAME_MAX_CHARS);
    let board = svc
        .board_create(owner, &at_cap, &make_default_columns())
        .unwrap();
    assert_eq!(board.name.chars().count(), KANBAN_BOARD_NAME_MAX_CHARS);
    assert_eq!(svc.board_list(&owner).unwrap().boards[0].name, at_cap);
}

/// Rename enforces the same cap at the same boundary; a failed rename
/// leaves the original name intact (the T4 discipline).
#[test]
fn board_rename_rejects_name_over_the_cap() {
    let (svc, board, _owner) = make_service_with_board();
    let over_cap = "x".repeat(KANBAN_BOARD_NAME_MAX_CHARS + 1);
    assert!(svc.board_rename(board.owner, board.id, &over_cap).is_err());
    assert_eq!(
        svc.board_list(&board.owner).unwrap().boards[0].name,
        "Test Board",
        "a failed rename must leave the original name intact"
    );
}

// ── Board rename (reference model R6) ──────────────────────────────────
//
// Rename is first-class because the name is the addressing key; it is
// convergent by construction (replaying the same rename re-applies the same
// name — the `task_update` class), so it carries no idempotency key.

/// Rename round-trips — the new name reaches `board_list`, and the
/// board's identity (id, columns, creation time) survives.
#[test]
fn board_rename_round_trips() {
    let (svc, board, _owner) = make_service_with_board();
    let renamed = svc
        .board_rename(board.owner, board.id, "  Renamed Board  ")
        .unwrap();
    assert_eq!(
        renamed.name, "Renamed Board",
        "rename must store the trimmed name"
    );
    assert_eq!(renamed.id, board.id);
    assert_eq!(renamed.columns.len(), board.columns.len());
    assert_eq!(renamed.created_at, board.created_at);

    let boards = svc.board_list(&renamed.owner).unwrap().boards;
    assert_eq!(boards.len(), 1);
    assert_eq!(boards[0].name, "Renamed Board");
    // The task links survive — the board's PKO procedure root is the same
    // row it was before the rename.
    let spec = TaskSpec::new("Survivor".into());
    let task = svc.task_create(board.id, spec, renamed.owner).unwrap();
    assert_eq!(task.board_id, board.id);
}

/// A name that is empty after trimming is rejected and the original
/// name survives the failed rename.
#[test]
fn board_rename_rejects_empty_after_trim() {
    let (svc, board, _owner) = make_service_with_board();
    assert!(svc.board_rename(board.owner, board.id, "   ").is_err());
    assert_eq!(
        svc.board_list(&board.owner).unwrap().boards[0].name,
        "Test Board",
        "a failed rename must leave the original name intact"
    );
}

/// Renaming an unknown board is NotFound.
#[test]
fn board_rename_unknown_board_is_not_found() {
    let svc = KanbanService::new(make_store());
    assert!(
        svc.board_rename(WebID::new(), BoardId::new(), "New Name")
            .is_err()
    );
}

/// Rename is convergent — renaming to the name the board already has
/// succeeds without duplicating anything.
#[test]
fn board_rename_to_same_name_converges() {
    let (svc, board, _owner) = make_service_with_board();
    let once = svc
        .board_rename(board.owner, board.id, "Test Board")
        .unwrap();
    assert_eq!(once.name, "Test Board");
    let twice = svc
        .board_rename(board.owner, board.id, "Test Board")
        .unwrap();
    assert_eq!(twice.name, "Test Board");
    assert_eq!(
        svc.board_list(&board.owner).unwrap().boards.len(),
        1,
        "a converged rename must not mint a second board"
    );
}

#[test]
fn board_list_by_owner() {
    assert_boards_isolated_by_owner();
}

#[test]
fn task_create_defaults_to_backlog() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();
    assert_eq!(task.status, TaskStatus::Backlog);
    assert_eq!(task.board_id, board.id);
}

/// Stable row identity prevents the earlier deleted-row write failure;
/// content preservation is a separate obligation tested below.
#[test]
fn task_comment_preserves_the_task_row_h_mem_id() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Stable".into()), owner)
        .unwrap();
    let before = svc
        .store
        .query_by_entity_attribute(
            &hkask_storage::EntityRef::from("kanban:task"),
            &task.id.to_string(),
        )
        .unwrap()
        .into_iter()
        .next()
        .expect("the task row exists")
        .id;
    svc.task_comment(task.id, owner, "a write")
        .expect("comment lands");
    let after = svc
        .store
        .query_by_entity_attribute(
            &hkask_storage::EntityRef::from("kanban:task"),
            &task.id.to_string(),
        )
        .unwrap()
        .into_iter()
        .next()
        .expect("the task row exists after the update")
        .id;
    assert_eq!(
        before, after,
        "the task row's h_mem ID must be stable across updates — a re-keying write leaves concurrent read-then-writers targeting a deleted row ('Query returned no rows')"
    );
    let stored = svc.task_get(task.id).unwrap().expect("task reads back");
    assert_eq!(
        stored.comments.last().map(|comment| comment.body.as_str()),
        Some("a write"),
        "the written value lands"
    );
}

/// Exercise real WAL contention as well as the deterministic schedules below:
/// successful comment appends must all survive, not just keep a valid row.
#[test]
fn concurrent_comments_preserve_all_successful_appends() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("concurrent-task-writes.sqlite");
    let pool = hkask_storage::SqliteDriver::file_pool_with_schema(
        path.to_str().expect("utf-8 temp path"),
    )?;
    let store = HMemStore::from_driver(std::sync::Arc::new(hkask_storage::SqliteDriver::new(pool)));
    let svc = KanbanService::new(store);
    let owner = WebID::new();
    let board = svc.board_create(owner, "Race Board", &make_default_columns())?;
    let task = svc.task_create(board.id, TaskSpec::new("Race".into()), owner)?;

    const WRITERS: usize = 8;
    const ROUNDS: usize = 25;
    let failures: Vec<String> = std::thread::scope(|scope| {
        let svc = &svc;
        let task = &task;
        let mut handles = Vec::new();
        for writer in 0..WRITERS {
            handles.push(scope.spawn(move || {
                let mut failures = Vec::new();
                for round in 0..ROUNDS {
                    if let Err(error) =
                        svc.task_comment(task.id, owner, &format!("writer {writer} round {round}"))
                    {
                        failures.push(format!("update {writer}/{round}: {error}"));
                    }
                }
                failures
            }));
        }
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("writer thread panicked"))
            .collect()
    });
    assert!(
        failures.is_empty(),
        "concurrent task writes must not fail under WAL contention: {failures:#?}"
    );
    // Every acknowledged append survives with its own identity.
    let stored = svc.task_get(task.id)?.expect("the task row survives");
    assert_eq!(stored.id, task.id);
    assert_eq!(
        stored.comments.len(),
        WRITERS * ROUNDS,
        "every successful comment must survive concurrent writes"
    );
    for writer in 0..WRITERS {
        for round in 0..ROUNDS {
            let body = format!("writer {writer} round {round}");
            assert_eq!(
                stored
                    .comments
                    .iter()
                    .filter(|comment| comment.body == body)
                    .count(),
                1,
                "exactly one acknowledged append: {body}"
            );
        }
    }
    Ok(())
}

/// A WIP-limited column admits a move below its limit and refuses the move
/// that would exceed it — the first server-side pin of the enforcement.
#[test]
fn wip_limit_blocks_move_into_full_column() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[1] = ColumnDef::new("Ready".into(), TaskStatus::Ready, 1).with_wip_limit(1);
    let board = svc
        .board_create(owner, "WIP Board", &columns)
        .expect("board create");
    let first = svc
        .task_create(board.id, TaskSpec::new("First".into()), owner)
        .expect("first task");
    let second = svc
        .task_create(board.id, TaskSpec::new("Second".into()), owner)
        .expect("second task");

    svc.task_move(first.id, TaskStatus::Ready, owner)
        .expect("count 0 admits below a limit of 1");
    let refused = svc.task_move(second.id, TaskStatus::Ready, owner);
    assert!(
        matches!(refused, Err(KanbanError::WipLimitExceeded { ref column, limit: 1, current: 1 }) if column == "Ready"),
        "the move that would exceed the limit is refused with the column named: {refused:?}"
    );
}

#[test]
fn task_create_respects_the_backlog_wip_limit() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[0] = ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 0).with_wip_limit(1);
    let board = svc
        .board_create(owner, "Backlog WIP", &columns)
        .expect("board create");

    svc.task_create(board.id, TaskSpec::new("First".into()), owner)
        .expect("the first backlog task fits the limit");
    let refused = svc.task_create(board.id, TaskSpec::new("Second".into()), owner);
    assert!(
        matches!(refused, Err(KanbanError::WipLimitExceeded { ref column, limit: 1, current: 1 }) if column == "Backlog"),
        "creating past the Backlog limit is refused: {refused:?}"
    );
    let report = svc.task_list(board.id, None).expect("task list");
    assert_eq!(
        report.tasks.len(),
        1,
        "the refused create wrote nothing: {report:?}"
    );
}

/// WIP admission is atomic under concurrent moves: two tasks race into a
/// column limited to one, over the file-backed WAL pool (real
/// multi-connection semantics — the in-memory max_size(1) driver serializes
/// at the pool and would hide the window). The count and the commit must
/// share one transaction: counting before the write transaction lets both
/// movers read the same count and both be admitted into a full column.
#[test]
fn concurrent_moves_into_a_wip_one_column_admit_exactly_one() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("wip-race.sqlite");
    let pool = hkask_storage::SqliteDriver::file_pool_with_schema(
        path.to_str().expect("utf-8 temp path"),
    )?;
    let store = HMemStore::from_driver(std::sync::Arc::new(hkask_storage::SqliteDriver::new(pool)));
    let svc = KanbanService::new(store);
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[1] = ColumnDef::new("Ready".into(), TaskStatus::Ready, 1).with_wip_limit(1);
    let board = svc.board_create(owner, "WIP Race", &columns)?;
    let first = svc.task_create(board.id, TaskSpec::new("First".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Second".into()), owner)?;

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let first_mover = {
        let svc = svc.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            svc.task_move(first.id, TaskStatus::Ready, owner)
        })
    };
    let second_mover = {
        std::thread::spawn(move || {
            barrier.wait();
            svc.task_move(second.id, TaskStatus::Ready, owner)
        })
    };
    let first_result = first_mover.join().expect("first mover thread");
    let second_result = second_mover.join().expect("second mover thread");

    let admitted = [&first_result, &second_result]
        .iter()
        .filter(|result| result.is_ok())
        .count();
    assert_eq!(
        admitted, 1,
        "exactly one mover may enter a WIP-1 column: first={first_result:?}, second={second_result:?}"
    );
    let refused = if first_result.is_ok() {
        &second_result
    } else {
        &first_result
    };
    assert!(
        matches!(refused, Err(KanbanError::WipLimitExceeded { column, limit: 1, current: 1 }) if column == "Ready"),
        "the losing mover is refused by the WIP limit: {refused:?}"
    );
    Ok(())
}

// ── P1–P4 (kanzo-benchmark proposals: change counter, claim-next, reserved) ──

/// P1: every mutation moves the change counter; reads never do. The
/// counter is the panel's cheap-poll signal — a write that fails to move
/// it makes a poller miss the change until the next write, so the
/// mutation set here is the full surface the panel renders (boards,
/// tasks, comments, moves, claims, verify, reopen, rename, delete).
#[test]
fn change_counter_moves_on_every_write_and_not_on_reads() -> anyhow::Result<()> {
    // Built by hand, not via `make_service_with_board`: the fixture's
    // board_create is itself a write, and the first assertion is that a
    // database with no writes reads as 0.
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let agent = WebID::new();
    assert_eq!(svc.changes_revision()?, 0, "a fresh database reads as 0");

    let board = svc.board_create(owner, "Counter Board", &make_default_columns())?;
    let after_board = svc.changes_revision()?;
    assert!(after_board > 0, "board_create moves the counter");

    let task = svc.task_create(board.id, TaskSpec::new("Counter task".into()), owner)?;
    let after_create = svc.changes_revision()?;
    assert!(after_create > after_board, "task_create moves the counter");

    svc.board_list(&owner)?;
    svc.task_list(board.id, None)?;
    svc.task_get(task.id)?;
    assert_eq!(
        svc.changes_revision()?,
        after_create,
        "reads (board_list, task_list, task_get) never move the counter"
    );

    svc.task_claim(task.id, agent)?;
    svc.task_move(task.id, TaskStatus::Ready, owner)?;
    svc.task_move(task.id, TaskStatus::InProgress, owner)?;
    svc.task_move(task.id, TaskStatus::Review, owner)?;
    svc.task_verify(task.id, "evidence", owner)?;
    svc.task_reopen(task.id, owner)?;
    svc.task_update(task.id, owner, None, None, None, None, None, None, None)?;
    // Comment as the agent while it is still the assignee — `task_comment`
    // requires the author to be the owner or assignee.
    svc.task_comment(task.id, agent, "a comment")?;
    svc.task_unassign(task.id, owner)?;
    let after_comment = svc.changes_revision()?;
    assert!(
        after_comment > after_create,
        "every task mutation (claim, move, verify, reopen, unassign, update, comment) moves the counter"
    );

    svc.board_rename(board.owner, board.id, "Renamed Board")?;
    assert!(
        svc.changes_revision()? > after_comment,
        "board_rename moves the counter"
    );
    svc.task_delete(task.id, owner)?;
    svc.board_delete(board.id, owner)?;
    assert!(
        svc.changes_revision()? > after_comment,
        "deletes move the counter"
    );

    // The counter is database-scoped, not board-scoped: it survives a
    // board delete, and a database with no writes still reads as 0.
    let fresh = KanbanService::new(make_store());
    assert_eq!(fresh.changes_revision()?, 0);
    Ok(())
}

/// P3: the pull takes the oldest claimable Ready task, skips operator-
/// reserved candidates, moves the winner to In Progress assigned to the
/// caller, and discloses the reserved-skip count — even on an exhausted
/// pull, the skip is never silent.
#[test]
fn claim_next_pulls_oldest_ready_skips_reserved_and_discloses() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let agent = WebID::new();

    let first = svc.task_create(board.id, TaskSpec::new("First".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Second".into()), owner)?;
    let reserved = svc.task_create(board.id, TaskSpec::new("Operator's own".into()), owner)?;
    svc.task_move(first.id, TaskStatus::Ready, owner)?;
    svc.task_move(second.id, TaskStatus::Ready, owner)?;
    svc.task_update(
        reserved.id,
        owner,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(true),
    )?;
    svc.task_move(reserved.id, TaskStatus::Ready, owner)?;

    let (claimed, skipped) = svc.claim_next(board.id, agent)?;
    let claimed = claimed.expect("a claimable Ready task exists");
    assert_eq!(
        claimed.id, first.id,
        "the oldest Ready task is pulled first"
    );
    assert_eq!(claimed.status, TaskStatus::InProgress);
    assert_eq!(claimed.assignee, Some(agent));
    assert_eq!(
        skipped, 1,
        "the reserved Ready task is skipped and disclosed"
    );

    let (next, skipped) = svc.claim_next(board.id, agent)?;
    let next = next.expect("a second claimable task exists");
    assert_eq!(next.id, second.id);
    assert_eq!(skipped, 1);

    let (exhausted, skipped) = svc.claim_next(board.id, agent)?;
    assert!(exhausted.is_none(), "only the reserved task remains");
    assert_eq!(
        skipped, 1,
        "the exhausted pull still discloses the reserved skip"
    );

    let untouched = svc.task_get(reserved.id)?.expect("reserved task persists");
    assert_eq!(untouched.status, TaskStatus::Ready);
    assert!(untouched.reserved);
    assert!(untouched.assignee.is_none());
    Ok(())
}

/// P3: the pull honors the In Progress WIP limit — a full column refuses
/// with the column and limit named, not by silently claiming nothing.
#[test]
fn claim_next_wip_full_names_the_limit() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[2] = ColumnDef::new("In Progress".into(), TaskStatus::InProgress, 2).with_wip_limit(1);
    let board = svc.board_create(owner, "Claim WIP", &columns)?;
    let first = svc.task_create(board.id, TaskSpec::new("First".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Second".into()), owner)?;
    svc.task_move(first.id, TaskStatus::Ready, owner)?;
    svc.task_move(second.id, TaskStatus::Ready, owner)?;
    svc.task_move(first.id, TaskStatus::InProgress, owner)?;

    let refused = svc.claim_next(board.id, owner);
    assert!(
        matches!(
            &refused,
            Err(KanbanError::WipLimitExceeded { column, limit: 1, current: 1 })
                if column == "In Progress"
        ),
        "a full In Progress column refuses the pull with the limit named: {refused:?}"
    );
    Ok(())
}

/// P3: concurrent pulls get different tasks — the in-transaction guards
/// (still-Ready, still-unassigned) make the losing claimer skip to the
/// next candidate instead of double-claiming, over the file-backed WAL
/// pool (real multi-connection semantics — the WIP race test's
/// arrangement; the in-memory max_size(1) driver serializes at the pool
/// and would hide the window).
#[test]
fn concurrent_claim_next_calls_get_different_tasks() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("claim-race.sqlite");
    let pool = hkask_storage::SqliteDriver::file_pool_with_schema(
        path.to_str().expect("utf-8 temp path"),
    )?;
    let store = HMemStore::from_driver(std::sync::Arc::new(hkask_storage::SqliteDriver::new(pool)));
    let svc = KanbanService::new(store);
    let owner = WebID::new();
    let board = svc.board_create(owner, "Claim Race", &make_default_columns())?;
    let first = svc.task_create(board.id, TaskSpec::new("First".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Second".into()), owner)?;
    svc.task_move(first.id, TaskStatus::Ready, owner)?;
    svc.task_move(second.id, TaskStatus::Ready, owner)?;

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let first_claimer = {
        let svc = svc.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            svc.claim_next(board.id, owner)
        })
    };
    let second_claimer = {
        let svc = svc.clone();
        std::thread::spawn(move || {
            barrier.wait();
            svc.claim_next(board.id, owner)
        })
    };
    let (claimed_a, _) = first_claimer.join().expect("first claimer thread")?;
    let (claimed_b, _) = second_claimer.join().expect("second claimer thread")?;

    let claimed_ids: Vec<_> = [claimed_a, claimed_b]
        .into_iter()
        .flatten()
        .map(|task| task.id)
        .collect();
    assert_eq!(
        claimed_ids.len(),
        2,
        "both concurrent pulls claim — nothing claimable is left behind"
    );
    assert_ne!(
        claimed_ids[0], claimed_ids[1],
        "concurrent pulls never claim the same task twice"
    );
    for id in &claimed_ids {
        let task = svc.task_get(*id)?.expect("claimed task persists");
        assert_eq!(task.status, TaskStatus::InProgress);
    }
    Ok(())
}

/// P4: the claim boundary is structural — `task_claim` refuses an
/// operator-reserved task, and the refusal names the boundary.
#[test]
fn task_claim_refuses_reserved_tasks() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let agent = WebID::new();
    let task = svc.task_create(board.id, TaskSpec::new("Operator's own".into()), owner)?;
    svc.task_update(
        task.id,
        owner,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(true),
    )?;

    let refused = svc.task_claim(task.id, agent);
    assert!(
        matches!(&refused, Err(KanbanError::PermissionDenied(message)) if message.contains("reserved")),
        "the reserved refusal names the boundary: {refused:?}"
    );
    let task = svc.task_get(task.id)?.expect("task persists");
    assert!(task.assignee.is_none(), "the refused claim assigns nobody");
    Ok(())
}

/// P4: the reserved marker round-trips through `task_update`, and an
/// omitted patch field leaves it alone.
#[test]
fn task_update_sets_and_clears_reserved() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Toggle".into()), owner)?;
    let set = svc.task_update(
        task.id,
        owner,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(true),
    )?;
    assert!(set.reserved);
    let cleared = svc.task_update(
        task.id,
        owner,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(false),
    )?;
    assert!(!cleared.reserved);
    let untouched = svc.task_update(
        task.id,
        owner,
        Some("Renamed".into()),
        None,
        None,
        None,
        None,
        None,
        None,
    )?;
    assert!(
        !untouched.reserved,
        "omitting reserved keeps the current value"
    );
    Ok(())
}

/// A foreign-format board imports as one aggregate: board row, card rows,
/// indexes, mode, and mirror link commit together.
#[test]
fn board_import_cards_commits_the_whole_aggregate() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let cards = vec![
        ImportedCard {
            title: "Ready card".into(),
            description: Some("from a mirror".into()),
            status: TaskStatus::Ready,
            labels: vec!["imported".into()],
            deliverables: vec!["https://example.com/a".into()],
            kata_state: None,
        },
        ImportedCard {
            title: "Done card".into(),
            description: None,
            status: TaskStatus::Done,
            labels: vec![],
            deliverables: vec![],
            kata_state: None,
        },
    ];
    let link = NostrBoardLink {
        d_tag: "board-1".into(),
        creator_pubkey_hex: Some("ab".repeat(32)),
        relays: vec![],
        dirty: false,
        last_synced_at: None,
    };
    let (board, count) = svc.board_import_cards(
        owner,
        "Mirror",
        &KanbanService::standard_columns(),
        &cards,
        Some(false),
        BoardMode::ReadOnlyMirror,
        Some(link),
    )?;
    assert_eq!(count, 2);
    assert_eq!(board.mode, BoardMode::ReadOnlyMirror);
    assert!(board.nostr_publication.is_some());

    let report = svc.task_list(board.id, None)?;
    assert_eq!(report.tasks.len(), 2);
    let done = report
        .tasks
        .iter()
        .find(|task| task.title == "Done card")
        .expect("done card imported");
    assert_eq!(done.status, TaskStatus::Done);
    let ready = report
        .tasks
        .iter()
        .find(|task| task.title == "Ready card")
        .expect("ready card imported");
    assert_eq!(ready.labels, vec!["imported".to_string()]);
    assert_eq!(
        ready.deliverables,
        vec!["https://example.com/a".to_string()]
    );
    Ok(())
}

/// A refused card import leaves no board behind: validation runs before
/// the atomic batch is built.
#[test]
fn board_import_cards_refusal_creates_nothing() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let before = svc.board_list(&owner)?.boards.len();
    let cards = vec![ImportedCard {
        title: "   ".into(),
        description: None,
        status: TaskStatus::Backlog,
        labels: vec![],
        deliverables: vec![],
        kata_state: None,
    }];
    let refused = svc.board_import_cards(
        owner,
        "Refused Mirror",
        &KanbanService::standard_columns(),
        &cards,
        Some(false),
        BoardMode::ReadOnlyMirror,
        None,
    );
    assert!(matches!(refused, Err(KanbanError::InvalidInput(_))));
    assert_eq!(svc.board_list(&owner)?.boards.len(), before);
    Ok(())
}

/// An indexed task row that fails to decode is surfaced by the listing —
/// never silently skipped. The row is named and the reason stated, so a
/// corrupt row is visible instead of shrinking the board's task set.
#[test]
fn task_list_surfaces_undecodable_task_rows() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Doomed".into()), owner)?;
    // Corrupt the task row directly: a value the current decode cannot
    // parse (schema drift, a torn write) — the index entry stays intact.
    svc.store
        .update_value_atomic::<_, hkask_storage::HMemError>(
            &hkask_storage::EntityRef::from("kanban:task"),
            &task.id.to_string(),
            |_| Ok((Some(serde_json::json!({"corrupted": true})), ())),
        )?
        .expect("the corrupted row still exists");

    let report = svc.task_list(board.id, None)?;
    assert!(
        report.tasks.is_empty(),
        "the corrupted row is not listed as a readable task"
    );
    assert_eq!(report.undecodable.len(), 1);
    assert_eq!(report.undecodable[0].task_id, task.id.to_string());
    assert!(
        report.undecodable[0].reason.contains("failed to decode"),
        "the fault names the decode failure: {}",
        report.undecodable[0].reason
    );
    Ok(())
}

/// The WIP admission fails closed on an unreadable sibling row: the count
/// would be a lower bound (an unreadable row can only undercount), and
/// admitting against a lower bound over-admits. The refusal names the row.
#[test]
fn wip_count_fails_closed_on_undecodable_sibling() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[1] = ColumnDef::new("Ready".into(), TaskStatus::Ready, 1).with_wip_limit(1);
    let board = svc.board_create(owner, "WIP Closed Board", &columns)?;
    let corrupted = svc.task_create(board.id, TaskSpec::new("Corrupted".into()), owner)?;
    let mover = svc.task_create(board.id, TaskSpec::new("Mover".into()), owner)?;
    svc.store
        .update_value_atomic::<_, hkask_storage::HMemError>(
            &hkask_storage::EntityRef::from("kanban:task"),
            &corrupted.id.to_string(),
            |_| Ok((Some(serde_json::json!({"corrupted": true})), ())),
        )?
        .expect("the corrupted row still exists");

    let refused = svc.task_move(mover.id, TaskStatus::Ready, owner);
    assert!(
        matches!(&refused, Err(KanbanError::Internal(message)) if message.contains("WIP count unreliable")
            && message.contains(&corrupted.id.to_string())
            && message.contains("failed to decode")),
        "the move is refused naming the unreadable row: {refused:?}"
    );
    assert_eq!(
        svc.task_get(mover.id)?.expect("mover survives").status,
        TaskStatus::Backlog,
        "the refused move leaves the task untouched"
    );
    Ok(())
}

/// Recording kata state round-trips durably, and the kata prompts read it
/// back — a new session's prompt reflects the recorded target condition,
/// focus obstacle, and last experiment instead of restarting from zero
/// (the pre-fix tree had no durable kata state: prompts showed only status,
/// assignee, estimates, deliverables, and recent comments).
#[test]
fn kata_record_round_trips_and_prompts_reflect_it() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Kata task".into()), owner)?;
    svc.task_kata_record(
        task.id,
        owner,
        KataStateUpdate {
            target_condition: Some("95% pass rate within 3 experiments".into()),
            focus_obstacle: Some(Some("flaky fixture ordering".into())),
            last_experiment: Some(KataExperimentRecord {
                next_step: "Run the suite with --test-threads=1".into(),
                prediction: "the flake disappears (test-order coupling)".into(),
                outcome: Some("prediction held: green 3x in a row".into()),
            }),
        },
    )?;

    let stored = svc.task_get(task.id)?.expect("task survives");
    let state = stored.kata_state.as_ref().expect("kata state persisted");
    assert_eq!(state.target_condition, "95% pass rate within 3 experiments");
    assert_eq!(
        state.focus_obstacle.as_deref(),
        Some("flaky fixture ordering")
    );
    let experiment = state
        .last_experiment
        .as_ref()
        .expect("experiment persisted");
    assert_eq!(experiment.next_step, "Run the suite with --test-threads=1");

    // The prompt reflects the recorded state — the continuity contract a
    // fresh session relies on.
    let prompt = svc.task_coaching_prompt(task.id)?;
    assert!(
        prompt.contains("95% pass rate within 3 experiments"),
        "the prompt carries the target condition: {prompt}"
    );
    assert!(
        prompt.contains("flaky fixture ordering"),
        "the prompt carries the focus obstacle: {prompt}"
    );
    assert!(
        prompt.contains("--test-threads=1"),
        "the prompt carries the last experiment: {prompt}"
    );
    assert!(
        prompt.contains("prediction held"),
        "the prompt carries the observed outcome: {prompt}"
    );
    Ok(())
}

/// The first kata record on a task requires the target condition — the
/// kata's step-3 artifact cannot be skipped.
#[test]
fn kata_record_requires_target_condition_to_start() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Kata task".into()), owner)?;
    let refused = svc.task_kata_record(
        task.id,
        owner,
        KataStateUpdate {
            target_condition: None,
            focus_obstacle: Some(Some("premature".into())),
            last_experiment: None,
        },
    );
    assert!(
        matches!(&refused, Err(KanbanError::InvalidInput(message)) if message.contains("target_condition")),
        "an obstacle cannot be recorded before any target exists: {refused:?}"
    );
    Ok(())
}

/// Kata recording is the learner's write: owner or assignee. A stranger is
/// refused.
#[test]
fn kata_record_requires_owner_or_assignee() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Kata task".into()), owner)?;
    let refused = svc.task_kata_record(
        task.id,
        WebID::new(),
        KataStateUpdate {
            target_condition: Some("target".into()),
            focus_obstacle: None,
            last_experiment: None,
        },
    );
    assert!(
        matches!(&refused, Err(KanbanError::PermissionDenied(_))),
        "a stranger cannot record kata state: {refused:?}"
    );
    Ok(())
}

/// The focus obstacle can be cleared without touching the rest of the kata
/// state (Some(None) clears; None keeps — the task_update precedent).
#[test]
fn kata_record_clears_the_focus_obstacle() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Kata task".into()), owner)?;
    svc.task_kata_record(
        task.id,
        owner,
        KataStateUpdate {
            target_condition: Some("target".into()),
            focus_obstacle: Some(Some("first obstacle".into())),
            last_experiment: None,
        },
    )?;
    svc.task_kata_record(
        task.id,
        owner,
        KataStateUpdate {
            target_condition: None,
            focus_obstacle: Some(None),
            last_experiment: None,
        },
    )?;
    let state = svc
        .task_get(task.id)?
        .expect("task")
        .kata_state
        .expect("state kept");
    assert_eq!(state.target_condition, "target");
    assert!(
        state.focus_obstacle.is_none(),
        "the obstacle is cleared, the target kept"
    );
    Ok(())
}

/// The Done-gate policy is structural: a board created with the flag
/// refuses ordinary moves to Done, while `task_verify` still completes.
#[test]
fn done_gate_flag_refuses_direct_moves_to_done() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board =
        svc.board_create_with_policy(owner, "Gated Board", &make_default_columns(), Some(true))?;
    let task = svc.task_create(board.id, TaskSpec::new("Gate".into()), owner)?;
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
    ] {
        svc.task_move(task.id, status, owner)?;
    }
    let refused = svc.task_move(task.id, TaskStatus::Done, owner);
    assert!(
        matches!(&refused, Err(KanbanError::InvalidTransition { to, .. }) if *to == TaskStatus::Done),
        "an ordinary move to Done is refused on a gated board: {refused:?}"
    );
    let verified = svc.task_verify(task.id, "user confirmed", owner)?;
    assert!(
        verified
            .0
            .verification
            .as_ref()
            .expect("verification recorded")
            .passed
    );
    assert_eq!(verified.0.status, TaskStatus::Done);
    Ok(())
}

/// A plain board without the flag allows the ordinary path to Done — the
/// gate is opt-in (or reserved-name), never global.
#[test]
fn plain_board_allows_ordinary_done_moves() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Plain".into()), owner)?;
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
        TaskStatus::Done,
    ] {
        svc.task_move(task.id, status, owner)?;
    }
    assert_eq!(
        svc.task_get(task.id)?.expect("task").status,
        TaskStatus::Done
    );
    Ok(())
}

/// The reserved name stamps the flag at creation — structural, so renaming
/// the board keeps the gate (the pre-flag name-keyed check moved with the
/// name instead).
#[test]
fn renamed_gemba_walk_board_keeps_the_done_gate() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc.board_create(owner, GEMBA_WALK_BOARD_NAME, &make_default_columns())?;
    assert!(
        board.done_requires_verification,
        "the reserved name stamps the structural flag at creation"
    );
    svc.board_rename(board.owner, board.id, "Renamed Review")?;
    let task = svc.task_create(board.id, TaskSpec::new("Gate".into()), owner)?;
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
    ] {
        svc.task_move(task.id, status, owner)?;
    }
    let refused = svc.task_move(task.id, TaskStatus::Done, owner);
    assert!(
        matches!(&refused, Err(KanbanError::InvalidTransition { to, .. }) if *to == TaskStatus::Done),
        "the gate survives the rename because it lives on the row: {refused:?}"
    );
    Ok(())
}

#[test]
fn rename_to_gemba_walk_stamps_the_done_gate() -> anyhow::Result<()> {
    let (svc, board, _owner) = make_service_with_board();
    let renamed = svc.board_rename(board.owner, board.id, "  gEmBa WaLk  ")?;
    assert_eq!(renamed.name, GEMBA_WALK_BOARD_NAME);
    assert!(renamed.done_requires_verification);
    Ok(())
}

/// Column WIP limits survive the export → parse → import round-trip — the
/// one flow-control mechanism a board carries (the pre-fix format dropped
/// it silently: `columns_from_parsed` rebuilt every column without a
/// limit).
#[test]
fn export_import_round_trip_preserves_wip_limits() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[1] = ColumnDef::new("Ready".into(), TaskStatus::Ready, 1).with_wip_limit(2);
    let board = svc.board_create(owner, "WIP Round Trip", &columns)?;
    let report = svc.task_list(board.id, None)?;
    let markdown = export_board_to_mermaid(&board, &report.tasks);
    let parsed = parse_mermaid_kanban(&markdown)?;
    let (imported, _) = svc.board_import(owner, "WIP Round Trip 2", &parsed)?;
    let ready = imported
        .columns
        .iter()
        .find(|column| column.status == TaskStatus::Ready)
        .expect("Ready column imported");
    assert_eq!(
        ready.wip_limit,
        Some(2),
        "the WIP limit survives the round-trip"
    );
    Ok(())
}

/// Pause exactly one operation before its write, commit a competing operation,
/// then release it. On the old path the paused operation has read a stale Task;
/// on the repaired path its transformation receives the competing commit.
fn interleave_task_writes<T: Send>(
    svc: &KanbanService,
    paused: impl FnOnce() -> T + Send,
    competing: impl FnOnce(),
) -> T {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let timeout = std::time::Duration::from_secs(10);
    *svc.before_task_write.lock().expect("scheduling hook lock") = Some(Box::new(move || {
        entered_tx.send(()).expect("announce write boundary");
        release_rx
            .recv_timeout(timeout)
            .expect("release paused writer");
    }));
    std::thread::scope(|scope| {
        let writer = scope.spawn(paused);
        entered_rx
            .recv_timeout(timeout)
            .expect("writer reached boundary");
        competing();
        release_tx.send(()).expect("release writer");
        writer.join().expect("writer thread completed")
    })
}

/// Pause exactly one board operation before its write, commit a competing
/// board operation, then release it. On the old read-modify-write path the
/// paused operation writes its stale snapshot; on the repaired path its
/// mutation applies to the competing commit.
fn interleave_board_writes<T: Send>(
    svc: &KanbanService,
    paused: impl FnOnce() -> T + Send,
    competing: impl FnOnce(),
) -> T {
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let timeout = std::time::Duration::from_secs(10);
    *svc.before_board_write
        .lock()
        .expect("board scheduling hook lock") = Some(Box::new(move || {
        entered_tx.send(()).expect("announce board write boundary");
        release_rx
            .recv_timeout(timeout)
            .expect("release paused board writer");
    }));
    std::thread::scope(|scope| {
        let writer = scope.spawn(paused);
        entered_rx
            .recv_timeout(timeout)
            .expect("writer reached board boundary");
        competing();
        release_tx.send(()).expect("release board writer");
        writer.join().expect("writer thread completed")
    })
}

#[test]
fn interleaved_comments_moves_and_deliverables_preserve_each_other() {
    // Both write orders for comment/move and comment/deliverable, plus two
    // independent appends of each kind. Each case uses the real service API.
    for pair in [
        (0, 1),
        (1, 0),
        (0, 2),
        (2, 0),
        (0, 0),
        (2, 2),
        (1, 2),
        (2, 1),
    ] {
        let (svc, board, owner) = make_service_with_board();
        let task = svc
            .task_create(board.id, TaskSpec::new("Unchanged title".into()), owner)
            .expect("task create");
        let apply = |operation, body: &str| match operation {
            0 => svc.task_comment(task.id, owner, body).map(|_| ()),
            1 => svc.task_move(task.id, TaskStatus::Ready, owner).map(|_| ()),
            2 => svc.task_add_deliverable(task.id, body, owner).map(|_| ()),
            _ => unreachable!("fixture operation"),
        };
        interleave_task_writes(
            &svc,
            || apply(pair.0, "paused"),
            || {
                apply(pair.1, "competing").expect("competing operation");
            },
        )
        .expect("paused operation");
        let stored = svc
            .task_get(task.id)
            .expect("task read")
            .expect("task survives");
        let bodies: Vec<_> = stored.comments.iter().map(|c| c.body.as_str()).collect();
        let expected_comments: Vec<_> = [(pair.1, "competing"), (pair.0, "paused")]
            .into_iter()
            .filter_map(|(op, body)| (op == 0).then_some(body))
            .collect();
        let expected_deliverables: Vec<_> = [(pair.1, "competing"), (pair.0, "paused")]
            .into_iter()
            .filter_map(|(op, body)| (op == 2).then_some(body))
            .collect();
        assert_eq!(bodies, expected_comments, "comment preservation: {pair:?}");
        assert_eq!(
            stored.deliverables, expected_deliverables,
            "deliverables: {pair:?}"
        );
        assert_eq!(
            stored.status,
            if pair.0 == 1 || pair.1 == 1 {
                TaskStatus::Ready
            } else {
                TaskStatus::Backlog
            },
            "status: {pair:?}"
        );

        let mut expected = task.clone();
        expected.status = stored.status;
        expected.comments = stored.comments.clone();
        expected.deliverables = stored.deliverables.clone();
        expected.updated_at = stored.updated_at;
        assert_eq!(stored, expected, "all unrelated fields: {pair:?}");
        assert_eq!(
            svc.task_list(board.id, None)
                .expect("indexed read")
                .tasks
                .len(),
            1
        );
    }
}

#[test]
fn remaining_task_mutations_preserve_interleaved_comments_in_both_orders() {
    for operation in ["claim", "unassign", "update", "verify", "reopen"] {
        for comment_first in [false, true] {
            let (svc, board, owner) = make_service_with_board();
            let spec = TaskSpec::new("Original".into())
                .with_description("Keep description".into())
                .with_criteria(vec![VerificationCriterion::new("Keep criterion".into())]);
            let task = svc.task_create(board.id, spec, owner).expect("task create");
            if operation == "unassign" {
                svc.task_claim(task.id, owner).expect("claim fixture");
            }
            if matches!(operation, "verify" | "reopen") {
                for status in [
                    TaskStatus::Ready,
                    TaskStatus::InProgress,
                    TaskStatus::Review,
                ] {
                    svc.task_move(task.id, status, owner)
                        .expect("review fixture");
                }
            }
            if operation == "reopen" {
                svc.task_verify(task.id, "Confirmed", owner)
                    .expect("done fixture");
            }
            let before = svc.require_task(task.id).expect("fixture read");
            let mutate = || match operation {
                "claim" => svc.task_claim(task.id, owner).map(|_| ()),
                "unassign" => svc.task_unassign(task.id, owner).map(|_| ()),
                "update" => svc
                    .task_update(
                        task.id,
                        owner,
                        Some("Edited".into()),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                    )
                    .map(|_| ()),
                "verify" => svc.task_verify(task.id, "Confirmed", owner).map(|_| ()),
                "reopen" => svc.task_reopen(task.id, owner).map(|_| ()),
                _ => unreachable!("fixture operation"),
            };
            let comment = || svc.task_comment(task.id, owner, "Keep comment").map(|_| ());
            if comment_first {
                interleave_task_writes(&svc, mutate, || {
                    comment().expect("competing comment");
                })
                .expect("paused mutation");
            } else {
                interleave_task_writes(&svc, comment, || {
                    mutate().expect("competing mutation");
                })
                .expect("paused comment");
            }
            let stored = svc.require_task(task.id).expect("read committed task");
            let mut expected = before;
            match operation {
                "claim" => expected.assignee = Some(owner),
                "unassign" => expected.assignee = None,
                "update" => expected.title = "Edited".into(),
                "verify" => {
                    expected.status = TaskStatus::Done;
                    let verification = stored.verification.clone().expect("verification survives");
                    assert!(verification.passed);
                    assert_eq!(verification.verifier, owner);
                    assert!(verification.reasoning.contains("Keep criterion"));
                    expected.verification = Some(verification);
                }
                "reopen" => {
                    expected.status = TaskStatus::InProgress;
                    expected.verification = None;
                }
                _ => unreachable!("fixture operation"),
            }
            let (comments, _) = svc
                .task_comments_since(task.id, 0)
                .expect("comment readback");
            assert_eq!(
                comments.iter().filter(|c| c.body == "Keep comment").count(),
                1
            );
            assert_eq!(comments.len(), 1);
            assert!(
                comments
                    .iter()
                    .all(|c| c.task_id == task.id && c.author == owner)
            );
            expected.comments = comments;
            expected.updated_at = stored.updated_at;
            assert_eq!(
                stored, expected,
                "{operation}, comment_first={comment_first}"
            );
        }
    }
}

#[test]
fn interleaved_moves_validate_current_status_and_leave_failed_changes_unwritten() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Move".into()), owner)
        .expect("create");
    let result = interleave_task_writes(
        &svc,
        || svc.task_move(task.id, TaskStatus::Ready, owner),
        || {
            svc.task_move(task.id, TaskStatus::Ready, owner)
                .expect("competing move");
        },
    );
    assert!(matches!(
        result,
        Err(KanbanError::InvalidTransition {
            from: TaskStatus::Ready,
            to: TaskStatus::Ready,
            ..
        })
    ));
    let committed = svc.require_task(task.id).expect("task survives");
    // A legitimate forward move still works; a skipped column still fails.
    assert!(matches!(
        svc.task_move(task.id, TaskStatus::Done, owner),
        Err(KanbanError::InvalidTransition {
            from: TaskStatus::Ready,
            to: TaskStatus::Done,
            ..
        })
    ));
    assert_eq!(
        svc.require_task(task.id).expect("unchanged on failure"),
        committed
    );
    svc.task_move(task.id, TaskStatus::InProgress, owner)
        .expect("legitimate next move");
}

#[test]
fn interleaved_mutations_recheck_revoked_assignee_authority() {
    for operation in ["comment", "move", "deliverable"] {
        let (svc, board, owner) = make_service_with_board();
        let task = svc
            .task_create(board.id, TaskSpec::new("Authority".into()), owner)
            .expect("create");
        let assignee = WebID::new();
        svc.task_claim(task.id, assignee).expect("claim");
        let result = interleave_task_writes(
            &svc,
            || match operation {
                "comment" => svc
                    .task_comment(task.id, assignee, "Not authorized")
                    .map(|_| ()),
                "move" => svc
                    .task_move(task.id, TaskStatus::Ready, assignee)
                    .map(|_| ()),
                "deliverable" => svc
                    .task_add_deliverable(task.id, "Not authorized", assignee)
                    .map(|_| ()),
                _ => unreachable!("fixture operation"),
            },
            || {
                svc.task_unassign(task.id, owner).expect("revoke authority");
            },
        );
        assert!(
            matches!(result, Err(KanbanError::PermissionDenied(_))),
            "{operation}"
        );
        let stored = svc.require_task(task.id).expect("task survives");
        assert_eq!(stored.assignee, None);
        assert_eq!(stored.status, TaskStatus::Backlog);
        assert!(stored.comments.is_empty() && stored.deliverables.is_empty());
        svc.task_comment(task.id, owner, "Owner still authorized")
            .expect("owner remains authorized");
    }
}

#[test]
fn interleaved_lifecycle_changes_validate_the_current_status() {
    for operation in ["claim", "verify", "reopen"] {
        let (svc, board, owner) = make_service_with_board();
        let task = svc
            .task_create(board.id, TaskSpec::new("Lifecycle".into()), owner)
            .expect("create");
        let initial_status = match operation {
            "claim" => TaskStatus::Ready,
            "verify" => TaskStatus::Review,
            "reopen" => TaskStatus::Done,
            _ => unreachable!("fixture operation"),
        };
        for status in [
            TaskStatus::Ready,
            TaskStatus::InProgress,
            TaskStatus::Review,
            TaskStatus::Done,
        ] {
            svc.task_move(task.id, status, owner)
                .expect("initial lifecycle");
            if status == initial_status {
                break;
            }
        }
        let result = interleave_task_writes(
            &svc,
            || match operation {
                "claim" => svc.task_claim(task.id, owner),
                "verify" => svc
                    .task_verify(task.id, "Confirmed", owner)
                    .map(|(task, _)| task),
                "reopen" => svc.task_reopen(task.id, owner),
                _ => unreachable!("fixture operation"),
            },
            || {
                let target = if operation == "reopen" {
                    TaskStatus::Review
                } else {
                    TaskStatus::InProgress
                };
                svc.task_move(task.id, target, owner)
                    .expect("competing lifecycle change");
            },
        );
        // Verify is a move to Done and keeps the transition error; claim
        // and reopen are not column moves and name the status they need.
        assert!(
            matches!(
                (operation, &result),
                ("verify", Err(KanbanError::InvalidTransition { .. }))
                    | (
                        "claim" | "reopen",
                        Err(KanbanError::NotInRequiredStatus { .. })
                    )
            ),
            "{operation}: {result:?}"
        );
        let stored = svc.require_task(task.id).expect("task survives");
        assert_eq!(
            stored.status,
            if operation == "reopen" {
                TaskStatus::Review
            } else {
                TaskStatus::InProgress
            }
        );
        assert_eq!(stored.assignee, None);
        assert_eq!(stored.verification, None);
    }
}

#[test]
fn interleaved_disjoint_edits_preserve_current_fields_and_explicit_clears() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(
            board.id,
            TaskSpec::new("Original".into()).with_description("Clear me".into()),
            owner,
        )
        .expect("create");
    interleave_task_writes(
        &svc,
        || {
            svc.task_update(
                task.id,
                owner,
                Some("Edited".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            )
        },
        || {
            svc.task_update(
                task.id,
                owner,
                None,
                Some(None),
                None,
                None,
                Some(vec!["Kept label".into()]),
                None,
                None,
            )
            .expect("competing edit");
        },
    )
    .expect("paused edit");
    let stored = svc.require_task(task.id).expect("task survives");
    assert_eq!(stored.title, "Edited");
    assert_eq!(stored.description, None);
    assert_eq!(stored.labels, ["Kept label"]);
}

#[test]
fn interleaved_claims_do_not_replace_the_successful_assignee() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Claim".into()), owner)
        .expect("create");
    let winner = WebID::new();
    let result = interleave_task_writes(
        &svc,
        || svc.task_claim(task.id, owner),
        || {
            svc.task_claim(task.id, winner).expect("competing claim");
        },
    );
    assert!(matches!(result, Err(KanbanError::PermissionDenied(_))));
    assert_eq!(
        svc.require_task(task.id).expect("task survives").assignee,
        Some(winner)
    );
}

#[test]
fn task_mutations_preserve_typed_missing_task_and_authorization_errors() {
    for operation in [
        "move",
        "claim",
        "verify",
        "unassign",
        "update",
        "reopen",
        "comment",
        "deliverable",
        "spawn",
        "delete",
    ] {
        let (svc, board, owner) = make_service_with_board();
        let task = svc
            .task_create(board.id, TaskSpec::new("Protected".into()), owner)
            .expect("create");
        let stranger = WebID::new();
        let apply = |id, actor| match operation {
            "move" => svc.task_move(id, TaskStatus::Ready, actor).map(|_| ()),
            "claim" => svc.task_claim(id, actor).map(|_| ()),
            "verify" => svc.task_verify(id, "Confirmed", actor).map(|_| ()),
            "unassign" => svc.task_unassign(id, actor).map(|_| ()),
            "update" => svc
                .task_update(
                    id,
                    actor,
                    Some("Unauthorized".into()),
                    None,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
                .map(|_| ()),
            "reopen" => svc.task_reopen(id, actor).map(|_| ()),
            "comment" => svc.task_comment(id, actor, "Unauthorized").map(|_| ()),
            "deliverable" => svc
                .task_add_deliverable(id, "Unauthorized", actor)
                .map(|_| ()),
            "spawn" => svc.task_for_spawn(id, actor).map(|_| ()),
            "delete" => svc.task_delete(id, actor).map(|_| ()),
            _ => unreachable!("fixture operation"),
        };
        let missing = hkask_types::id::TaskId::new();
        assert!(
            matches!(apply(missing, owner), Err(KanbanError::NotFound(ref error))
            if error.id == missing.to_string() && error.entity_type == "task"),
            "{operation}"
        );
        if operation == "claim" {
            // Self-claim is deliberately open to a new actor, but cannot
            // replace an existing assignment.
            svc.task_claim(task.id, owner).expect("claim fixture");
        }
        let before = svc
            .require_task(task.id)
            .expect("before unauthorized mutation");
        assert!(
            matches!(
                apply(task.id, stranger),
                Err(KanbanError::PermissionDenied(_))
            ),
            "{operation}"
        );
        assert_eq!(svc.require_task(task.id).expect("after refusal"), before);
    }
}

#[test]
fn interleaved_deletion_returns_not_found_without_resurrecting_task_or_index() {
    for delete_board in [false, true] {
        let (svc, board, owner) = make_service_with_board();
        let task = svc
            .task_create(board.id, TaskSpec::new("Delete".into()), owner)
            .expect("create");
        let result = interleave_task_writes(
            &svc,
            || svc.task_comment(task.id, owner, "Too late"),
            || {
                if delete_board {
                    svc.board_delete(board.id, owner).expect("delete board");
                } else {
                    svc.task_delete(task.id, owner).expect("delete task");
                }
            },
        );
        assert!(
            matches!(result, Err(KanbanError::NotFound(ref missing)) if missing.id == task.id.to_string())
        );
        assert!(svc.task_get(task.id).expect("read missing task").is_none());
        if !delete_board {
            assert!(
                svc.task_list(board.id, None)
                    .expect("empty index")
                    .tasks
                    .is_empty()
            );
        }
    }
}

/// Card 84c7e7b8 class pin: `board_rename`'s contract promises the board
/// h_mem is updated in place — same h_mem id, PKO procedure anchoring
/// preserved. The prior resolve-then-`HMemStore::update` form re-keyed the
/// row (delete + reinsert, new ID) on every rename, breaking that contract
/// the same way the task path's writes did.
#[test]
fn board_rename_preserves_the_board_row_h_mem_id() {
    let (svc, board, _owner) = make_service_with_board();
    let before = svc
        .store
        .query_by_entity_attribute(
            &hkask_storage::EntityRef::from("kanban:board"),
            &board.id.to_string(),
        )
        .unwrap()
        .into_iter()
        .next()
        .expect("the board row exists")
        .id;
    svc.board_rename(board.owner, board.id, "Renamed").unwrap();
    let after = svc
        .store
        .query_by_entity_attribute(
            &hkask_storage::EntityRef::from("kanban:board"),
            &board.id.to_string(),
        )
        .unwrap()
        .into_iter()
        .next()
        .expect("the board row exists after the rename")
        .id;
    assert_eq!(
        before, after,
        "the board row's h_mem ID must be stable across a rename — the contract promises in-place update (PKO anchoring preserved)"
    );
    assert_eq!(
        svc.board_get(board.id)
            .unwrap()
            .expect("board reads back")
            .name,
        "Renamed",
        "the rename lands"
    );
}

#[test]
fn task_create_rejects_unknown_board() {
    let svc = KanbanService::new(make_store());
    let result = svc.task_create(BoardId::new(), TaskSpec::new("Test".into()), WebID::new());
    assert!(result.is_err());
}

/// expect: "Creating a task never publishes its payload without its board-membership index."
/// [P3] Motivating: Generative Space — a task is usable only as part of its board.
/// [P2] Constraining: Transparent Imperfection — a failed compound write leaves no hidden task.
/// pre: a board exists and insertion of its task-index row is forced to fail
/// post: task creation fails and neither task payload nor board index row exists
#[test]
fn task_create_atomic_when_index_insert_fails() -> anyhow::Result<()> {
    let env = fault_env()?;
    env.driver.execute_batch(
        "CREATE TRIGGER reject_task_index_insert BEFORE INSERT ON hmems
         WHEN NEW.entity LIKE 'kanban:board_tasks:%'
         BEGIN SELECT RAISE(FAIL, 'forced task index failure'); END;",
    )?;

    assert!(
        env.service
            .task_create(env.board.id, TaskSpec::new("Task".into()), env.owner)
            .is_err()
    );
    assert!(env.service.task_list(env.board.id, None)?.tasks.is_empty());
    assert!(
        env.store
            .query_by_entity(&hkask_storage::EntityRef::from("kanban:task"))?
            .is_empty()
    );
    assert!(
        env.store
            .query_by_entity(&hkask_storage::EntityRef::from(format!(
                "kanban:board_tasks:{}",
                env.board.id
            )))?
            .is_empty()
    );
    Ok(())
}

#[test]
fn task_create_validates_goal_citations() {
    // The functional–technical join: a task may cite the goal criteria it
    // advances. Citations are validated at creation — the goal must exist,
    // the index must be in range, and the text must match verbatim — and
    // captured on the task as documentation of the immutable
    // goal.
    let (svc, board, owner) = make_service_with_board();
    let goal = svc
        .goal_create(
            crate::GoalDeclaration {
                goal_text: "The user can see which work serves which goal".into(),
                criteria: vec![
                    VerificationCriterion::new("criterion 0 is observable".into()),
                    VerificationCriterion::new("criterion 1 is observable".into()),
                ],
                task_id: None,
                source: crate::GoalSource {
                    interaction_id: "source-turn".into(),
                    session_id: "test-session".into(),
                    source: "explicit-spec".into(),
                },
                forecast: None,
                supersedes: None,
            },
            owner,
        )
        .unwrap();

    let valid_citation = CriterionCitation {
        goal_id: goal.id,
        criterion_index: 1,
        criterion_text: "criterion 1 is observable".into(),
    };
    let mut spec = TaskSpec::new("Cited task".into());
    spec.advances = vec![valid_citation];
    let task = svc.task_create(board.id, spec, owner).unwrap();
    assert_eq!(task.advances.len(), 1);
    assert_eq!(task.advances[0].criterion_index, 1);
    // The citation persists with the task.
    let reloaded = svc.task_get(task.id).unwrap().expect("task persists");
    assert_eq!(reloaded.advances.len(), 1);

    // Unknown goal → NotFound.
    let mut spec = TaskSpec::new("Ghost goal".into());
    spec.advances = vec![CriterionCitation {
        goal_id: hkask_types::id::GoalID::new(),
        criterion_index: 0,
        criterion_text: "criterion 0 is observable".into(),
    }];
    assert!(svc.task_create(board.id, spec, owner).is_err());

    // Out-of-range index → rejected.
    let mut spec = TaskSpec::new("Bad index".into());
    spec.advances = vec![CriterionCitation {
        goal_id: goal.id,
        criterion_index: 5,
        criterion_text: "criterion 5 is observable".into(),
    }];
    assert!(svc.task_create(board.id, spec, owner).is_err());

    // Text mismatch → rejected: the citation must quote the goal's
    // criterion verbatim, so the documentation cannot silently diverge
    // from the goal.
    let mut spec = TaskSpec::new("Drifted text".into());
    spec.advances = vec![CriterionCitation {
        goal_id: goal.id,
        criterion_index: 0,
        criterion_text: "a paraphrase, not the criterion".into(),
    }];
    assert!(svc.task_create(board.id, spec, owner).is_err());
}

#[test]
fn task_update_replaces_and_validates_goal_citations() {
    // `advances` on task_update replaces the citation list and re-anchors
    // each citation against the live goal store — an invalid replacement
    // is rejected and leaves the task's existing citations untouched.
    let (svc, board, owner) = make_service_with_board();
    let goal = svc
        .goal_create(
            crate::GoalDeclaration {
                goal_text: "The user can see which work serves which goal".into(),
                criteria: vec![
                    VerificationCriterion::new("criterion 0 is observable".into()),
                    VerificationCriterion::new("criterion 1 is observable".into()),
                ],
                task_id: None,
                source: crate::GoalSource {
                    interaction_id: "source-turn".into(),
                    session_id: "test-session".into(),
                    source: "explicit-spec".into(),
                },
                forecast: None,
                supersedes: None,
            },
            owner,
        )
        .unwrap();
    let task = svc
        .task_create(board.id, TaskSpec::new("Cited task".into()), owner)
        .unwrap();
    assert!(task.advances.is_empty());

    let updated = svc
        .task_update(
            task.id,
            owner,
            None,
            None,
            None,
            None,
            None,
            Some(vec![CriterionCitation {
                goal_id: goal.id,
                criterion_index: 0,
                criterion_text: "criterion 0 is observable".into(),
            }]),
            None,
        )
        .unwrap();
    assert_eq!(updated.advances.len(), 1);

    // An out-of-range replacement is rejected; the prior citation stands.
    let bad = svc.task_update(
        task.id,
        owner,
        None,
        None,
        None,
        None,
        None,
        Some(vec![CriterionCitation {
            goal_id: goal.id,
            criterion_index: 9,
            criterion_text: "criterion 9 is observable".into(),
        }]),
        None,
    );
    assert!(bad.is_err());
    let reloaded = svc.task_get(task.id).unwrap().expect("task persists");
    assert_eq!(reloaded.advances.len(), 1);
    assert_eq!(reloaded.advances[0].criterion_index, 0);
}

#[test]
fn task_list_unfiltered() {
    let (svc, board, owner) = make_service_with_board();
    svc.task_create(board.id, TaskSpec::new("T1".into()), owner)
        .unwrap();
    let spec = TaskSpec::new("T2".into())
        .with_criteria(vec![VerificationCriterion::new("compile".into())]);
    svc.task_create(board.id, spec, owner).unwrap();

    let tasks = svc.task_list(board.id, None).unwrap().tasks;
    assert_eq!(tasks.len(), 2);
    // The criteria text round-trips through the list — a reader sees what
    // "done" means, not just how many criteria exist. The TaskInfo wire
    // projection maps this text 1:1.
    let t2 = tasks.iter().find(|t| t.title == "T2").unwrap();
    assert_eq!(t2.criteria.len(), 1);
    assert_eq!(t2.criteria[0].description, "compile");
}

#[test]
fn task_list_filter_by_status() {
    let (svc, board, owner) = make_service_with_board();
    let t1 = svc
        .task_create(board.id, TaskSpec::new("T1".into()), owner)
        .unwrap();
    svc.task_move(t1.id, TaskStatus::Ready, owner).unwrap();
    svc.task_move(t1.id, TaskStatus::InProgress, owner).unwrap();

    svc.task_create(board.id, TaskSpec::new("T2".into()), owner)
        .unwrap();

    let backlog = svc
        .task_list(board.id, Some(TaskStatus::Backlog))
        .unwrap()
        .tasks;
    assert_eq!(backlog.len(), 1);

    let in_progress = svc
        .task_list(board.id, Some(TaskStatus::InProgress))
        .unwrap()
        .tasks;
    assert_eq!(in_progress.len(), 1);
}

#[test]
fn task_move_forward() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();

    let t = svc.task_move(task.id, TaskStatus::Ready, owner).unwrap();
    assert_eq!(t.status, TaskStatus::Ready);

    let t = svc
        .task_move(task.id, TaskStatus::InProgress, owner)
        .unwrap();
    assert_eq!(t.status, TaskStatus::InProgress);
}

/// expect: "A Gemba walk card reaches Done only through verification" [P9]
#[test]
fn gemba_walk_done_requires_task_verify() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc
        .board_create(owner, GEMBA_WALK_BOARD_NAME, &make_default_columns())
        .expect("board");
    let task = svc
        .task_create(board.id, TaskSpec::new("Observed alert".into()), owner)
        .expect("card");
    svc.task_move(task.id, TaskStatus::Ready, owner)
        .expect("triage");
    svc.task_move(task.id, TaskStatus::InProgress, owner)
        .expect("action");
    svc.task_move(task.id, TaskStatus::Review, owner)
        .expect("review");
    let before = svc.task_get(task.id).expect("read").expect("card");
    assert!(matches!(
        svc.task_move(task.id, TaskStatus::Done, owner),
        Err(KanbanError::InvalidTransition {
            task: refused,
            from: TaskStatus::Review,
            to: TaskStatus::Done,
        }) if refused == task.id
    ));
    let after = svc.task_get(task.id).expect("read").expect("card");
    assert_eq!(
        serde_json::to_value(&after).expect("serialize task"),
        serde_json::to_value(&before).expect("serialize task"),
        "a refused bypass must not persist any task mutation"
    );
    assert!(after.verification.is_none());
    let (verified, _) = svc
        .task_verify(task.id, "Observation and reviewer decision", owner)
        .expect("verify");
    assert_eq!(verified.status, TaskStatus::Done);
}

#[test]
fn task_move_rejects_skip() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();

    let result = svc.task_move(task.id, TaskStatus::InProgress, owner);
    assert!(result.is_err());
}

#[test]
fn task_move_uses_custom_board_column_order() {
    let (svc, board, owner) = make_service_with_three_column_board("Three columns");
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();

    let task = svc
        .task_move(task.id, TaskStatus::InProgress, owner)
        .unwrap();
    assert_eq!(task.status, TaskStatus::InProgress);

    let task = svc.task_move(task.id, TaskStatus::Done, owner).unwrap();
    assert_eq!(task.status, TaskStatus::Done);
}

#[test]
fn task_claim_records_authenticated_actor() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();
    let agent = WebID::new();

    let assigned = svc.task_claim(task.id, agent).unwrap();
    assert_eq!(assigned.assignee, Some(agent));
    assert!(matches!(
        svc.task_claim(task.id, WebID::new()),
        Err(super::KanbanError::PermissionDenied(_))
    ));
}

#[test]
fn task_claim_rejects_in_progress_task() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();
    // Move to InProgress (not claimable)
    svc.task_move(task.id, TaskStatus::Ready, owner).unwrap();
    svc.task_move(task.id, TaskStatus::InProgress, owner)
        .unwrap();

    let err = svc.task_claim(task.id, WebID::new()).unwrap_err();
    assert!(
        matches!(err, super::KanbanError::NotInRequiredStatus { .. }),
        "claiming an InProgress task names the status it needs, got: {err}"
    );
    // mcp-tool-review KK-07 pin: the refusal used to read "cannot move
    // from in_progress to in_progress".
    let message = err.to_string();
    assert!(
        message.contains("cannot be claimed")
            && message.contains("in_progress")
            && message.contains("backlog or ready"),
        "{message}"
    );
}

#[test]
fn task_claim_rejects_done_task() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();
    // Move all the way to Done (not claimable)
    svc.task_move(task.id, TaskStatus::Ready, owner).unwrap();
    svc.task_move(task.id, TaskStatus::InProgress, owner)
        .unwrap();
    svc.task_move(task.id, TaskStatus::Review, owner).unwrap();
    svc.task_verify(task.id, "done", owner).unwrap();

    let err = svc.task_claim(task.id, WebID::new()).unwrap_err();
    assert!(
        matches!(err, super::KanbanError::NotInRequiredStatus { .. }),
        "claiming a Done task names the status it needs, got: {err}"
    );
}

#[test]
fn task_claim_accepts_ready_task() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();
    // Move to Ready (claimable)
    svc.task_move(task.id, TaskStatus::Ready, owner).unwrap();

    let agent = WebID::new();
    let assigned = svc.task_claim(task.id, agent).unwrap();
    assert_eq!(assigned.assignee, Some(agent));
    assert_eq!(assigned.status, TaskStatus::Ready);
}

#[test]
fn task_verify_pass() {
    let (svc, board, owner) = make_service_with_board();
    let spec = TaskSpec::new("Test".into())
        .with_criteria(vec![VerificationCriterion::new("compile".into())]);
    let task = svc.task_create(board.id, spec, owner).unwrap();

    svc.task_move(task.id, TaskStatus::Ready, owner).unwrap();
    svc.task_move(task.id, TaskStatus::InProgress, owner)
        .unwrap();
    svc.task_move(task.id, TaskStatus::Review, owner).unwrap();

    let (verified, verification) = svc
        .task_verify(task.id, "The code compiles successfully", owner)
        .unwrap();
    assert_eq!(verified.status, TaskStatus::Done);
    assert!(verified.verification.as_ref().unwrap().passed);
    assert!(
        verification
            .reasoning
            .contains("not a native human acceptance"),
        "verification must not claim native human authority: {}",
        verification.reasoning
    );
    assert!(!verification.reasoning.contains("User feedback received"));
}

/// expect: "A full Done column refuses owner evidence without changing the task."
#[test]
fn task_verify_full_done_preserves_stored_task() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[4] = ColumnDef::new("Completed".into(), TaskStatus::Done, 4).with_wip_limit(1);
    let board = svc.board_create_with_policy(owner, "Limited Done", &columns, Some(true))?;
    let first = svc.task_create(board.id, TaskSpec::new("Occupant".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Waiting".into()), owner)?;
    for task in [&first, &second] {
        for status in [
            TaskStatus::Ready,
            TaskStatus::InProgress,
            TaskStatus::Review,
        ] {
            svc.task_move(task.id, status, owner)?;
        }
    }
    svc.task_verify(first.id, "owner receipt", owner)?;
    // A failed receipt already exists: refusal must preserve it, not just None.
    svc.task_verify(second.id, " ", owner)?;
    let before = svc.task_get(second.id)?.expect("waiting task");
    let occupant = svc.task_get(first.id)?.expect("completed task");
    assert!(matches!(
        svc.task_verify(second.id, "new owner receipt", owner),
        Err(KanbanError::WipLimitExceeded { column, limit: 1, current: 1 })
            if column == "Completed"
    ));
    let after = svc.task_get(second.id)?.expect("waiting task");
    assert_eq!(
        serde_json::to_value(&after)?,
        serde_json::to_value(&before)?
    );
    assert_eq!(after.status, TaskStatus::Review);
    assert!(!after.verification.as_ref().expect("prior receipt").passed);
    assert_eq!(
        serde_json::to_value(svc.task_get(first.id)?.expect("completed task"))?,
        serde_json::to_value(&occupant)?
    );
    assert_eq!(
        svc.task_list(board.id, Some(TaskStatus::Done))?.tasks.len(),
        1
    );
    Ok(())
}

/// expect: "Competing owner receipts for the last Done slot admit exactly one."
/// Uses the production pooled file driver, not a single-connection in-memory store.
#[test]
fn task_verify_competing_done_admissions_preserve_stored_state() -> anyhow::Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("done-admission.sqlite");
    let pool = hkask_storage::SqliteDriver::file_pool_with_schema(
        path.to_str().expect("utf-8 temp path"),
    )?;
    let store = HMemStore::from_driver(std::sync::Arc::new(hkask_storage::SqliteDriver::new(pool)));
    let svc = KanbanService::new(store);
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[4] = ColumnDef::new("Done".into(), TaskStatus::Done, 4).with_wip_limit(1);
    let board = svc.board_create_with_policy(owner, "Competing Done", &columns, Some(true))?;
    let first = svc.task_create(board.id, TaskSpec::new("First".into()), owner)?;
    let second = svc.task_create(board.id, TaskSpec::new("Second".into()), owner)?;
    let mut before = Vec::new();
    for task in [&first, &second] {
        for status in [
            TaskStatus::Ready,
            TaskStatus::InProgress,
            TaskStatus::Review,
        ] {
            svc.task_move(task.id, status, owner)?;
        }
        before.push(svc.task_get(task.id)?.expect("review task"));
    }
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles = [first.id, second.id].map(|id| {
        let svc = svc.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            svc.task_verify(id, "owner evidence, not human acceptance", owner)
        })
    });
    let results = handles.map(|handle| handle.join().expect("verifier thread"));
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    for (before, result) in before.iter().zip(results.iter()) {
        let stored = svc.task_get(before.id)?.expect("stored task");
        match result {
            Ok((task, receipt)) => {
                assert_eq!(stored.status, TaskStatus::Done);
                assert!(receipt.passed);
                assert_eq!(receipt.verifier, owner);
                assert_eq!(serde_json::to_value(&stored)?, serde_json::to_value(task)?);
            }
            Err(KanbanError::WipLimitExceeded {
                column,
                limit: 1,
                current: 1,
            }) => {
                assert_eq!(column, "Done");
                assert_eq!(
                    serde_json::to_value(&stored)?,
                    serde_json::to_value(before)?
                );
                assert_eq!(stored.status, TaskStatus::Review);
                assert!(stored.verification.is_none());
            }
            other => panic!("unexpected admission result: {other:?}"),
        }
    }
    let tasks = svc.task_list(board.id, None)?.tasks;
    assert_eq!(tasks.len(), 2);
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task.status == TaskStatus::Done)
            .count(),
        1
    );
    assert_eq!(
        tasks
            .iter()
            .filter(|task| task.verification.is_some())
            .count(),
        1
    );
    Ok(())
}

#[test]
fn task_verify_rejects_non_review() {
    let (svc, board, owner) = make_service_with_board();
    let task = svc
        .task_create(board.id, TaskSpec::new("Test".into()), owner)
        .unwrap();

    let result = svc.task_verify(task.id, "evidence", owner);
    assert!(result.is_err());
}

#[test]
fn board_get_succeeds() {
    let (svc, board, _owner) = make_service_with_board();
    let retrieved = svc.board_get(board.id).unwrap();
    assert!(retrieved.is_some());
    assert_eq!(retrieved.unwrap().name, "Test Board");
}

#[test]
fn board_isolation() {
    assert_boards_isolated_by_owner();
}

#[test]
fn board_delete_refuses_non_owner_at_the_service_boundary() {
    let store = make_store();
    let service = KanbanService::new(store);
    let owner = WebID::new();
    let other = WebID::new();
    let board = service
        .board_create(owner, "Board", &make_default_columns())
        .expect("board");
    service
        .task_create(board.id, TaskSpec::new("T1".into()), owner)
        .expect("task");

    let error = service
        .board_delete(board.id, other)
        .expect_err("a non-owner must not delete the board");
    assert!(
        matches!(error, KanbanError::PermissionDenied(_)),
        "unexpected error: {error}"
    );
    assert!(service.board_get(board.id).expect("query board").is_some());
    assert_eq!(
        service
            .task_list(board.id, None)
            .expect("task list")
            .tasks
            .len(),
        1
    );
}

#[test]
fn board_delete_removes_board_and_tasks() {
    let store = make_store();
    let service = KanbanService::new(store.clone());
    let owner = WebID::new();
    let board = service
        .board_create(owner, "Board", &make_default_columns())
        .expect("board");
    service
        .task_create(board.id, TaskSpec::new("T1".into()), owner)
        .expect("first task");
    service
        .task_create(board.id, TaskSpec::new("T2".into()), owner)
        .expect("second task");
    assert_eq!(
        store.count().expect("row count"),
        // board + 2 tasks + 2 index rows, plus the P1 change-counter row.
        6
    );

    let tasks_deleted = service.board_delete(board.id, owner).expect("delete board");
    assert_eq!(tasks_deleted, 2);
    assert!(service.board_get(board.id).expect("query board").is_none());
    assert!(
        service
            .board_list(&owner)
            .expect("board list")
            .boards
            .is_empty()
    );
    assert_eq!(
        store.count().expect("row count"),
        // The board, task and index rows are gone; the P1 change-counter
        // row remains — database-scoped, not board-scoped.
        1,
        "board, task and index rows must be deleted"
    );
}

#[test]
fn task_delete_removes_task_and_index_rows_but_preserves_board() {
    let store = make_store();
    let service = KanbanService::new(store.clone());
    let owner = WebID::new();
    let board = service
        .board_create(owner, "Board", &make_default_columns())
        .expect("board");
    let task = service
        .task_create(board.id, TaskSpec::new("Task".into()), owner)
        .expect("task");
    assert_eq!(
        store.count().expect("row count"),
        // board + task + index, plus the P1 change-counter row.
        4
    );

    service.task_delete(task.id, owner).expect("delete task");
    assert!(service.task_get(task.id).expect("query task").is_none());
    assert!(
        service
            .task_list(board.id, None)
            .expect("task list")
            .tasks
            .is_empty()
    );
    assert!(service.board_get(board.id).expect("query board").is_some());
    assert_eq!(
        store.count().expect("row count"),
        // the board row, plus the P1 change-counter row (database-scoped).
        2,
        "only the board row may remain"
    );
}

/// expect: "Deleting an edited task removes the current payload as well as its board index."
/// [P3] Motivating: Generative Space — an edit cannot leave invisible work after deletion.
/// [P2] Constraining: Transparent Imperfection — row-version identity changes do not weaken cleanup.
/// pre: task_update replaces the task's durable h_mem row
/// post: task_delete leaves only the board row, with no task payload or index
#[test]
fn task_delete_after_update_removes_replacement_payload() -> anyhow::Result<()> {
    let store = make_store();
    let service = KanbanService::new(store.clone());
    let owner = WebID::new();
    let board = service.board_create(owner, "Board", &make_default_columns())?;
    let task = service.task_create(board.id, TaskSpec::new("Original".into()), owner)?;
    service.task_update(
        task.id,
        owner,
        Some("Edited".into()),
        None,
        None,
        None,
        None,
        None,
        None,
    )?;
    service.task_delete(task.id, owner)?;
    assert!(service.task_get(task.id)?.is_none());
    assert!(service.task_list(board.id, None)?.tasks.is_empty());
    assert!(
        store
            .query_by_entity(&hkask_storage::EntityRef::from("kanban:task"))?
            .is_empty()
    );
    assert!(
        store
            .query_by_entity(&hkask_storage::EntityRef::from(format!(
                "kanban:board_tasks:{}",
                board.id
            )))?
            .is_empty()
    );
    assert_eq!(
        store.count()?,
        // the board row, plus the P1 change-counter row.
        2
    );
    Ok(())
}

/// expect: "Deleting a task removes its payload and board index together or removes neither."
/// [P3] Motivating: Generative Space — board membership never points at missing work.
/// [P2] Constraining: Transparent Imperfection — a failed delete preserves visible prior state.
/// pre: one task exists and deletion of its index row is forced to fail
/// post: task deletion fails while task payload, board index, and board all remain
#[test]
fn task_delete_atomic_when_index_delete_fails() -> anyhow::Result<()> {
    let env = fault_env()?;
    let task = env
        .service
        .task_create(env.board.id, TaskSpec::new("Task".into()), env.owner)?;
    env.driver.execute_batch(
        "CREATE TRIGGER reject_task_index_delete BEFORE DELETE ON hmems
         WHEN OLD.entity LIKE 'kanban:board_tasks:%'
         BEGIN SELECT RAISE(FAIL, 'forced task index delete failure'); END;",
    )?;

    assert!(env.service.task_delete(task.id, env.owner).is_err());
    assert!(env.service.task_get(task.id)?.is_some());
    assert_eq!(env.service.task_list(env.board.id, None)?.tasks.len(), 1);
    assert!(env.service.board_get(env.board.id)?.is_some());
    assert_eq!(
        env.store.count()?,
        // board + task + index, plus the P1 change-counter row.
        4
    );
    Ok(())
}

/// expect: "Deleting a board removes the board and every child row together or removes nothing."
/// [P3] Motivating: Generative Space — board lifecycle owns its complete task aggregate.
/// [P2] Constraining: Transparent Imperfection — a child failure cannot orphan or hide work.
/// pre: one board with one task exists and deletion of the task payload is forced to fail
/// post: board deletion fails while board, task payload, and index remain readable
#[test]
fn board_delete_atomic_when_child_delete_fails() -> anyhow::Result<()> {
    let env = fault_env()?;
    let task = env
        .service
        .task_create(env.board.id, TaskSpec::new("Task".into()), env.owner)?;
    env.driver.execute_batch(
        "CREATE TRIGGER reject_board_child_delete BEFORE DELETE ON hmems
         WHEN OLD.entity = 'kanban:task'
         BEGIN SELECT RAISE(FAIL, 'forced board child delete failure'); END;",
    )?;

    assert!(env.service.board_delete(env.board.id, env.owner).is_err());
    assert_board_and_task_retained(&env, &task)?;
    Ok(())
}

/// expect: "A board with an invalid procedure root cannot report successful deletion of its tasks."
/// [P2] Motivating: Transparent Imperfection — malformed roots fail without erasing work.
/// pre: board and task exist, but the root's procedure anchor is wrong (an
/// absent anchor is unreachable: the `hmems.ontology` CHECK refuses an
/// untagged row)
/// post: deletion reports an error and board, task, and index remain
#[test]
fn board_delete_rejects_invalid_root_and_retains_all_rows() -> anyhow::Result<()> {
    let other_board =
        hkask_types::HMemOntology::process("other-board", "board", "kanban").to_json_string()?;
    let env = fault_env()?;
    let task = env
        .service
        .task_create(env.board.id, TaskSpec::new("Task".into()), env.owner)?;
    env.driver.execute_batch(&format!(
        "UPDATE hmems SET ontology = '{other_board}' WHERE entity = 'kanban:board'"
    ))?;

    assert!(env.service.board_delete(env.board.id, env.owner).is_err());
    assert_board_and_task_retained(&env, &task)?;
    Ok(())
}

// ── Mermaid export/import round-trip integration tests ───────────────────
//
// These tests exercise the full round-trip through the kanban service layer:
// create a board → add tasks → export to mermaid markdown → parse the
// markdown → import as a new board → verify the new board matches the
// original's structure (columns, task titles, task order). They complement
// the unit tests in `mermaid.rs`, which cover the export/parse functions in
// isolation; these verify the service-layer wiring end-to-end.

/// Build a board with three custom columns (Backlog, In Progress, Done) and
/// populate it with tasks in each column, returning the service, board, and
/// owner for the test to drive.
fn make_board_with_tasks_for_round_trip() -> (KanbanService, Board, WebID) {
    let (svc, board, owner) = make_service_with_three_column_board("Round Trip Board");

    // Backlog tasks (created in Backlog by default).
    svc.task_create(board.id, TaskSpec::new("Backlog A".into()), owner)
        .expect("task Backlog A");
    svc.task_create(board.id, TaskSpec::new("Backlog B".into()), owner)
        .expect("task Backlog B");

    // In Progress task — move to the next configured column.
    let in_prog = svc
        .task_create(board.id, TaskSpec::new("In Progress Task".into()), owner)
        .expect("task In Progress");
    svc.task_move(in_prog.id, TaskStatus::InProgress, owner)
        .expect("move to InProgress");

    // Done task — walk through the board's configured columns.
    let done = svc
        .task_create(board.id, TaskSpec::new("Done Task".into()), owner)
        .expect("task Done");
    svc.task_move(done.id, TaskStatus::InProgress, owner)
        .expect("move to InProgress");
    svc.task_move(done.id, TaskStatus::Done, owner)
        .expect("move to Done");

    (svc, board, owner)
}

#[test]
fn export_import_round_trip_preserves_board_structure() {
    // Create a board with 3 columns and tasks in each column, export to
    // mermaid markdown, parse it, import as a new board, and verify the new
    // board has the same column names and task titles in the same order.
    let (svc, board, owner) = make_board_with_tasks_for_round_trip();

    // Export: pull tasks through the service, render to mermaid markdown.
    let tasks = svc.task_list(board.id, None).expect("task list").tasks;
    let markdown = export_board_to_mermaid(&board, &tasks);

    // Parse the exported markdown.
    let parsed = parse_mermaid_kanban(&markdown).expect("parse exported markdown");

    let (new_board, imported_count) = svc
        .board_import(owner, "Imported Board", &parsed)
        .expect("atomic board import");
    assert_eq!(imported_count, tasks.len());

    // Verify the new board's columns match the original's names and order.
    let original_names: Vec<&str> = board.columns.iter().map(|c| c.name.as_str()).collect();
    let new_names: Vec<&str> = new_board.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        new_names, original_names,
        "imported board columns should match original names and order"
    );

    // Verify task titles per column match, in order. Group the new board's
    // tasks by status and compare the title lists against the parsed markdown.
    let new_tasks = svc
        .task_list(new_board.id, None)
        .expect("new board task list")
        .tasks;
    for column in &parsed.columns {
        let target_status = new_board
            .columns
            .iter()
            .find(|c| c.name == column.name)
            .expect("column exists")
            .status;
        let mut new_titles: Vec<String> = new_tasks
            .iter()
            .filter(|t| t.status == target_status)
            .map(|t| t.title.clone())
            .collect();
        // task_list sorts by created_at descending; reverse to get creation
        // order so the comparison matches the parsed markdown's source order.
        new_titles.reverse();
        assert_eq!(
            new_titles, column.tasks,
            "task titles in column '{}' should match after round-trip",
            column.name
        );
    }
}

#[test]
fn export_parse_round_trip_handles_special_characters() {
    // Tasks with quotes, brackets, unicode, and backslashes in their titles
    // must survive the export → parse round-trip unchanged.
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let columns = vec![ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 0)];
    let board = svc
        .board_create(owner, "Special Chars Board", &columns)
        .expect("board create");

    let special_titles = vec![
        "Task with \"quotes\"",
        "Task with [brackets]",
        "Task with unicode: café ☕",
        "Task with backslash \\",
    ];
    for title in &special_titles {
        svc.task_create(board.id, TaskSpec::new((*title).to_string()), owner)
            .expect("task create");
    }

    let tasks = svc.task_list(board.id, None).expect("task list").tasks;
    let markdown = export_board_to_mermaid(&board, &tasks);
    let parsed = parse_mermaid_kanban(&markdown).expect("parse");

    // The single Backlog column should carry all four titles, in order.
    assert_eq!(parsed.columns.len(), 1);
    assert_eq!(parsed.columns[0].name, "Backlog");
    // task_list sorts by created_at descending; reverse to match creation order.
    let mut expected = special_titles.to_vec();
    expected.reverse();
    let mut actual: Vec<String> = parsed.columns[0].tasks.clone();
    actual.reverse();
    assert_eq!(actual, expected);
}

#[test]
fn export_import_round_trip_preserves_column_order() {
    // A board with columns in a specific, non-standard order must preserve
    // that order through the export → parse → import round-trip.
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    // Deliberately non-standard order: Done first, Backlog last.
    let columns = vec![
        ColumnDef::new("Done".into(), TaskStatus::Done, 0),
        ColumnDef::new("In Progress".into(), TaskStatus::InProgress, 1),
        ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 2),
    ];
    let board = svc
        .board_create(owner, "Ordered Board", &columns)
        .expect("board create");

    let tasks = svc.task_list(board.id, None).expect("task list").tasks;
    let markdown = export_board_to_mermaid(&board, &tasks);
    let parsed = parse_mermaid_kanban(&markdown).expect("parse");

    let original_order: Vec<&str> = board.columns.iter().map(|c| c.name.as_str()).collect();
    let parsed_order: Vec<&str> = parsed.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        parsed_order, original_order,
        "parsed column order should match the original board's column order"
    );

    // Import as a new board and verify the new board's columns are in the
    // same order.
    let (new_board, imported_count) = svc
        .board_import(owner, "Re-imported Ordered Board", &parsed)
        .expect("atomic board import");
    assert_eq!(imported_count, 0);
    let new_order: Vec<&str> = new_board.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        new_order, original_order,
        "imported board column order should match the original"
    );
}

#[test]
fn import_rejects_invalid_markdown() {
    // Markdown without the `kanban` directive must return an error, not panic.
    let invalid = "```mermaid\n  section Backlog\n    Task\n```";
    let result = parse_mermaid_kanban(invalid);
    assert!(
        result.is_err(),
        "markdown missing the `kanban` directive should be rejected"
    );
    let err = result.expect_err("expected error");
    assert!(
        err.to_string().contains("kanban"),
        "error message should reference the missing `kanban` directive, got: {err}"
    );
}

#[test]
fn import_empty_board() {
    // Markdown with the `kanban` directive and one `section` but no tasks
    // must parse successfully, yielding one column with zero tasks. The
    // resulting columns can then be used to create an empty board.
    let md = "```mermaid\nkanban\n%% kanban column status: backlog\n  section Backlog\n```";
    let parsed = parse_mermaid_kanban(md).expect("parse empty board");
    assert_eq!(parsed.columns.len(), 1, "should have one column");
    assert_eq!(parsed.columns[0].name, "Backlog");
    assert!(
        parsed.columns[0].tasks.is_empty(),
        "empty board should have no tasks"
    );

    // Verify the parsed columns drive the canonical aggregate import.
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let (board, imported_count) = svc
        .board_import(owner, "Empty Imported Board", &parsed)
        .expect("empty board import");
    assert_eq!(imported_count, 0);
    assert_eq!(board.columns.len(), 1);
    let tasks = svc.task_list(board.id, None).expect("task list").tasks;
    assert!(
        tasks.is_empty(),
        "imported empty board should have no tasks"
    );
}

// ── mcp-tool-review 2026-11-11 pins ─────────────────────────────────────────

/// A done task on a five-column board whose In Progress column holds
/// `wip_limit` tasks; returns the service, the owner, the done task and the
/// task occupying In Progress.
fn done_task_beside_a_full_in_progress_column() -> (
    KanbanService,
    WebID,
    hkask_types::id::TaskId,
    hkask_types::id::TaskId,
) {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let mut columns = KanbanService::standard_columns();
    columns[2] = ColumnDef::new("In Progress".into(), TaskStatus::InProgress, 2).with_wip_limit(1);
    let board = svc.board_create(owner, "Reopen WIP", &columns).unwrap();
    let done = svc
        .task_create(board.id, TaskSpec::new("Done".into()), owner)
        .unwrap();
    for status in [
        TaskStatus::Ready,
        TaskStatus::InProgress,
        TaskStatus::Review,
    ] {
        svc.task_move(done.id, status, owner).unwrap();
    }
    svc.task_verify(done.id, "confirmed", owner).unwrap();
    let occupant = svc
        .task_create(board.id, TaskSpec::new("Occupant".into()), owner)
        .unwrap();
    for status in [TaskStatus::Ready, TaskStatus::InProgress] {
        svc.task_move(occupant.id, status, owner).unwrap();
    }
    (svc, owner, done.id, occupant.id)
}

/// mcp-tool-review KK-04 pin: a reopen enters In Progress and so passes the
/// same WIP admission a move does. Probed 2026-11-11 against the installed
/// server: the move into a full WIP-1 column was refused, the reopen was
/// admitted, and the column then held two tasks.
#[test]
fn reopen_honors_the_in_progress_wip_limit() {
    let (svc, owner, done, occupant) = done_task_beside_a_full_in_progress_column();

    let refused = svc.task_reopen(done, owner);
    assert!(
        matches!(
            &refused,
            Err(KanbanError::WipLimitExceeded {
                limit: 1,
                current: 1,
                ..
            })
        ),
        "a reopen into a full column is refused like a move: {refused:?}"
    );
    let stored = svc.require_task(done).unwrap();
    assert_eq!(
        stored.status,
        TaskStatus::Done,
        "the refused task is unchanged"
    );
    assert!(stored.verification.is_some(), "its verification is kept");

    // Capacity freed: the same reopen is admitted.
    svc.task_move(occupant, TaskStatus::Review, owner).unwrap();
    let reopened = svc
        .task_reopen(done, owner)
        .expect("capacity admits the reopen");
    assert_eq!(reopened.status, TaskStatus::InProgress);
    assert_eq!(reopened.verification, None);
}

/// mcp-tool-review KK-04 pin: a board without an In Progress column has
/// nowhere for a reopened task to land. Probed 2026-11-11: the reopen
/// succeeded, the task left the export, and no move could bring it back.
#[test]
fn reopen_is_refused_on_a_board_without_an_in_progress_column() {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let columns = vec![
        ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 0),
        ColumnDef::new("Done".into(), TaskStatus::Done, 1),
    ];
    let board = svc.board_create(owner, "Two Column", &columns).unwrap();
    let task = svc
        .task_create(board.id, TaskSpec::new("Finished".into()), owner)
        .unwrap();
    svc.task_move(task.id, TaskStatus::Done, owner).unwrap();

    let refused = svc.task_reopen(task.id, owner);
    assert!(
        matches!(
            &refused,
            Err(KanbanError::InvalidTransition {
                from: TaskStatus::Done,
                to: TaskStatus::InProgress,
                ..
            })
        ),
        "{refused:?}"
    );
    assert_eq!(svc.require_task(task.id).unwrap().status, TaskStatus::Done);
}

/// mcp-tool-review KK-03 pin: a task title must carry text. Probed
/// 2026-11-11: empty and whitespace titles were created, and a board with
/// two tasks exported two and re-imported one.
#[test]
fn a_blank_task_title_is_refused_on_create_and_on_update() {
    let (svc, board, owner) = make_service_with_board();
    for blank in ["", "   ", "\t\n"] {
        let refused = svc.task_create(board.id, TaskSpec::new(blank.into()), owner);
        assert!(
            matches!(&refused, Err(KanbanError::InvalidInput(message)) if message.contains("title")),
            "{blank:?}: {refused:?}"
        );
    }
    let task = svc
        .task_create(board.id, TaskSpec::new("Named".into()), owner)
        .unwrap();
    let refused = svc.task_update(
        task.id,
        owner,
        Some("  ".into()),
        None,
        None,
        None,
        None,
        None,
        None,
    );
    assert!(
        matches!(&refused, Err(KanbanError::InvalidInput(_))),
        "{refused:?}"
    );
    assert_eq!(svc.require_task(task.id).unwrap().title, "Named");
    assert_eq!(
        svc.task_list(board.id, None).unwrap().tasks.len(),
        1,
        "no blank-titled task was stored"
    );
}

/// mcp-tool-review KK-02 pin: an owner's board row that fails to decode is
/// reported, not dropped. Before, `board_list` skipped it with no signal
/// while `task_list` on the same store already surfaced its bad rows.
#[test]
fn board_list_surfaces_undecodable_board_rows() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let healthy = svc.board_create(owner, "Healthy", &make_default_columns())?;
    svc.store
        .update_value_atomic::<_, hkask_storage::HMemError>(
            &hkask_storage::EntityRef::from("kanban:board"),
            &board.id.to_string(),
            |_| Ok((Some(serde_json::json!({"corrupted": true})), ())),
        )?
        .expect("the corrupted row still exists");

    let report = svc.board_list(&owner)?;
    assert_eq!(report.boards.len(), 1);
    assert_eq!(report.boards[0].id, healthy.id);
    assert_eq!(report.undecodable.len(), 1);
    assert_eq!(report.undecodable[0].board_id, board.id.to_string());
    assert!(
        report.undecodable[0].reason.contains("failed to decode"),
        "{}",
        report.undecodable[0].reason
    );
    // Another owner's view is unaffected by a row that is not theirs.
    assert!(svc.board_list(&WebID::new())?.undecodable.is_empty());
    Ok(())
}

/// mcp-tool-review KK-05 pin: a blank target condition is not a target.
#[test]
fn kata_record_refuses_a_blank_target_condition() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Kata task".into()), owner)?;
    for blank in ["", "   "] {
        let refused = svc.task_kata_record(
            task.id,
            owner,
            KataStateUpdate {
                target_condition: Some(blank.into()),
                focus_obstacle: None,
                last_experiment: None,
            },
        );
        assert!(
            matches!(&refused, Err(KanbanError::InvalidInput(message)) if message.contains("target_condition")),
            "{blank:?}: {refused:?}"
        );
    }
    assert!(svc.require_task(task.id)?.kata_state.is_none());
    Ok(())
}

/// mcp-tool-review KK-06 pin: the comment total is the task's, whatever
/// index was asked for. Probed 2026-11-11: a task with two comments
/// reported `total_count: 5` for `since_index: 5`.
#[test]
fn comments_since_reports_the_tasks_total_not_the_requested_index() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Thread".into()), owner)?;
    svc.task_comment(task.id, owner, "first")?;
    svc.task_comment(task.id, owner, "second")?;
    for (since, returned) in [(0, 2), (1, 1), (2, 0), (5, 0)] {
        let (comments, total) = svc.task_comments_since(task.id, since)?;
        assert_eq!(comments.len(), returned, "since_index {since}");
        assert_eq!(total, 2, "since_index {since}");
    }
    Ok(())
}

/// mcp-tool-review KK-16 pin: an import is checked against the WIP limits
/// its own document declares. Probed 2026-11-11: three tasks imported into
/// a column declaring a limit of one, the only path left that could put a
/// column over its limit. Refused before anything is written; a column at
/// its limit, and a column with no limit, import as before.
#[test]
fn import_refuses_a_column_over_its_own_wip_limit() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let document = |tasks: &str| {
        format!(
            "kanban\n%% kanban column status: backlog\n  section Backlog\n    queued a\n    queued b\n    queued c\n\
             %% kanban column status: in_progress\n%% kanban column wip: 2\n  section In Progress\n{tasks}"
        )
    };

    let over = parse_mermaid_kanban(&document("    one\n    two\n    three\n"))?;
    let refused = svc.board_import(owner, "Over", &over);
    assert!(
        matches!(&refused, Err(KanbanError::InvalidInput(message))
            if message.contains("In Progress") && message.contains("3 tasks") && message.contains("limit of 2")),
        "{refused:?}"
    );
    assert!(
        svc.board_list(&owner)?.boards.is_empty(),
        "a refused import publishes no board"
    );

    let at_limit = parse_mermaid_kanban(&document("    one\n    two\n"))?;
    let (board, task_count) = svc.board_import(owner, "At limit", &at_limit)?;
    assert_eq!(task_count, 5, "the unlimited Backlog column is not capped");
    assert_eq!(
        svc.task_list(board.id, Some(TaskStatus::InProgress))?
            .tasks
            .len(),
        2
    );
    Ok(())
}

/// mcp-tool-review KK-15 pin (operator ruling 2026-11-11: leave as is, with
/// a note). Task reads, and creating a task on a board, do not check the
/// caller; every task mutation and every board-level operation does. The
/// module docs in `service.rs` say why. This test exists so that changing
/// the rule is a decision someone makes, not a side effect.
#[test]
fn task_reads_and_task_creation_are_open_to_any_caller() -> anyhow::Result<()> {
    let (svc, board, owner) = make_service_with_board();
    let task = svc.task_create(board.id, TaskSpec::new("Owned".into()), owner)?;
    svc.task_comment(task.id, owner, "owner's note")?;
    let stranger = WebID::new();

    // Open: reads by id, and adding a task to the board.
    assert_eq!(svc.task_list(board.id, None)?.tasks.len(), 1);
    assert_eq!(svc.task_comments_since(task.id, 0)?.0.len(), 1);
    assert!(svc.task_coaching_prompt(task.id)?.contains("Owned"));
    svc.task_create(
        board.id,
        TaskSpec::new("Added by a stranger".into()),
        stranger,
    )?;

    // Closed: the stranger's own listing, and any change to the owner's task.
    assert!(svc.board_list(&stranger)?.boards.is_empty());
    for refused in [
        svc.task_comment(task.id, stranger, "intruder").map(|_| ()),
        svc.task_move(task.id, TaskStatus::Ready, stranger)
            .map(|_| ()),
        svc.task_delete(task.id, stranger),
    ] {
        assert!(
            matches!(refused, Err(KanbanError::PermissionDenied(_))),
            "{refused:?}"
        );
    }
    Ok(())
}

/// mcp-tool-review KK-24 pin: a task's criteria store only their
/// description, and a task row written while criteria carried a null
/// `llm_prompt` still reads with the same criteria.
#[test]
fn task_criteria_store_only_their_description_and_older_rows_still_read() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let board = svc.board_create(owner, "Criteria", &make_default_columns())?;
    let task = svc.task_create(
        board.id,
        TaskSpec::new("With criteria".into()).with_criteria(vec![
            VerificationCriterion::new("compiles".into()),
            VerificationCriterion::new("tests pass".into()),
        ]),
        owner,
    )?;
    let written = serde_json::to_value(&task).expect("task serializes");
    for criterion in written["criteria"].as_array().expect("criteria") {
        let keys: Vec<&String> = criterion.as_object().expect("criterion").keys().collect();
        assert_eq!(keys, ["description"], "{criterion}");
    }

    let mut older = written;
    for criterion in older["criteria"].as_array_mut().expect("criteria") {
        criterion["llm_prompt"] = serde_json::Value::Null;
    }
    svc.store
        .update_value_atomic::<_, hkask_storage::HMemError>(
            &hkask_storage::EntityRef::from("kanban:task"),
            &task.id.to_string(),
            |_| Ok((Some(older), ())),
        )?
        .expect("task row exists");

    let read = svc.task_get(task.id)?.expect("task reads");
    assert_eq!(read.criteria, task.criteria);
    let listed = svc.task_list(board.id, None)?;
    assert_eq!(listed.tasks.len(), 1);
    assert!(listed.undecodable.is_empty(), "{:?}", listed.undecodable);
    Ok(())
}

/// F040: a rename and a Nostr-link update that overlap must both survive.
/// The paused operation's field change applies to the value the competing
/// operation committed, not to a stale snapshot taken before the lock.
#[test]
fn interleaved_board_rename_and_nostr_link_preserve_each_other() {
    // Paused rename, competing link update: the rename must mark the
    // concurrently-installed link dirty rather than overwrite it.
    let (svc, board, _owner) = make_service_with_board();
    let d_tag = board.id.to_string();
    let link = NostrBoardLink {
        d_tag: d_tag.clone(),
        creator_pubkey_hex: None,
        relays: vec![],
        dirty: false,
        last_synced_at: None,
    };
    let renamed = interleave_board_writes(
        &svc,
        || svc.board_rename(board.owner, board.id, "Renamed while linking"),
        || {
            svc.board_set_nostr_link(
                board.owner,
                board.id,
                BoardMode::NostrPublic,
                Some(link.clone()),
            )
            .expect("competing link update");
        },
    )
    .expect("paused rename");
    assert_eq!(renamed.name, "Renamed while linking");
    assert_eq!(renamed.mode, BoardMode::NostrPublic);
    let renamed_link = renamed.nostr_publication.expect("link survives");
    assert_eq!(renamed_link.d_tag, d_tag);
    assert!(
        renamed_link.dirty,
        "the rename marks the concurrently-set link dirty"
    );

    // Paused link update, competing rename: the link applies to the renamed
    // board, so both the new name and the link survive.
    let (svc, board, _owner) = make_service_with_board();
    let d_tag = board.id.to_string();
    let link = NostrBoardLink {
        d_tag: d_tag.clone(),
        creator_pubkey_hex: None,
        relays: vec![],
        dirty: false,
        last_synced_at: None,
    };
    let linked = interleave_board_writes(
        &svc,
        || {
            svc.board_set_nostr_link(
                board.owner,
                board.id,
                BoardMode::NostrPublic,
                Some(link.clone()),
            )
        },
        || {
            svc.board_rename(board.owner, board.id, "Renamed first")
                .expect("competing rename");
        },
    )
    .expect("paused link update");
    assert_eq!(linked.name, "Renamed first");
    assert_eq!(linked.mode, BoardMode::NostrPublic);
    assert_eq!(linked.nostr_publication.expect("link set").d_tag, d_tag);
    let stored = svc
        .board_get(board.id)
        .expect("board read")
        .expect("board exists");
    assert_eq!(stored.name, "Renamed first");
    assert_eq!(stored.mode, BoardMode::NostrPublic);
    assert_eq!(stored.nostr_publication.expect("stored link").d_tag, d_tag);
}

/// F041: every task write path refuses an imported read-only mirror card.
/// The refusal is centralized in the task mutation spine (plus explicit
/// checks in delete/spawn), and each refused operation leaves the card
/// byte-for-byte unchanged.
#[test]
fn read_only_mirror_refuses_every_task_write_path() -> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();
    let cards = vec![
        ImportedCard {
            title: "Backlog card".into(),
            description: Some("keep".into()),
            status: TaskStatus::Backlog,
            labels: vec!["keep".into()],
            deliverables: vec!["keep.txt".into()],
            kata_state: None,
        },
        ImportedCard {
            title: "Review card".into(),
            description: None,
            status: TaskStatus::Review,
            labels: vec![],
            deliverables: vec![],
            kata_state: None,
        },
        ImportedCard {
            title: "Done card".into(),
            description: None,
            status: TaskStatus::Done,
            labels: vec![],
            deliverables: vec![],
            kata_state: None,
        },
    ];
    let (board, _) = svc.board_import_cards(
        owner,
        "Mirror",
        &make_default_columns(),
        &cards,
        Some(false),
        BoardMode::ReadOnlyMirror,
        None,
    )?;
    let tasks = svc.task_list(board.id, None)?.tasks;
    let task = |title: &str| {
        tasks
            .iter()
            .find(|task| task.title == title)
            .unwrap_or_else(|| panic!("imported {title}"))
            .clone()
    };
    let backlog = task("Backlog card");
    let review = task("Review card");
    let done = task("Done card");
    let snapshot = |svc: &KanbanService, id: hkask_types::id::TaskId| {
        let task = svc
            .task_get(id)
            .expect("task read")
            .expect("task exists after refused mutation");
        serde_json::to_value(task).expect("serialize task")
    };
    let before = tasks
        .iter()
        .map(|task| snapshot(&svc, task.id))
        .collect::<Vec<_>>();

    assert!(
        matches!(
            svc.task_claim(backlog.id, owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "claim"
    );
    assert!(
        matches!(
            svc.task_comment(backlog.id, owner, "mirror comment"),
            Err(KanbanError::PermissionDenied(_))
        ),
        "comment"
    );
    assert!(
        matches!(
            svc.task_update(
                backlog.id,
                owner,
                Some("Changed".into()),
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            Err(KanbanError::PermissionDenied(_))
        ),
        "update"
    );
    assert!(
        matches!(
            svc.task_verify(review.id, "evidence", owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "verify"
    );
    assert!(
        matches!(
            svc.task_delete(backlog.id, owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "delete"
    );
    assert!(
        matches!(
            svc.task_unassign(backlog.id, owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "unassign"
    );
    assert!(
        matches!(
            svc.task_reopen(done.id, owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "reopen"
    );
    assert!(
        matches!(
            svc.task_add_deliverable(backlog.id, "new.txt", owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "deliverable"
    );
    assert!(
        matches!(
            svc.task_for_spawn(backlog.id, owner),
            Err(KanbanError::PermissionDenied(_))
        ),
        "spawn"
    );

    let after = tasks
        .iter()
        .map(|task| snapshot(&svc, task.id))
        .collect::<Vec<_>>();
    assert_eq!(
        before, after,
        "refused operations leave every card unchanged"
    );
    Ok(())
}

#[test]
fn nostr_board_mode_guards_readonly_mirror_and_gemba_walk_and_marks_rename_dirty()
-> anyhow::Result<()> {
    let svc = KanbanService::new(make_store());
    let owner = WebID::new();

    // Canonical and existing legacy-named records cannot be promoted.
    let canonical =
        svc.board_create_with_policy(owner, GEMBA_WALK_BOARD_NAME, &make_default_columns(), None)?;
    let legacy =
        make_existing_review_record(&svc, owner, LEGACY_ALGEDONIC_REVIEW_BOARD_NAME, false)?;
    for protected in [canonical, legacy] {
        assert!(matches!(
            svc.board_set_nostr_link(
                owner,
                protected.id,
                BoardMode::NostrPublic,
                Some(NostrBoardLink {
                    d_tag: protected.id.to_string(),
                    creator_pubkey_hex: None,
                    relays: vec!["wss://nos.lol".into()],
                    dirty: false,
                    last_synced_at: None,
                }),
            ),
            Err(KanbanError::PermissionDenied(_))
        ));
    }

    // Normal board promoted to NostrPublic keeps immutable d_tag and marks dirty on rename.
    let board = svc.board_create(owner, "Public Roadmap", &make_default_columns())?;
    let stranger = WebID::new();
    assert!(matches!(
        svc.board_rename(stranger, board.id, "Hijacked"),
        Err(KanbanError::PermissionDenied(_))
    ));
    assert!(matches!(
        svc.board_set_nostr_link(stranger, board.id, BoardMode::NostrPublic, None),
        Err(KanbanError::PermissionDenied(_))
    ));
    let rev_before = svc.changes_revision()?;
    let d_tag = board.id.to_string();
    let linked = svc.board_set_nostr_link(
        owner,
        board.id,
        BoardMode::NostrPublic,
        Some(NostrBoardLink {
            d_tag: d_tag.clone(),
            creator_pubkey_hex: None,
            relays: vec!["wss://nos.lol".into()],
            dirty: false,
            last_synced_at: None,
        }),
    )?;
    assert_eq!(linked.mode, BoardMode::NostrPublic);
    assert!(svc.changes_revision()? > rev_before);

    let renamed = svc.board_rename(owner, board.id, "Renamed Public Roadmap")?;
    let link = renamed.nostr_publication.expect("link preserved");
    assert_eq!(link.d_tag, d_tag);
    assert!(link.dirty);

    // ReadOnlyMirror refuses mutations at the service seam.
    let mirror = svc.board_create(owner, "Imported External", &make_default_columns())?;
    let _ = svc.board_set_nostr_link(owner, mirror.id, BoardMode::ReadOnlyMirror, None)?;
    assert!(matches!(
        svc.board_rename(owner, mirror.id, "Attempted Rename"),
        Err(KanbanError::PermissionDenied(_))
    ));
    assert!(matches!(
        svc.task_create(mirror.id, TaskSpec::new("Blocked".into()), owner),
        Err(KanbanError::PermissionDenied(_))
    ));
    assert!(matches!(
        svc.claim_next(mirror.id, owner),
        Err(KanbanError::PermissionDenied(_))
    ));
    Ok(())
}
