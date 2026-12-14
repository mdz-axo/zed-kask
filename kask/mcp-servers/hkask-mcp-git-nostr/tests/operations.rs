//! Real-Git integration tests for the managed operation lifecycle and the
//! independent object-store backup/restore path. No network or live Nostr
//! publication is used.

#![allow(clippy::disallowed_methods)]

use std::path::Path;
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
use serde_json::Value;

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

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "")
        .env("GIT_CONFIG_SYSTEM", "")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .to_string()
}

async fn wait_for_terminal(server: &GitNostrServer, operation_id: &str) -> Value {
    for _ in 0..200 {
        let response = server
            .git_nostr_operation_status(Parameters(OperationIdRequest {
                operation_id: operation_id.to_string(),
            }))
            .await
            .expect("status");
        let body = parse_envelope(&response);
        let state = body["state"].as_str().unwrap_or_default();
        if matches!(state, "succeeded" | "failed" | "cancelled" | "reconciling") {
            return body;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("operation {operation_id} did not reach a terminal state");
}

#[tokio::test]
async fn backup_and_restore_round_trip_without_github() {
    let (server, _dir) = server();
    let temp = tempfile::tempdir().expect("temp dir");
    let origin = temp.path().join("origin.git");
    let work = temp.path().join("work");
    let backup = temp.path().join("backup");
    let restored = temp.path().join("restored");
    std::fs::create_dir_all(&work).unwrap();
    git(
        temp.path(),
        &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
    );
    git(temp.path(), &["init", "-b", "main", work.to_str().unwrap()]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(work.join("README.md"), "independent backup\n").unwrap();
    std::fs::write(
        work.join(".gitmodules"),
        "[submodule \"external\"]\n\tpath = external\n\turl = https://example.com/external.git\n",
    )
    .unwrap();
    git(&work, &["add", "README.md", ".gitmodules"]);
    git(&work, &["commit", "-m", "initial"]);
    git(&work, &["branch", "feature"]);
    git(&work, &["tag", "v1.0.0"]);
    git(&work, &["notes", "add", "-m", "review note", "HEAD"]);
    git(
        &work,
        &["remote", "add", "origin", origin.to_str().unwrap()],
    );
    git(&work, &["push", "origin", "main", "feature", "v1.0.0"]);
    git(&work, &["push", "origin", "refs/notes/commits"]);
    git(&work, &["remote", "set-head", "origin", "main"]);

    let response = server
        .git_nostr_backup(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            backup_dir: Some(backup.to_string_lossy().to_string()),
            ..Default::default()
        }))
        .await
        .expect("backup enqueues");
    let body = parse_envelope(&response);
    let operation_id = body["operation_id"].as_str().expect("operation id");
    let receipt = wait_for_terminal(&server, operation_id).await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    let retry = server
        .git_nostr_operation_retry(Parameters(OperationIdRequest {
            operation_id: receipt["id"].as_str().unwrap().to_string(),
        }))
        .await
        .expect_err("a succeeded operation must not be replayed");
    assert!(retry.to_string().contains("only failed"), "{retry}");
    assert_eq!(receipt["result"]["refs_match"], true, "{receipt}");
    assert_eq!(receipt["result"]["head_match"], true, "{receipt}");
    assert!(
        receipt["result"]["submodules"][0]["path"] == "external",
        "{receipt}"
    );
    assert!(backup.join("repo.git").is_dir());
    assert!(backup.join("nostr-metadata.json").is_file());
    assert!(backup.join("local-metadata.json").is_file());

    let status = server
        .git_nostr_backup_status(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            backup_dir: Some(backup.to_string_lossy().to_string()),
            ..Default::default()
        }))
        .await
        .expect("backup status");
    let status = parse_envelope(&status);
    assert_eq!(status["fresh"], true, "{status}");
    let backed_up_main = git(&work, &["rev-parse", "refs/heads/main"]);

    // A new source commit makes the mirror observably stale.
    std::fs::write(work.join("README.md"), "independent backup\nstale\n").unwrap();
    git(&work, &["add", "README.md"]);
    git(&work, &["commit", "-m", "stale the mirror"]);
    git(&work, &["push", "origin", "main"]);
    let status = server
        .git_nostr_backup_status(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            backup_dir: Some(backup.to_string_lossy().to_string()),
            ..Default::default()
        }))
        .await
        .expect("backup status");
    let status = parse_envelope(&status);
    assert_eq!(status["fresh"], false, "{status}");
    assert!(
        !status["missing_or_stale"]
            .as_array()
            .expect("missing array")
            .is_empty(),
        "{status}"
    );

    let response = server
        .git_nostr_restore(Parameters(OperationRequest {
            backup_dir: Some(backup.to_string_lossy().to_string()),
            target_dir: Some(restored.to_string_lossy().to_string()),
            ..Default::default()
        }))
        .await
        .expect("restore enqueues");
    let body = parse_envelope(&response);
    let operation_id = body["operation_id"].as_str().expect("operation id");
    let receipt = wait_for_terminal(&server, operation_id).await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert_eq!(receipt["result"]["github_used"], false, "{receipt}");
    assert_eq!(receipt["result"]["refs_match"], true, "{receipt}");
    assert_eq!(receipt["result"]["head_match"], true, "{receipt}");
    assert_eq!(
        git(&restored, &["rev-parse", "refs/heads/main"]),
        backed_up_main
    );
    assert_eq!(
        git(&restored, &["rev-parse", "refs/tags/v1.0.0"]),
        git(&work, &["rev-parse", "refs/tags/v1.0.0"])
    );
    let fsck = git(&restored, &["fsck", "--full", "--no-dangling"]);
    assert!(fsck.is_empty(), "{fsck}");
    assert_eq!(git(&restored, &["notes", "show", "HEAD"]), "review note");

    // The operation list exposes both durable receipts.
    let response = server
        .git_nostr_operation_list(Parameters(OperationListRequest::default()))
        .await
        .expect("operation list");
    let body = parse_envelope(&response);
    assert_eq!(body["count"], 2, "{body}");
    let states: Vec<_> = body["operations"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|operation| operation["state"].as_str())
        .collect();
    assert!(states.iter().all(|state| *state == "succeeded"), "{body}");
}

#[tokio::test]
async fn idempotent_enqueue_returns_the_existing_operation() {
    let (server, _dir) = server();
    let temp = tempfile::tempdir().expect("temp dir");
    let request = OperationRequest {
        repo_path: Some(temp.path().to_string_lossy().to_string()),
        idempotency_key: Some("same-key".to_string()),
        ..Default::default()
    };
    let first = server
        .git_nostr_fetch(Parameters(request.clone()))
        .await
        .expect("first enqueue");
    let first = parse_envelope(&first);
    let second = server
        .git_nostr_fetch(Parameters(request))
        .await
        .expect("replay enqueue");
    let second = parse_envelope(&second);
    assert_eq!(first["operation_id"], second["operation_id"]);
    let response = server
        .git_nostr_operation_list(Parameters(OperationListRequest::default()))
        .await
        .expect("operation list");
    let body = parse_envelope(&response);
    assert_eq!(body["count"], 1, "{body}");
}
