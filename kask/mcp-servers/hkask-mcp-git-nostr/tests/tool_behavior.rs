//! Tool-contract tests through the public `Parameters<T>` seam.

use std::sync::Arc;

use hkask_mcp_git_nostr::engine::{Engine, RuntimeSettings};
use hkask_mcp_git_nostr::hosting::HostingSettings;
use hkask_mcp_git_nostr::nostr::Nostr;
use hkask_mcp_git_nostr::server::{
    GitNostrServer, OperationIdRequest, OperationListRequest, OperationRequest, OperationRunner,
};
use hkask_mcp_git_nostr::store::OperationStore;
use hkask_mcp_nostr_client::config::Config;
use hkask_mcp_nostr_client::server::NostrClientServer;
use hkask_mcp_test_support::{Parameters, parse_envelope};
use hkask_types::WebID;

fn server() -> (GitNostrServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = Arc::new(
        OperationStore::open(dir.path().join("operations.json")).expect("operation store"),
    );
    let client = Arc::new(NostrClientServer::new(
        WebID::new(),
        Arc::new(Config::from_values(None, None)),
    ));
    let engine = Arc::new(Engine::new(
        Nostr::new(client),
        store,
        RuntimeSettings {
            visibility: hkask_git_nostr::ConnectionVisibility::Private,
            visibility_label: "private".to_string(),
            hosting: HostingSettings::default(),
        },
    ));
    (
        GitNostrServer {
            webid: WebID::new(),
            runner: Arc::new(OperationRunner::new(engine)),
        },
        dir,
    )
}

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

#[tokio::test]
async fn operation_status_rejects_an_unknown_id() {
    let (server, _dir) = server();
    let error = server
        .git_nostr_operation_status(Parameters(OperationIdRequest {
            operation_id: "missing".to_string(),
        }))
        .await
        .expect_err("unknown operation must fail");
    assert!(error.to_string().contains("operation not found"), "{error}");
}

#[tokio::test]
async fn clone_requires_repository_and_directory() {
    let (server, _dir) = server();
    let error = server
        .git_nostr_clone(Parameters(OperationRequest::default()))
        .await
        .expect_err("missing clone arguments must fail");
    assert!(
        error.to_string().contains("repository is required"),
        "{error}"
    );
}

#[tokio::test]
async fn retry_and_cancel_reject_unknown_operations() {
    let (server, _dir) = server();
    let retry = server
        .git_nostr_operation_retry(Parameters(OperationIdRequest {
            operation_id: "missing".to_string(),
        }))
        .await
        .expect_err("unknown retry must fail");
    assert!(retry.to_string().contains("operation not found"), "{retry}");
    let cancel = server
        .git_nostr_operation_cancel(Parameters(OperationIdRequest {
            operation_id: "missing".to_string(),
        }))
        .await
        .expect_err("unknown cancel must fail");
    assert!(
        cancel.to_string().contains("operation not found"),
        "{cancel}"
    );
}
