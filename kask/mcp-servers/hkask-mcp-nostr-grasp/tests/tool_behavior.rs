//! Tool-behavior contract tests for `hkask-mcp-nostr-grasp` (invoked through
//! the public `Parameters<T>` seam per the MCP server testing standard).

use std::collections::BTreeSet;
use std::sync::Arc;

use hkask_mcp_nostr_grasp::config::Config;
use hkask_mcp_nostr_grasp::server::{
    ListReposRequest, LogRequest, NostrGraspServer, StatusRequest,
};
use hkask_mcp_nostr_grasp::start_with;
use rmcp::handler::server::wrapper::Parameters;

fn unwrap_json(raw: String) -> serde_json::Value {
    let parsed: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON tool output");
    parsed.get("content").cloned().unwrap_or(parsed)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn grasp_tools_report_status_list_log_and_refuse_invalid_arguments() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let allowed_pk = [5u8; 32];
    let allowed_npub = hkask_nostr_core::encode_npub(&allowed_pk);

    let cfg = Config {
        port: 0,
        max_bytes: 1024 * 1024,
        public_base_url: None,
        public_host: None,
        allowed_authors: BTreeSet::from([allowed_pk]),
        refused: Vec::new(),
    };

    let running = start_with(
        cfg,
        tmp.path().join("repos"),
        tmp.path().join("listener.json"),
    )
    .await
    .expect("grasp sidecar starts");

    // Initialize one bare repo so list returns a non-empty entry.
    running
        .state
        .store
        .ensure_bare_repo(&allowed_npub, "sample-repo")
        .await
        .expect("bare repo initializes");
    running
        .state
        .record_decision("GET", "/sample", "loopback", 200, "admitted: test");

    let server = NostrGraspServer::new(hkask_types::WebID::anonymous(), Arc::clone(&running.state));

    // 1. nostr_grasp_status happy path
    let status = unwrap_json(
        server
            .nostr_grasp_status(Parameters(StatusRequest {}))
            .await
            .expect("status succeeds"),
    );
    assert_eq!(status["listener"]["state"], "listening");
    assert_eq!(status["store"]["repo_count"], 1);
    assert_eq!(status["allowed_author_count"], 1);
    assert!(
        status["access_limits"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );

    // 2. nostr_grasp_list happy path + author filter + invalid inputs
    let listed = unwrap_json(
        server
            .nostr_grasp_list(Parameters(ListReposRequest {
                author: Some(allowed_npub.clone()),
                limit: Some(10),
            }))
            .await
            .expect("list succeeds"),
    );
    assert_eq!(listed["count"], 1);
    assert_eq!(listed["repositories"][0]["repo_id"], "sample-repo");

    assert!(
        server
            .nostr_grasp_list(Parameters(ListReposRequest {
                author: Some("not-a-valid-pubkey".to_string()),
                limit: None,
            }))
            .await
            .is_err(),
        "invalid author must be refused"
    );
    assert!(
        server
            .nostr_grasp_list(Parameters(ListReposRequest {
                author: None,
                limit: Some(0),
            }))
            .await
            .is_err(),
        "limit 0 must be refused"
    );
    assert!(
        server
            .nostr_grasp_list(Parameters(ListReposRequest {
                author: None,
                limit: Some(201),
            }))
            .await
            .is_err(),
        "limit > 200 must be refused"
    );

    // 3. nostr_grasp_log happy path + invalid limit
    let log = unwrap_json(
        server
            .nostr_grasp_log(Parameters(LogRequest { limit: Some(10) }))
            .await
            .expect("log succeeds"),
    );
    assert_eq!(log["count"], 1);
    assert_eq!(log["decisions"][0]["outcome"], "admitted: test");

    assert!(
        server
            .nostr_grasp_log(Parameters(LogRequest { limit: Some(0) }))
            .await
            .is_err(),
        "log limit 0 must be refused"
    );

    if let Some(task) = running.task {
        task.abort();
    }
}
