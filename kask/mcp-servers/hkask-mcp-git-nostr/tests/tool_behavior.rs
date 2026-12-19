// test-pattern: mcp-contract-case
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Tool-contract tests through the public `Parameters<T>` seam.

use hkask_mcp_git_nostr::server::{OperationIdRequest, OperationListRequest, OperationRequest};
use hkask_mcp_test_support::{Parameters, contract_tests, parse_envelope};
use hkask_types::McpErrorKind;

mod common;
use common::server;

#[tokio::test]
async fn operation_list_is_empty_on_a_fresh_store() {
    let (server, _dir) = server();
    let response = server
        .git_nostr_operation_list(Parameters(OperationListRequest::default()))
        .await
        .expect("operation list succeeds");
    let body = parse_envelope(&response);
    assert_eq!(body["count"], 0);
    assert_eq!(body["operations"].as_array().map(Vec::len), Some(0));
}

contract_tests! {
    server = server;
    case operation_status_rejects_an_unknown_id {
        tool: "git_nostr_operation_status",
        call: move |(server, dir)| async move {
            let _keepalive = dir;
            server
                .git_nostr_operation_status(Parameters(OperationIdRequest {
                    operation_id: "missing".to_string(),
                }))
                .await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "operation not found"),
    }
    case clone_requires_repository_and_directory {
        tool: "git_nostr_clone",
        call: move |(server, dir)| async move {
            let _keepalive = dir;
            server
                .git_nostr_clone(Parameters(OperationRequest::default()))
                .await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "repository is required"),
    }
    case retry_rejects_an_unknown_operation {
        tool: "git_nostr_operation_retry",
        call: move |(server, dir)| async move {
            let _keepalive = dir;
            server
                .git_nostr_operation_retry(Parameters(OperationIdRequest {
                    operation_id: "missing".to_string(),
                }))
                .await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "operation not found"),
    }
    case cancel_rejects_an_unknown_operation {
        tool: "git_nostr_operation_cancel",
        call: move |(server, dir)| async move {
            let _keepalive = dir;
            server
                .git_nostr_operation_cancel(Parameters(OperationIdRequest {
                    operation_id: "missing".to_string(),
                }))
                .await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "operation not found"),
    }
}
