// test-pattern: mcp-contract-case
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Public-seam `Parameters<T>` contract tests for `hkask-mcp-kata-kanban`
//! covering NIP-100 export/import (`K1`, `K2`), task assign/unassign/reopen
//! (`K3`), and deliverable/kata-prompt validation (`K4`).

#![cfg(test)]

use hkask_mcp_kata_kanban::KanbanServer;
use hkask_mcp_kata_kanban::types::*;
use hkask_mcp_test_support::{contract_tests, parse_envelope as parse};
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_types::{McpErrorKind, WebID};
use rmcp::handler::server::wrapper::Parameters;

use hkask_mcp_kata_kanban::test_support::{make_server, make_server_over_driver};

async fn create_board(
    server: &KanbanServer,
    name: &str,
    done_requires_verification: Option<bool>,
) -> String {
    let raw = server
        .kanban_board_create(Parameters(BoardCreateRequest {
            name: name.to_string(),
            columns: None,
            idempotency_key: None,
            done_requires_verification,
        }))
        .await
        .expect("board create");
    parse(&raw)["board_id"]
        .as_str()
        .expect("board_id")
        .to_string()
}

async fn create_task(server: &KanbanServer, board_id: &str, title: &str) -> String {
    let raw = server
        .kanban_task_create(Parameters(TaskCreateRequest {
            board_id: board_id.to_string(),
            title: title.to_string(),
            description: None,
            criteria: Some(vec!["observable criterion".to_string()]),
            advances: Vec::new(),
            idempotency_key: None,
        }))
        .await
        .expect("task create");
    parse(&raw)["task_id"]
        .as_str()
        .expect("task_id")
        .to_string()
}

contract_tests! {
    server = make_server;
    case task_move_with_an_unknown_task_is_not_found {
        tool: "kanban_task_move",
        call: move |server| async move {
            server
                .kanban_task_move(Parameters(TaskMoveRequest {
                    task_id: "00000000-0000-0000-0000-000000000000".into(),
                    target_status: "ready".into(),
                }))
                .await
        },
        expect: error(McpErrorKind::NotFound, contains: "task not found"),
    }
    case task_move_with_a_malformed_task_id_is_invalid_argument {
        tool: "kanban_task_move",
        call: move |server| async move {
            server
                .kanban_task_move(Parameters(TaskMoveRequest {
                    task_id: "not a task id".into(),
                    target_status: "ready".into(),
                }))
                .await
        },
        expect: error(McpErrorKind::InvalidArgument),
    }
}

#[tokio::test]
async fn nip100_export_enforces_opt_in_algedonic_refusal_and_reserved_task_exclusion() {
    let driver = SqliteDriver::in_memory_driver();
    let owner = WebID::new();
    let stranger = WebID::new();
    let owner_srv = make_server_over_driver(driver.clone(), owner);
    let stranger_srv = make_server_over_driver(driver, stranger);
    let pubkey_hex = "a".repeat(64);

    let board_id = create_board(&owner_srv, "Public Candidate", None).await;
    let public_task = create_task(&owner_srv, &board_id, "Public task").await;
    let reserved_task = create_task(&owner_srv, &board_id, "Operator reserved task").await;

    // Attach a local file-path deliverable to verify privacy stripping on export
    owner_srv
        .kanban_task_add_deliverable(Parameters(TaskAddDeliverableRequest {
            task_id: public_task.clone(),
            path: "/home/operator/secret-local-path/notes.md".to_string(),
        }))
        .await
        .expect("add deliverable");

    // Mark second task as operator-reserved
    owner_srv
        .kanban_task_update(Parameters(TaskUpdateRequest {
            task_id: reserved_task.clone(),
            title: None,
            description: None,
            criteria: None,
            priority: None,
            labels: None,
            advances: None,
            reserved: Some(true),
        }))
        .await
        .expect("mark reserved");

    // Non-owner cannot export
    let non_owner = stranger_srv
        .kanban_board_export_nip100(Parameters(BoardExportNip100Request {
            board_id: board_id.clone(),
            creator_pubkey_hex: pubkey_hex.clone(),
            relay_hint: None,
            publish_opt_in: true,
            allow_reserved_tasks: false,
        }))
        .await
        .expect_err("non-owner export must fail");
    assert_eq!(
        non_owner.kind,
        McpErrorKind::PermissionDenied,
        "{non_owner}"
    );

    // Local board without publish_opt_in is refused
    let no_opt_in = owner_srv
        .kanban_board_export_nip100(Parameters(BoardExportNip100Request {
            board_id: board_id.clone(),
            creator_pubkey_hex: pubkey_hex.clone(),
            relay_hint: None,
            publish_opt_in: false,
            allow_reserved_tasks: false,
        }))
        .await
        .expect_err("Local board without publish_opt_in must be refused");
    assert_eq!(
        no_opt_in.kind,
        McpErrorKind::PermissionDenied,
        "{no_opt_in}"
    );

    // Opt-in export succeeds, skips reserved task, and strips local file path
    let exported_raw = owner_srv
        .kanban_board_export_nip100(Parameters(BoardExportNip100Request {
            board_id: board_id.clone(),
            creator_pubkey_hex: pubkey_hex.clone(),
            relay_hint: Some("wss://relay.example.com".to_string()),
            publish_opt_in: true,
            allow_reserved_tasks: false,
        }))
        .await
        .expect("opted-in export succeeds");
    assert!(
        !exported_raw.contains("secret-local-path"),
        "local file-path deliverable must be stripped on NIP-100 export"
    );
    let exported = parse(&exported_raw);
    assert_eq!(exported["skipped_reserved_count"], 1);
    assert_eq!(
        exported["card_events"]
            .as_array()
            .expect("card_events array")
            .len(),
        1
    );

    // Algedonic review & verification-gated boards are permanently refused even with opt-in
    let algedonic_id = create_board(&owner_srv, "Algedonic review", None).await;
    let algedonic_err = owner_srv
        .kanban_board_export_nip100(Parameters(BoardExportNip100Request {
            board_id: algedonic_id,
            creator_pubkey_hex: pubkey_hex.clone(),
            relay_hint: None,
            publish_opt_in: true,
            allow_reserved_tasks: false,
        }))
        .await
        .expect_err("Algedonic review board must be permanently refused");
    assert_eq!(
        algedonic_err.kind,
        McpErrorKind::PermissionDenied,
        "{algedonic_err}"
    );

    let gated_id = create_board(&owner_srv, "Gated Board", Some(true)).await;
    let gated_err = owner_srv
        .kanban_board_export_nip100(Parameters(BoardExportNip100Request {
            board_id: gated_id,
            creator_pubkey_hex: pubkey_hex,
            relay_hint: None,
            publish_opt_in: true,
            allow_reserved_tasks: false,
        }))
        .await
        .expect_err("verification-gated board must be permanently refused");
    assert_eq!(
        gated_err.kind,
        McpErrorKind::PermissionDenied,
        "{gated_err}"
    );
}

#[tokio::test]
async fn nip100_import_rejects_bad_policy_and_unverified_events() {
    let server = make_server();

    let bad_policy = server
        .kanban_board_import_nip100(Parameters(BoardImportNip100Request {
            board_event_json: "{}".to_string(),
            card_events_json: vec![],
            foreign_column_policy: Some("drop_silently".to_string()),
            relays: vec![],
            idempotency_key: None,
        }))
        .await
        .expect_err("invalid foreign_column_policy must fail");
    assert_eq!(
        bad_policy.kind,
        McpErrorKind::InvalidArgument,
        "{bad_policy}"
    );

    let unverified = server
        .kanban_board_import_nip100(Parameters(BoardImportNip100Request {
            board_event_json: r#"{"kind":30301,"content":"","tags":[["d","b1"],["title","Fake"]]}"#
                .to_string(),
            card_events_json: vec![],
            foreign_column_policy: Some("strict".to_string()),
            relays: vec![],
            idempotency_key: None,
        }))
        .await
        .expect_err("unsigned/forged board event must fail verification");
    assert_eq!(
        unverified.kind,
        McpErrorKind::InvalidArgument,
        "{unverified}"
    );
}

#[tokio::test]
async fn task_assign_unassign_and_reopen_enforce_ownership_and_state_transitions() {
    let driver = SqliteDriver::in_memory_driver();
    let owner = WebID::new();
    let worker = WebID::new();
    let owner_srv = make_server_over_driver(driver.clone(), owner);
    let worker_srv = make_server_over_driver(driver, worker);

    let board_id = create_board(&owner_srv, "Lifecycle Board", Some(false)).await;
    let task_id = create_task(&owner_srv, &board_id, "Implement pin").await;

    // Assign unassigned task as worker
    let assigned = parse(
        &worker_srv
            .kanban_task_assign(Parameters(TaskAssignRequest {
                task_id: task_id.clone(),
            }))
            .await
            .expect("assign unassigned task"),
    );
    assert_eq!(assigned["assignee"], worker.to_string());

    // Non-owner cannot unassign
    let non_owner_unassign = worker_srv
        .kanban_task_unassign(Parameters(TaskUnassignRequest {
            task_id: task_id.clone(),
        }))
        .await
        .expect_err("non-owner unassign must fail");
    assert_eq!(
        non_owner_unassign.kind,
        McpErrorKind::PermissionDenied,
        "{non_owner_unassign}"
    );

    // Owner can unassign
    owner_srv
        .kanban_task_unassign(Parameters(TaskUnassignRequest {
            task_id: task_id.clone(),
        }))
        .await
        .expect("owner unassign succeeds");

    // Reopen fails when task is not Done
    let reopen_backlog = owner_srv
        .kanban_task_reopen(Parameters(TaskReopenRequest {
            task_id: task_id.clone(),
        }))
        .await
        .expect_err("reopen on non-Done task must fail");
    assert_ne!(
        reopen_backlog.kind,
        McpErrorKind::Internal,
        "{reopen_backlog}"
    );

    // Move Backlog -> Ready -> InProgress -> Review -> Done, then reopen -> InProgress
    for target in ["ready", "in_progress", "review", "done"] {
        owner_srv
            .kanban_task_move(Parameters(TaskMoveRequest {
                task_id: task_id.clone(),
                target_status: target.to_string(),
            }))
            .await
            .expect("move step");
    }
    let reopened = parse(
        &owner_srv
            .kanban_task_reopen(Parameters(TaskReopenRequest {
                task_id: task_id.clone(),
            }))
            .await
            .expect("reopen from Done succeeds"),
    );
    assert_eq!(reopened["new_status"], "in_progress");
}

#[tokio::test]
async fn task_deliverable_and_kata_prompt_validate_inputs_and_stage_vocab() {
    let server = make_server();
    let board_id = create_board(&server, "Kata Board", None).await;
    let task_id = create_task(&server, &board_id, "Practice kata").await;

    // Blank deliverable path refused
    let blank_path = server
        .kanban_task_add_deliverable(Parameters(TaskAddDeliverableRequest {
            task_id: task_id.clone(),
            path: "   ".to_string(),
        }))
        .await
        .expect_err("blank deliverable path must fail");
    assert_eq!(
        blank_path.kind,
        McpErrorKind::InvalidArgument,
        "{blank_path}"
    );

    // Valid deliverable attaches and increments count
    let attached = parse(
        &server
            .kanban_task_add_deliverable(Parameters(TaskAddDeliverableRequest {
                task_id: task_id.clone(),
                path: "https://example.com/report.md".to_string(),
            }))
            .await
            .expect("valid deliverable attaches"),
    );
    assert_eq!(attached["deliverable_count"], 1);

    // Kata prompt: practice without sub_problem fails, invalid stage fails, valid stages succeed
    let missing_sub = server
        .kanban_task_kata_prompt(Parameters(TaskKataPromptRequest {
            task_id: task_id.clone(),
            stage: "practice".to_string(),
            sub_problem: None,
        }))
        .await
        .expect_err("practice stage without sub_problem must fail");
    assert_eq!(
        missing_sub.kind,
        McpErrorKind::InvalidArgument,
        "{missing_sub}"
    );

    let bad_stage = server
        .kanban_task_kata_prompt(Parameters(TaskKataPromptRequest {
            task_id: task_id.clone(),
            stage: "nonexistent".to_string(),
            sub_problem: None,
        }))
        .await
        .expect_err("unknown kata stage must fail");
    assert_eq!(bad_stage.kind, McpErrorKind::InvalidArgument, "{bad_stage}");

    for (stage, sub) in [
        ("coaching", None),
        ("improvement", None),
        ("practice", Some("oracle falsifiability".to_string())),
    ] {
        let prompt = parse(
            &server
                .kanban_task_kata_prompt(Parameters(TaskKataPromptRequest {
                    task_id: task_id.clone(),
                    stage: stage.to_string(),
                    sub_problem: sub,
                }))
                .await
                .expect("valid kata stage succeeds"),
        );
        assert!(
            prompt["prompt"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "stage {stage} returned empty prompt"
        );
    }
}
