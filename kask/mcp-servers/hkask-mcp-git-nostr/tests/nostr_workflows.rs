//! End-to-end NIP-34 workflows against a disposable loopback relay and a fake
//! editor signer. No external network, live publication, or real key is used.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hkask_ipc_wire::inference_ipc::{
    InferenceMethod, InferenceOutcome, InferenceRequest, InferenceResponse,
};
use hkask_ipc_wire::nostr_wire::NostrGitNip34Wire;
use hkask_mcp_git_nostr::engine::{Engine, RuntimeSettings};
use hkask_mcp_git_nostr::hosting::HostingSettings;
use hkask_mcp_git_nostr::nostr::Nostr;
use hkask_mcp_git_nostr::server::{
    GitNostrServer, OperationIdRequest, OperationRequest, OperationRunner,
};
use hkask_mcp_git_nostr::store::OperationStore;
use hkask_mcp_nostr_client::config::Config;
use hkask_mcp_nostr_client::server::FetchEventsRequest;
use hkask_mcp_nostr_client::server::NostrClientServer;
use hkask_mcp_nostr_client::test_support::TestRelay;
use hkask_mcp_test_support::{Parameters, parse_envelope};
use hkask_types::WebID;
use nostr_sdk::prelude::*;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

struct SignerFixture {
    socket_path: PathBuf,
    keys: Keys,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for SignerFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn start_signer(dir: &Path) -> SignerFixture {
    let socket_path = dir.join("signer.sock");
    let listener = tokio::net::UnixListener::bind(&socket_path).expect("IPC listener");
    let keys = Keys::generate();
    let signer_keys = keys.clone();
    let task = tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.expect("IPC accept");
            let mut reader = tokio::io::BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).await.expect("IPC read") == 0 {
                continue;
            }
            let request: InferenceRequest = serde_json::from_str(&line).expect("IPC request");
            assert!(matches!(request.method, InferenceMethod::SignNostrGitNip34));
            let payload: NostrGitNip34Wire = request
                .params
                .nostr_git_nip34
                .expect("NIP-34 signing payload");
            let tags: Vec<Tag> = payload
                .tags
                .iter()
                .map(|parts| Tag::parse(parts.iter().map(String::as_str)).expect("tag"))
                .collect();
            let event = EventBuilder::new(Kind::from_u16(payload.kind), payload.content)
                .tags(tags)
                .custom_created_at(Timestamp::from_secs(payload.created_at))
                .finalize(&signer_keys)
                .expect("fixture signature");
            let response = InferenceResponse {
                id: request.id,
                outcome: InferenceOutcome::NostrSignedEvent {
                    event: serde_json::to_value(event).expect("signed event JSON"),
                },
            };
            let mut stream = reader.into_inner();
            stream
                .write_all(
                    serde_json::to_string(&response)
                        .expect("response JSON")
                        .as_bytes(),
                )
                .await
                .expect("IPC response");
            stream.write_all(b"\n").await.expect("IPC newline");
            stream.flush().await.expect("IPC flush");
        }
    });
    SignerFixture {
        socket_path,
        keys,
        task,
    }
}

fn server_with_config(config: Config, store_dir: &Path) -> GitNostrServer {
    let store =
        Arc::new(OperationStore::open(store_dir.join("operations.json")).expect("operation store"));
    let client = Arc::new(NostrClientServer::new(WebID::new(), Arc::new(config)));
    let engine = Arc::new(Engine::new(
        Nostr::new(client),
        store,
        RuntimeSettings {
            visibility: hkask_git_nostr::ConnectionVisibility::Private,
            visibility_label: "private".to_string(),
            hosting: HostingSettings::default(),
        },
    ));
    GitNostrServer {
        webid: WebID::new(),
        runner: Arc::new(OperationRunner::new(engine)),
    }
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
    for _ in 0..400 {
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

fn wire_to_sdk(value: &Value) -> nostr_sdk::prelude::Event {
    let mut value = value.clone();
    let object = value.as_object_mut().expect("event object");
    if let Some(author) = object.remove("author") {
        object.insert("pubkey".to_string(), author);
    }
    object.remove("served_by");
    object.remove("content_truncated");
    object.remove("tags_truncated");
    serde_json::from_value(value).expect("sdk event")
}

async fn enqueue(
    server: &GitNostrServer,
    call: impl std::future::Future<Output = Result<String, hkask_mcp_server::server::McpToolError>>,
) -> Value {
    let response = call.await.expect("tool call succeeds");
    let body = parse_envelope(&response);
    let operation_id = body["operation_id"]
        .as_str()
        .expect("operation id")
        .to_string();
    wait_for_terminal(server, &operation_id).await
}

#[tokio::test]
async fn repository_pr_and_patch_workflows_round_trip_on_a_loopback_relay() {
    let relay = TestRelay::start().await.expect("local relay");
    let temp = tempfile::tempdir().expect("temp dir");
    let listener_path = temp.path().join("listener.json");
    std::fs::write(
        &listener_path,
        serde_json::json!({"address": relay.url().to_string().trim_end_matches('/')}).to_string(),
    )
    .unwrap();
    let signer = start_signer(temp.path()).await;
    let npub = hkask_nostr_core::encode_npub(&signer.keys.public_key().to_bytes());
    let config = Config::from_values(Some(&npub), None)
        .with_local_relay_announcement(listener_path)
        .with_editor_signing_socket(signer.socket_path.clone());
    let server = server_with_config(config, temp.path());

    let origin = temp.path().join("origin.git");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    git(
        temp.path(),
        &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
    );
    git(temp.path(), &["init", "-b", "main", work.to_str().unwrap()]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(work.join("README.md"), "base\n").unwrap();
    git(&work, &["add", "README.md"]);
    git(&work, &["commit", "-m", "initial"]);
    let origin_url = format!("file://{}", origin.to_string_lossy());
    git(&work, &["remote", "add", "origin", &origin_url]);
    git(&work, &["push", "origin", "main"]);

    // init: publish the verified announcement and configure the Nostr identity.
    let receipt = enqueue(
        &server,
        server.git_nostr_init(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            repo_id: Some("test-repo".to_string()),
            name: Some("Test Repo".to_string()),
            description: Some("loopback integration".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert!(!receipt["event_ids"].as_array().unwrap().is_empty());
    assert_eq!(
        git(&work, &["config", "--local", "--get", "remote.origin.url"]),
        format!("nostr://{npub}/test-repo")
    );
    assert_eq!(git(&work, &["remote", "get-url", "origin"]), origin_url);

    // push: objects, signed ref-state, and receipt.
    std::fs::write(work.join("README.md"), "base\nsecond\n").unwrap();
    git(&work, &["add", "README.md"]);
    git(&work, &["commit", "-m", "second"]);
    let receipt = enqueue(
        &server,
        server.git_nostr_push(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            branch: Some("main".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert_eq!(receipt["result"]["object_push"], "succeeded", "{receipt}");
    assert_eq!(
        receipt["result"]["ref_state"]["state"], "succeeded",
        "{receipt}"
    );

    // PR open/update/checkout.
    git(&work, &["checkout", "-b", "feature"]);
    std::fs::write(work.join("feature.txt"), "feature\n").unwrap();
    git(&work, &["add", "feature.txt"]);
    git(&work, &["commit", "-m", "feature work"]);
    git(&work, &["push", "origin", "feature"]);
    let receipt = enqueue(
        &server,
        server.git_nostr_pr_open(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            destination: Some("origin".to_string()),
            subject: Some("Add feature".to_string()),
            body: Some("PR body".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    let nevent = receipt["result"]["nevent"]
        .as_str()
        .expect("nevent")
        .to_string();

    std::fs::write(work.join("feature.txt"), "feature\nmore\n").unwrap();
    git(&work, &["add", "feature.txt"]);
    git(&work, &["commit", "-m", "more feature work"]);
    git(&work, &["push", "origin", "feature"]);
    let receipt = enqueue(
        &server,
        server.git_nostr_pr_update(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert_eq!(
        receipt["result"]["updated"][0]["state"], "updated",
        "{receipt}"
    );

    let receipt = enqueue(
        &server,
        server.git_nostr_pr_checkout(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            nevent: Some(nevent.clone()),
            branch: Some("pr-review".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert_eq!(
        git(&work, &["rev-parse", "pr-review"]),
        git(&work, &["rev-parse", "feature"])
    );

    // send-patch + am: the series links must resolve back to the root.
    let receipt = enqueue(
        &server,
        server.git_nostr_send_patch(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            range: Some("main..feature".to_string()),
            target: Some("origin".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    let patch_ids: Vec<String> = receipt["result"]["published"]
        .as_array()
        .expect("published patches")
        .iter()
        .filter_map(|patch| patch["event_id"].as_str().map(str::to_string))
        .collect();
    assert_eq!(patch_ids.len(), 2, "{receipt}");

    let apply_dir = temp.path().join("apply");
    std::fs::create_dir_all(&apply_dir).unwrap();
    git(
        temp.path(),
        &["init", "-b", "main", apply_dir.to_str().unwrap()],
    );
    git(&apply_dir, &["config", "user.name", "Test"]);
    git(
        &apply_dir,
        &["config", "user.email", "test@example.invalid"],
    );
    std::fs::write(apply_dir.join("README.md"), "base\n").unwrap();
    git(&apply_dir, &["add", "README.md"]);
    git(&apply_dir, &["commit", "-m", "initial"]);
    let receipt = enqueue(
        &server,
        server.git_nostr_am(Parameters(OperationRequest {
            repo_path: Some(apply_dir.to_string_lossy().to_string()),
            nevent: Some(patch_ids.last().unwrap().clone()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");
    assert_eq!(
        git(&apply_dir, &["log", "-1", "--pretty=%s"]),
        "more feature work"
    );
    assert_eq!(
        std::fs::read_to_string(apply_dir.join("feature.txt")).unwrap(),
        "feature\nmore\n"
    );
}

#[tokio::test]
async fn partial_publication_failure_is_reconciling_and_retry_recovers() {
    let accepting = TestRelay::start().await.expect("accepting relay");
    let temp = tempfile::tempdir().expect("temp dir");
    let listener_path = temp.path().join("listener.json");
    let write_listener = |url: String| {
        std::fs::write(
            &listener_path,
            serde_json::json!({"address": url.trim_end_matches('/')}).to_string(),
        )
        .unwrap();
    };
    write_listener(accepting.url().to_string());
    let signer = start_signer(temp.path()).await;
    let npub = hkask_nostr_core::encode_npub(&signer.keys.public_key().to_bytes());
    let config = Config::from_values(Some(&npub), None)
        .with_local_relay_announcement(listener_path.clone())
        .with_editor_signing_socket(signer.socket_path.clone());
    let server = server_with_config(config.clone(), temp.path());

    let origin = temp.path().join("origin.git");
    let work = temp.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    git(
        temp.path(),
        &["init", "--bare", "-b", "main", origin.to_str().unwrap()],
    );
    git(temp.path(), &["init", "-b", "main", work.to_str().unwrap()]);
    git(&work, &["config", "user.name", "Test"]);
    git(&work, &["config", "user.email", "test@example.invalid"]);
    std::fs::write(work.join("README.md"), "base\n").unwrap();
    git(&work, &["add", "README.md"]);
    git(&work, &["commit", "-m", "initial"]);
    let origin_url = format!("file://{}", origin.to_string_lossy());
    git(&work, &["remote", "add", "origin", &origin_url]);
    git(&work, &["push", "origin", "main"]);

    let receipt = enqueue(
        &server,
        server.git_nostr_init(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            repo_id: Some("recon-repo".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "succeeded", "{receipt}");

    // Read the signed announcement back, then move the local relay to a
    // rejecting one that still holds it. Resolution succeeds; publication
    // fails, which must be `reconciling`, not a generic success or failure.
    let reader = Nostr::new(Arc::new(NostrClientServer::new(
        WebID::new(),
        Arc::new(config.clone()),
    )));
    let events = reader
        .fetch_events(FetchEventsRequest {
            authors: Some(vec![signer.keys.public_key().to_hex()]),
            kinds: Some(vec![hkask_git_nostr::KIND_REPO_ANNOUNCEMENT]),
            limit: Some(10),
            ..Default::default()
        })
        .await
        .expect("read announcement");
    let announcement = events
        .iter()
        .find(|event| {
            event.get("kind").and_then(Value::as_u64) == Some(30617)
                && event
                    .get("tags")
                    .and_then(Value::as_array)
                    .is_some_and(|tags| {
                        tags.iter().any(|tag| {
                            tag.as_array().is_some_and(|tag| {
                                tag.first().and_then(Value::as_str) == Some("d")
                                    && tag.get(1).and_then(Value::as_str) == Some("recon-repo")
                            })
                        })
                    })
        })
        .expect("announcement event");
    let rejecting = TestRelay::start_rejecting("no writes")
        .await
        .expect("relay");
    rejecting
        .store(wire_to_sdk(announcement))
        .await
        .expect("store announcement in rejecting relay");
    write_listener(rejecting.url().to_string());

    std::fs::write(work.join("README.md"), "base\nreconciling\n").unwrap();
    git(&work, &["add", "README.md"]);
    git(&work, &["commit", "-m", "reconciling change"]);
    let receipt = enqueue(
        &server,
        server.git_nostr_push(Parameters(OperationRequest {
            repo_path: Some(work.to_string_lossy().to_string()),
            branch: Some("main".to_string()),
            ..Default::default()
        })),
    )
    .await;
    assert_eq!(receipt["state"], "reconciling", "{receipt}");
    assert_eq!(receipt["result"]["object_push"], "succeeded", "{receipt}");
    assert_eq!(
        receipt["result"]["ref_state"]["state"], "failed",
        "{receipt}"
    );

    // Restore the accepting relay; the retry is a new linked operation and
    // re-checks the remote before publishing.
    write_listener(accepting.url().to_string());
    let retry = server
        .git_nostr_operation_retry(Parameters(OperationIdRequest {
            operation_id: receipt["id"].as_str().unwrap().to_string(),
        }))
        .await
        .expect("retry enqueues");
    let retry = parse_envelope(&retry);
    let retry_receipt = wait_for_terminal(&server, retry["operation_id"].as_str().unwrap()).await;
    assert_eq!(retry_receipt["state"], "succeeded", "{retry_receipt}");
    assert_eq!(
        retry_receipt["retry_of"].as_str(),
        receipt["id"].as_str(),
        "{retry_receipt}"
    );
}
