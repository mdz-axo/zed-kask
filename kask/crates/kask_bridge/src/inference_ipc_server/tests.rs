use super::*;
use hkask_ipc_wire::inference_ipc::InferenceParams;
use hkask_types::{
    ChatMessage, ChatToolDefinition, InferenceResult, InferenceUsage, LLMParameters,
};
use std::future::Future;
use std::pin::Pin;

#[test]
fn accept_retry_backoff_is_bounded() {
    assert_eq!(accept_retry_delay(0), Duration::from_millis(100));
    assert_eq!(accept_retry_delay(1), Duration::from_millis(200));
    assert_eq!(accept_retry_delay(2), Duration::from_millis(400));
    assert_eq!(
        accept_retry_delay(100),
        Duration::from_secs(5),
        "a persistent accept failure must not spin or overflow"
    );
}

#[test]
fn connection_ceiling_refuses_beyond_the_limit_and_reuses_released_slots() {
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(1));
    let held = try_take_connection_slot(&slots).expect("the first connection takes the slot");
    assert!(
        try_take_connection_slot(&slots).is_none(),
        "a connection arriving at the ceiling must be refused, not queued"
    );
    drop(held);
    assert!(
        try_take_connection_slot(&slots).is_some(),
        "a released slot must admit the next connection"
    );
}

#[tokio::test(start_paused = true)]
async fn accept_loop_retries_a_transient_error_and_serves_the_next_connection() {
    let (stream, _peer) = tokio::net::UnixStream::pair().expect("socket pair");
    let mut results = std::collections::VecDeque::from([
        Err(std::io::Error::other("transient accept failure")),
        Ok(stream),
    ]);
    let mut accepted = 0usize;
    accept_one_with_retry(
        || {
            let result = results.pop_front().expect("one accept result per call");
            async move { result }
        },
        |_stream| accepted += 1,
    )
    .await;
    assert_eq!(accepted, 1, "the retry must reach the recovered connection");
}

#[tokio::test]
async fn response_write_times_out_when_the_peer_stops_reading() {
    let (client, server) = tokio::net::UnixStream::pair().expect("socket pair");
    let (_client_reader, _client_writer) = client.into_split();
    let (_server_reader, mut server_writer) = server.into_split();
    let response = "x".repeat(8 * 1024 * 1024);
    let error = write_response_frame(&mut server_writer, &response, Duration::from_millis(50))
        .await
        .expect_err("a peer that never drains the socket must hit the write deadline");
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

// ── Mock InferencePort ──────────────────────────────────────────
//
// A canned-response mock for testing `dispatch` without a real LLM.
// Returns a fixed `InferenceResult` for every `generate*` call.

struct CannedInferencePort;

fn canned_result() -> InferenceResult {
    InferenceResult {
        text: "canned response".to_string(),
        model: "test-model".to_string(),
        usage: InferenceUsage::default(),
        finish_reason: "stop".to_string(),
        tool_calls: Vec::new(),
        reasoning: None,
    }
}

impl InferencePort for CannedInferencePort {
    fn generate(
        &self,
        _prompt: &str,
        _parameters: &LLMParameters,
        _tools: Option<&[ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        Box::pin(async { Ok(canned_result()) })
    }

    fn generate_with_messages(
        &self,
        _messages: &[ChatMessage],
        _parameters: &LLMParameters,
        _model_override: Option<&str>,
        _tools: Option<&[ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        Box::pin(async { Ok(canned_result()) })
    }

    fn generate_vision(
        &self,
        _prompt: &str,
        _images: &[String],
        _parameters: &LLMParameters,
        _model_override: Option<&str>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        Box::pin(async { Ok(canned_result()) })
    }
}

/// expect: "Malformed IPC requests never log grant tokens or prompt bodies" [P1]
#[test]
fn malformed_request_logging_withholds_payload() {
    let source = include_str!("../inference_ipc_server.rs")
        .split("\n#[cfg(test)]\nmod tests {")
        .next()
        .expect("implementation");
    let parse = source
        .split("let request: InferenceRequest =")
        .nth(1)
        .expect("request parser")
        .split("let id = request.id")
        .next()
        .expect("parse block");
    assert!(parse.contains("error_class = ?e.classify()"));
    assert!(!parse.contains("line = %line"));
    assert!(
        !parse.contains("error = %e"),
        "serde errors can echo invalid field values"
    );
}

struct PendingInferencePort {
    started: tokio::sync::Notify,
    capacity: Arc<tokio::sync::Semaphore>,
}

impl InferencePort for PendingInferencePort {
    fn generate(
        &self,
        _: &str,
        _: &LLMParameters,
        _: Option<&[ChatToolDefinition]>,
    ) -> Pin<Box<dyn Future<Output = Result<InferenceResult, InferenceError>> + Send + '_>> {
        Box::pin(async move {
            let _permit = self.capacity.acquire().await.expect("capacity open");
            self.started.notify_one();
            std::future::pending().await
        })
    }
}

/// expect: "Disconnecting an IPC caller drops in-progress dispatch and releases its capacity" [P1]
#[tokio::test]
async fn ipc_disconnect_drops_pending_dispatch() {
    for pipeline in [false, true] {
        let (mut client, server) = tokio::net::UnixStream::pair().expect("Unix socket pair");
        let pending = Arc::new(PendingInferencePort {
            started: tokio::sync::Notify::new(),
            capacity: Arc::new(tokio::sync::Semaphore::new(1)),
        });
        let port: Arc<dyn InferencePort> = pending.clone();
        let backend_slot = Arc::new(IpcBackendSlot::new(IpcBackend {
            inference: port,
            embedding: None,
        }));
        let handler = tokio::spawn(handle_connection(
            server,
            backend_slot,
            make_list_models_tx(),
            None,
            make_provider_credential_tx(),
            None,
            None,
        ));
        let request = InferenceRequest {
            id: 1,
            method: InferenceMethod::Generate,
            params: InferenceParams {
                prompt: Some("hold".into()),
                ..Default::default()
            },
        };
        let line = serde_json::to_string(&request).expect("request") + "\n";
        client.write_all(line.as_bytes()).await.expect("write");
        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            pending.started.notified(),
        )
        .await
        .expect("dispatch started");
        assert_eq!(pending.capacity.available_permits(), 0);
        if pipeline {
            client.write_all(line.as_bytes()).await.expect("pipeline");
        } else {
            drop(client);
        }
        tokio::time::timeout(std::time::Duration::from_secs(2), handler)
            .await
            .expect("disconnect/pipeline cancels dispatch")
            .expect("handler");
        assert_eq!(pending.capacity.available_permits(), 1);
    }
}

// ── CappedReader tests ─────────────────────────────────────────────

#[tokio::test]
async fn capped_reader_reads_normal_line() {
    let input = b"hello world\n";
    let mut reader = CappedReader::new(&input[..]);
    let line = reader.read_line().await.unwrap().unwrap();
    assert_eq!(line, "hello world");
}

#[tokio::test]
async fn capped_reader_returns_none_on_eof() {
    let input = b"";
    let mut reader = CappedReader::new(&input[..]);
    assert!(reader.read_line().await.unwrap().is_none());
}

#[tokio::test]
async fn capped_reader_returns_none_on_eof_after_line() {
    let input = b"first\n";
    let mut reader = CappedReader::new(&input[..]);
    let line = reader.read_line().await.unwrap().unwrap();
    assert_eq!(line, "first");
    // No more data — clean EOF.
    assert!(reader.read_line().await.unwrap().is_none());
}

#[tokio::test]
async fn capped_reader_rejects_oversized_line() {
    // Construct a line larger than MAX_IPC_LINE_BYTES without a newline.
    let oversized = vec![b'A'; (MAX_IPC_LINE_BYTES + 1) as usize];
    let mut reader = CappedReader::new(&oversized[..]);
    let result = reader.read_line().await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::InvalidData);
}

#[tokio::test]
async fn capped_reader_accepts_line_at_exact_boundary() {
    // A line of exactly MAX_IPC_LINE_BYTES followed by a newline is valid.
    let mut input = vec![b'B'; MAX_IPC_LINE_BYTES as usize];
    input.push(b'\n');
    let mut reader = CappedReader::new(&input[..]);
    let line = reader.read_line().await.unwrap().unwrap();
    assert_eq!(line.len(), MAX_IPC_LINE_BYTES as usize);
}

// ─ dispatch: tool_invoke authority boundary tests ──────────────────
//
// These tests pin the fail-closed `tool_allowlist` enforcement at the
// IPC dispatch boundary. The enforcement code is at lines ~682-706 of
// this file. A regression that weakens the gate (e.g. removing the
// allowlist check, or defaulting to allow-all) would go undetected
// without these tests.
//
// Referenced in DIVERGENCE.md D8 as `dispatch_tool_invoke_rejects_unallowed_tool`
// and in D23 as `dispatch_generate_returns_canned_result`.

fn make_list_models_tx()
-> Arc<tokio::sync::mpsc::UnboundedSender<(tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,)>> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<(
        tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,
    )>();
    Arc::new(tx)
}

fn make_provider_credential_tx() -> Arc<tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>>
{
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel::<BatchCredentialRequest>();
    Arc::new(tx)
}

/// Dispatch a request through the canned test ports — the scaffolding
/// every dispatch test repeats: the canned inference port, fresh
/// list-models and provider-credential channels, no embedding port, no
/// worktree spawn port (the worktree tests use `dispatch_worktree`).
async fn dispatch_canned(request: InferenceRequest) -> InferenceOutcome {
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    let list_models_tx = make_list_models_tx();
    let provider_credential_tx = make_provider_credential_tx();
    dispatch(
        &port,
        None,
        &list_models_tx,
        None,
        &provider_credential_tx,
        None,
        None,
        request,
    )
    .await
}

/// Require the error outcome of a dispatch, returning the payload for
/// the caller's field asserts — the shared tail of every fail-closed
/// dispatch test, whatever dispatcher produced the outcome.
fn require_error(outcome: InferenceOutcome) -> InferenceErrorPayload {
    match outcome {
        InferenceOutcome::Error { error } => error,
        other => panic!("expected error outcome, got {other:?}"),
    }
}

/// Require the success outcome of a dispatch, returning the result.
fn require_result(outcome: InferenceOutcome) -> InferenceResult {
    match outcome {
        InferenceOutcome::Result { result } => result,
        other => panic!("expected result outcome, got {other:?}"),
    }
}

/// A granted CreateWorktreeThread request — the fixture both worktree
/// early-return tests build: a fresh server name, a WORKTREE_SPAWN
/// grant, an empty allowlist, fixed prompt and title. Returns the server
/// name so the caller can revoke the grant when the test ends.
fn granted_worktree_request() -> (String, InferenceRequest) {
    let server = format!("spawn-test-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.into()],
    )
    .expect("grant");
    let request = InferenceRequest {
        id: 1,
        method: InferenceMethod::CreateWorktreeThread,
        params: InferenceParams {
            tool_grant: Some(grant),
            tool_allowlist: Some(vec![]),
            worktree_prompt: Some("do a thing".to_string()),
            worktree_title: Some("Test Task".to_string()),
            ..Default::default()
        },
    };
    (server, request)
}

/// expect: "IPC rejects a different embedding destination before HTTP dispatch" [P1]
#[tokio::test]
async fn ipc_embedding_provider_mismatch_is_invalid_request() {
    let http_client =
        http_client::FakeHttpClient::create(|_| async { panic!("mismatch reached HTTP") });
    let provider = crate::INFERENCE_PROVIDERS
        .iter()
        .find(|provider| provider.id == "OpenRouter")
        .expect("registered provider");
    let embedding = crate::LanguageModelEmbeddingPort::new(
        crate::ResolvedEmbeddingCredentials {
            provider,
            api_key: "fixture-key".into(),
        },
        http_client,
        tokio::runtime::Handle::current(),
        4,
    );
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    let outcome = dispatch(
        &port,
        Some(&embedding),
        &make_list_models_tx(),
        None,
        &make_provider_credential_tx(),
        None,
        None,
        InferenceRequest {
            id: 1,
            method: InferenceMethod::Embed,
            params: InferenceParams {
                embed_model: Some("ollama/local-model".into()),
                embed_texts: Some(vec!["private source".into()]),
                ..Default::default()
            },
        },
    )
    .await;
    let InferenceOutcome::Error { error } = outcome else {
        panic!("mismatch must fail");
    };
    assert_eq!(error.code, "InvalidRequest");
    assert!(error.message.contains("OpenRouter"));
}

#[tokio::test]
async fn ipc_wired_private_embedding_port_serves_ollama_while_cloud_stays_locked() {
    use futures::AsyncReadExt;
    let cloud_http = http_client::FakeHttpClient::create(|_| async {
        panic!("ollama request must not reach cloud HTTP client")
    });
    let local_http = http_client::FakeHttpClient::create(|mut req| async move {
        assert_eq!(
            req.uri().to_string(),
            "http://localhost:11434/v1/embeddings"
        );
        assert!(
            !req.headers().contains_key("Authorization"),
            "keyless local ollama requests must omit empty Authorization headers"
        );
        let mut body_str = String::new();
        req.body_mut().read_to_string(&mut body_str).await?;
        let body: serde_json::Value = serde_json::from_str(&body_str)?;
        assert_eq!(body["model"], "qwen3-embedding:0.6b");
        assert_eq!(body["encoding_format"], "float");
        Ok(http_client::Response::builder().status(200).body(
            http_client::AsyncBody::from_bytes(
                br#"{"data":[{"index":0,"embedding":[0.5,0.5]}],"model":"qwen3-embedding:0.6b"}"#
                    .to_vec()
                    .into(),
            ),
        )?)
    });
    let openrouter =
        crate::inference_providers::provider_by_id("OpenRouter").expect("OpenRouter descriptor");
    let ollama = crate::inference_providers::provider_by_id("ollama").expect("ollama descriptor");
    assert_eq!(ollama.env_var, "", "ollama descriptor is keyless");

    let cloud_embedding = crate::LanguageModelEmbeddingPort::new(
        crate::ResolvedEmbeddingCredentials {
            provider: openrouter,
            api_key: "fixture-key".into(),
        },
        cloud_http,
        tokio::runtime::Handle::current(),
        4,
    );
    let private_embedding = crate::LanguageModelEmbeddingPort::new(
        crate::ResolvedEmbeddingCredentials {
            provider: ollama,
            api_key: String::new(),
        },
        local_http,
        tokio::runtime::Handle::current(),
        4,
    );

    SCOPED_IPC_PRIVATE_EMBEDDING_PORT.with(|slot| {
        *slot.borrow_mut() = Some(private_embedding);
    });
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    let outcome = dispatch(
        &port,
        Some(&cloud_embedding),
        &make_list_models_tx(),
        None,
        &make_provider_credential_tx(),
        None,
        None,
        InferenceRequest {
            id: 7,
            method: InferenceMethod::Embed,
            params: InferenceParams {
                embed_model: Some("ollama/qwen3-embedding:0.6b".into()),
                embed_texts: Some(vec!["private query".into()]),
                embed_dimensions: Some(2),
                ..Default::default()
            },
        },
    )
    .await;
    // Unwired third provider must still fail closed with InvalidRequest.
    let unwired = dispatch(
        &port,
        Some(&cloud_embedding),
        &make_list_models_tx(),
        None,
        &make_provider_credential_tx(),
        None,
        None,
        InferenceRequest {
            id: 8,
            method: InferenceMethod::Embed,
            params: InferenceParams {
                embed_model: Some("DeepInfra/Qwen/Qwen3-Embedding-8B".into()),
                embed_texts: Some(vec!["other".into()]),
                ..Default::default()
            },
        },
    )
    .await;
    SCOPED_IPC_PRIVATE_EMBEDDING_PORT.with(|slot| {
        *slot.borrow_mut() = None;
    });

    match outcome {
        InferenceOutcome::Embeddings {
            embeddings,
            actual_model,
            ..
        } => {
            assert_eq!(embeddings, vec![vec![0.5, 0.5]]);
            assert_eq!(actual_model.as_deref(), Some("qwen3-embedding:0.6b"));
        }
        other => panic!("expected Embeddings outcome from local port, got {other:?}"),
    }
    let err = require_error(unwired);
    assert_eq!(err.code, "InvalidRequest");
}

#[tokio::test]
async fn dispatch_embed_errors_without_embedding_port() {
    let request = InferenceRequest {
        id: 1,
        method: InferenceMethod::Embed,
        params: InferenceParams {
            embed_model: Some("test/model".to_string()),
            embed_texts: Some(vec!["hello".to_string()]),
            ..Default::default()
        },
    };

    let error = require_error(dispatch_canned(request).await); // no embedding port
    assert_eq!(error.code, "Connection");
    assert!(error.message.contains("embedding port not configured"));
}

// ── dispatch: generate paths ────────────────────────────────────────

#[tokio::test]
async fn dispatch_generate_returns_canned_result() {
    // Pins the basic `generate` dispatch path — the InferencePort is
    // called and the result is returned as `InferenceOutcome::Result`.
    let request = InferenceRequest {
        id: 42,
        method: InferenceMethod::Generate,
        params: InferenceParams {
            prompt: Some("hello".to_string()),
            parameters: LLMParameters::default(),
            ..Default::default()
        },
    };

    let result = require_result(dispatch_canned(request).await);
    assert_eq!(result.text, "canned response");
    assert_eq!(result.model, "test-model");
}

#[tokio::test]
async fn dispatch_generate_with_messages_returns_canned_result() {
    let request = InferenceRequest {
        id: 1,
        method: InferenceMethod::GenerateWithMessages,
        params: InferenceParams {
            messages: Some(vec![
                ChatMessage::system("You are a test."),
                ChatMessage::user("hello"),
            ]),
            parameters: LLMParameters::default(),
            ..Default::default()
        },
    };

    let result = require_result(dispatch_canned(request).await);
    assert_eq!(result.text, "canned response");
}

#[tokio::test]
async fn dispatch_generate_vision_returns_canned_result() {
    let request = InferenceRequest {
        id: 1,
        method: InferenceMethod::GenerateVision,
        params: InferenceParams {
            prompt: Some("describe this image".to_string()),
            images: Some(vec!["base64data".to_string()]),
            parameters: LLMParameters::default(),
            ..Default::default()
        },
    };

    let result = require_result(dispatch_canned(request).await);
    assert_eq!(result.text, "canned response");
}
// P17 / P3: the `dispatch` function has a defensive error arm at the
// bottom of the final `match request.method` that catches
// `Embed | ListModels | CreateWorktreeThread | Rerank` and returns
// `InferenceOutcome::Error` instead of panicking (the prior `unreachable!`
// was a DoS vector on peer-supplied values). That arm is only reachable
// if a non-generate method bypasses its early-return block — which the
// early-returns make impossible. These tests pin that each non-generate
// method is caught by its early-return (and thus the defensive arm is
// never hit): if a future refactor removes an early-return, the
// defensive arm would be reached and these tests would still pass —
// but the defensive arm's error message is distinct, so a regression
// test that asserts the early-return's specific error message catches
// the removal.

#[tokio::test]
async fn dispatch_list_models_errors_when_channel_dropped() {
    // `ListModels` is caught by an early-return that sends on
    // `list_models_tx`. If the receiver was dropped (server shutting
    // down), dispatch must return a Connection error — not reach the
    // defensive arm. This pins the early-return for `ListModels`.
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    // Create a channel whose receiver is immediately dropped — `send`
    // will return `Err`.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<(
        tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,
    )>();
    drop(rx);
    let list_models_tx = Arc::new(tx);
    let provider_credential_tx = make_provider_credential_tx();

    let request = InferenceRequest {
        id: 1,
        method: InferenceMethod::ListModels,
        params: InferenceParams::default(),
    };

    let outcome = dispatch(
        &port,
        None,
        &list_models_tx,
        None,
        &provider_credential_tx,
        None,
        None,
        request,
    )
    .await;
    let error = require_error(outcome);
    assert_eq!(error.code, "Connection");
    assert!(
        error.message.contains("list_models task dropped"),
        "expected list_models task-dropped error, got: {}",
        error.message
    );
}

#[tokio::test]
async fn dispatch_create_worktree_thread_errors_without_spawn_port() {
    // `CreateWorktreeThread` is caught by an early-return that checks
    // for `worktree_spawn_tx`. If the port is absent (no active
    // workspace), dispatch must return a Connection error — not reach
    // the defensive arm. This pins the early-return for
    // `CreateWorktreeThread`.
    let (server, request) = granted_worktree_request();

    let error = require_error(dispatch_canned(request).await); // no worktree spawn port
    assert_eq!(error.code, "Connection");
    assert!(
        error.message.contains("worktree spawn port not configured"),
        "expected worktree-spawn-port-not-configured error, got: {}",
        error.message
    );
    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[tokio::test]
async fn dispatch_create_worktree_thread_errors_when_channel_dropped() {
    // `CreateWorktreeThread` early-return: the spawn port is present but
    // the receiver was dropped (server shutting down). Dispatch must
    // return a Connection error — not reach the defensive arm.
    let (tx, rx) = tokio::sync::mpsc::channel::<WorktreeSpawnRequest>(WORKTREE_QUEUE_CAPACITY);
    drop(rx);
    let worktree_spawn_tx = Arc::new(tx);

    let (server, request) = granted_worktree_request();

    let error = require_error(dispatch_worktree(&worktree_spawn_tx, request).await);
    assert_eq!(error.code, "WorktreeSpawn");
    assert!(
        error.message.contains("not admitted"),
        "expected worktree-spawn-task-dropped error, got: {}",
        error.message
    );
    crate::delegation_grants::revoke_delegation_grant(&server);
}

fn worktree_request(grant: Option<String>, tools: Option<Vec<String>>) -> InferenceRequest {
    InferenceRequest {
        id: 1,
        method: InferenceMethod::CreateWorktreeThread,
        params: InferenceParams {
            tool_grant: grant,
            tool_allowlist: tools,
            worktree_prompt: Some("fixture".into()),
            ..Default::default()
        },
    }
}

async fn dispatch_worktree(
    tx: &Arc<tokio::sync::mpsc::Sender<WorktreeSpawnRequest>>,
    request: InferenceRequest,
) -> InferenceOutcome {
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    dispatch(
        &port,
        None,
        &make_list_models_tx(),
        Some(tx),
        &make_provider_credential_tx(),
        None,
        None,
        request,
    )
    .await
}

/// expect: [P1] missing, insufficient, revoked grants and absent narrowing enqueue no effects.
#[tokio::test]
async fn worktree_authority_denies_before_enqueue() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(WORKTREE_QUEUE_CAPACITY);
    let tx = Arc::new(tx);
    let server = format!("spawn-denied-{}", uuid::Uuid::new_v4());
    let insufficient =
        crate::delegation_grants::grant_for_server(&server, &["a/read".into()]).expect("grant");
    let revoked = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.into()],
    )
    .expect("grant");
    crate::delegation_grants::revoke_delegation_grant(&server);
    let valid = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.into()],
    )
    .expect("grant");
    for request in [
        worktree_request(None, Some(vec![])),
        worktree_request(Some(insufficient), Some(vec!["a/read".into()])),
        worktree_request(Some(revoked), Some(vec![])),
        worktree_request(Some(valid), None),
    ] {
        assert!(matches!(dispatch_worktree(&tx, request).await,
            InferenceOutcome::Error { error } if error.code == "Auth"));
        assert!(rx.try_recv().is_err());
    }
    crate::delegation_grants::revoke_delegation_grant(&server);
}

/// expect: [P1] the real queue consumer starts one valid spawn with only the intersection.
#[tokio::test]
async fn worktree_authority_is_intersected_and_revocable_at_dequeue() {
    for revoke in [false, true] {
        let server = format!("spawn-valid-{}", uuid::Uuid::new_v4());
        let grant = crate::delegation_grants::grant_for_server(
            &server,
            &[
                crate::delegation_grants::WORKTREE_SPAWN.into(),
                "a/read".into(),
            ],
        )
        .expect("grant");
        let (tx, mut rx) =
            tokio::sync::mpsc::channel::<WorktreeSpawnRequest>(WORKTREE_QUEUE_CAPACITY);
        let tx = Arc::new(tx);
        let send = tokio::spawn(async move {
            dispatch_worktree(
                &tx,
                worktree_request(Some(grant), Some(vec!["a/read".into(), "b/write".into()])),
            )
            .await
        });
        let request = rx.recv().await.expect("queued");
        if revoke {
            crate::delegation_grants::revoke_delegation_grant(&server);
        }
        let effects = std::sync::atomic::AtomicUsize::new(0);
        request
            .execute(|_, _, _, _, tools| {
                effects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                assert_eq!(tools, vec!["a/read"]);
                std::future::ready(Ok(WorktreeThreadInfo {
                    message: "spawned".into(),
                }))
            })
            .await;
        let outcome = send.await.expect("dispatch joined");
        assert_eq!(
            effects.load(std::sync::atomic::Ordering::SeqCst),
            usize::from(!revoke)
        );
        assert_eq!(
            matches!(outcome, InferenceOutcome::WorktreeThread { .. }),
            !revoke
        );
        crate::delegation_grants::revoke_delegation_grant(&server);
    }
}

/// expect: [P1] caller B disconnecting while A occupies the consumer never starts B.
#[tokio::test]
async fn worktree_disconnected_queued_request_never_starts() {
    let server_name = format!("spawn-cancel-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server_name,
        &[crate::delegation_grants::WORKTREE_SPAWN.into()],
    )
    .expect("grant");
    let (tx, mut rx) = tokio::sync::mpsc::channel::<WorktreeSpawnRequest>(1);
    let tx = Arc::new(tx);
    let (release, wait) = oneshot::channel::<()>();
    let a_tx = tx.clone();
    let a_grant = grant.clone();
    let a = tokio::spawn(async move {
        dispatch_worktree(&a_tx, worktree_request(Some(a_grant), Some(vec![]))).await
    });
    let first = rx.recv().await.expect("A queued");
    let (started, start) = oneshot::channel();
    let consumer = tokio::spawn(async move {
        first
            .execute(|_, _, _, _, _| async move {
                started.send(()).expect("start receiver");
                wait.await.expect("release A");
                Ok(WorktreeThreadInfo {
                    message: "A".into(),
                })
            })
            .await;
        rx.recv()
            .await
            .expect("B queued")
            .execute(|_, _, _, _, _| async {
                panic!("cancelled B must never start");
            })
            .await;
    });
    start.await.expect("A started");
    let (mut client, socket) = tokio::net::UnixStream::pair().expect("socket pair");
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    let backend_slot = Arc::new(IpcBackendSlot::new(IpcBackend {
        inference: port,
        embedding: None,
    }));
    let handler = tokio::spawn(handle_connection(
        socket,
        backend_slot,
        make_list_models_tx(),
        Some(tx.clone()),
        make_provider_credential_tx(),
        None,
        None,
    ));
    let bytes =
        serde_json::to_vec(&worktree_request(Some(grant), Some(vec![]))).expect("request JSON");
    client.write_all(&bytes).await.expect("request");
    client.write_all(b"\n").await.expect("newline");
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while tx.capacity() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("B reached bounded queue");
    drop(client);
    handler.await.expect("disconnect handled");
    release.send(()).expect("release consumer");
    consumer.await.expect("consumer joined");
    assert!(matches!(
        a.await.expect("A joined"),
        InferenceOutcome::WorktreeThread { .. }
    ));
    crate::delegation_grants::revoke_delegation_grant(&server_name);
}

/// expect: [P1] a full queue rejects rather than allocating more pending work.
#[tokio::test]
async fn worktree_queue_rejects_over_capacity() {
    let server = format!("spawn-full-{}", uuid::Uuid::new_v4());
    let grant = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.into()],
    )
    .expect("grant");
    let (tx, mut rx) = tokio::sync::mpsc::channel::<WorktreeSpawnRequest>(1);
    let tx = Arc::new(tx);
    let first_tx = tx.clone();
    let first_grant = grant.clone();
    let first = tokio::spawn(async move {
        dispatch_worktree(&first_tx, worktree_request(Some(first_grant), Some(vec![]))).await
    });
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while tx.capacity() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("queue filled");
    assert!(
        matches!(dispatch_worktree(&tx, worktree_request(Some(grant), Some(vec![]))).await,
        InferenceOutcome::Error { error } if error.message.contains("not admitted"))
    );
    first.abort();
    assert!(first.await.expect_err("cancelled").is_cancelled());
    rx.recv()
        .await
        .expect("queued first")
        .execute(|_, _, _, _, _| async {
            panic!("cancelled request must not run");
        })
        .await;
    crate::delegation_grants::revoke_delegation_grant(&server);
}

// ── Socket path / directory tests ──────────────────────────────────

#[test]
fn generate_socket_path_is_stable_within_a_process() {
    let path_a = generate_socket_path().unwrap();
    let path_b = generate_socket_path().unwrap();
    assert_eq!(
        path_a, path_b,
        "the socket path must be stable for the process lifetime — a per-instance path \
         turns the no-op→real re-wire into an env change that restarts every MCP child (P7h)"
    );
    assert!(
        path_a
            .to_string_lossy()
            .contains(&format!("kask-inference-{}", std::process::id())),
        "the path is pid-keyed so concurrent editor processes never collide"
    );
}

// The model-resolved re-wire swaps the serving backend in
// place; these pins hold the swap mechanics.

#[test]
fn backend_slot_swap_replaces_serving_ports_in_place() {
    let initial: Arc<dyn InferencePort> = Arc::new(crate::NoModelInferencePort);
    let slot = IpcBackendSlot::new(IpcBackend {
        inference: initial.clone(),
        embedding: None,
    });

    let before = slot.current();
    assert!(
        Arc::ptr_eq(&before.inference, &initial),
        "current() must serve the backend the slot was built with"
    );

    let replacement: Arc<dyn InferencePort> = Arc::new(crate::NoModelInferencePort);
    slot.swap(replacement.clone(), None);

    let after = slot.current();
    assert!(
        Arc::ptr_eq(&after.inference, &replacement),
        "swap must replace the inference port in place"
    );
}

#[test]
fn swap_inference_ipc_ports_without_a_server_returns_false_and_keeps_the_socket_path() {
    // No `InferenceIpcServer::start` runs in this test binary, so the
    // global slot is empty: the swap must report false (the caller falls
    // back to a fresh start) and must not touch the socket-path global —
    // the re-wire never changes `HKASK_INFERENCE_SOCKET` (P7h).
    crate::inference_socket::remember_inference_socket_path("/tmp/kask-test-swap-socket-path.sock");
    let swapped = swap_inference_ipc_ports(Arc::new(crate::NoModelInferencePort), None);
    assert!(!swapped, "no server is running in this test process");
    assert_eq!(
        crate::get_inference_socket_path().as_deref(),
        Some("/tmp/kask-test-swap-socket-path.sock")
    );
}

#[test]
fn generate_socket_path_is_in_private_dir() {
    let path = generate_socket_path().unwrap();
    let parent = path.parent().unwrap();
    // The parent directory must exist (ensure_private_dir created it).
    assert!(parent.exists(), "socket parent dir must exist");
    // Verify the directory is owner-only (0700) on unix.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(parent).unwrap();
        let mode = metadata.permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "socket dir must be 0700, got {mode:o}");
    }
    // Clean up the directory we created.
    let _ = std::fs::remove_dir(parent);
}

#[test]
fn ensure_private_dir_creates_0700_dir() {
    let temp = std::env::temp_dir();
    let test_dir = temp.join(format!("kask-test-ensure-private-{}", std::process::id()));
    // Clean up any stale dir from a prior run.
    let _ = std::fs::remove_dir_all(&test_dir);

    ensure_private_dir(&test_dir).unwrap();

    assert!(test_dir.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&test_dir).unwrap();
        let mode = metadata.permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "dir must be 0700, got {mode:o}");
    }

    let _ = std::fs::remove_dir_all(&test_dir);
}

#[test]
fn ensure_private_dir_tightens_existing_dir() {
    let temp = std::env::temp_dir();
    let test_dir = temp.join(format!("kask-test-ensure-tighten-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&test_dir);

    // Create the dir with overly-permissive mode first.
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o755)
            .create(&test_dir)
            .unwrap();
    }

    // ensure_private_dir should tighten it to 0700.
    ensure_private_dir(&test_dir).unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = std::fs::metadata(&test_dir).unwrap();
        let mode = metadata.permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "dir must be tightened to 0700, got {mode:o}");
    }

    let _ = std::fs::remove_dir_all(&test_dir);
}

// ── Embedding error classification test ────────────────────────────
//
// Pins the fix for the review finding that all embedding errors were
// labeled "Connection": `embed_error_outcome` (the dispatch Embed
// arm's classifier) maps each `EmbeddingGenerationError` variant to a
// distinct error code, and the `Api` status travels structurally so
// the client reconstructs the exact variant instead of re-parsing the
// message string.

#[test]
fn embed_error_outcome_classifies_variants_and_preserves_api_status() {
    let InferenceOutcome::Error { error } = embed_error_outcome(
        hkask_types::EmbeddingGenerationError::Json("test".to_string()),
    ) else {
        panic!("an embedding failure must map to the Error outcome");
    };
    assert_eq!(error.code, "Json");
    assert_eq!(error.message, "test");
    assert_eq!(error.status, None);

    let InferenceOutcome::Error { error } = embed_error_outcome(
        hkask_types::EmbeddingGenerationError::Api(429, "rate limited".to_string()),
    ) else {
        panic!("an embedding failure must map to the Error outcome");
    };
    assert_eq!(error.code, "Api");
    assert_eq!(error.message, "rate limited");
    assert_eq!(error.status, Some(429));
}

// ── Nostr sign dispatch (D106) ──

fn sign_request(grant: Option<String>) -> InferenceRequest {
    InferenceRequest {
        id: 1,
        method: InferenceMethod::SignNostrNote,
        params: InferenceParams {
            tool_grant: grant,
            nostr_content: Some("fixture".into()),
            nostr_created_at: Some(1),
            nostr_relays: Some(vec!["wss://relay.example".into()]),
            ..Default::default()
        },
    }
}

/// expect: a sign request without the sign grant is refused `Auth` at
/// dispatch and nothing is enqueued to the GPUI side; a request with a
/// worktree grant is refused the same way; a granted request with no
/// sign port fails `Connection`, never the defensive arm.
#[tokio::test]
async fn dispatch_sign_nostr_note_refuses_without_the_grant_and_enqueues_nothing() {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<NostrSignRequest>(NOSTR_SIGN_QUEUE_CAPACITY);
    let tx = Arc::new(tx);
    let port: Arc<dyn InferencePort> = Arc::new(CannedInferencePort);
    let dispatch_sign = |request: InferenceRequest| {
        let port = port.clone();
        let tx = tx.clone();
        async move {
            dispatch(
                &port,
                None,
                &make_list_models_tx(),
                None,
                &make_provider_credential_tx(),
                Some(&tx),
                None,
                request,
            )
            .await
        }
    };
    let server = format!("sign-dispatch-{}", uuid::Uuid::new_v4());

    let error = require_error(dispatch_sign(sign_request(None)).await);
    assert_eq!(error.code, "Auth");

    let worktree = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::WORKTREE_SPAWN.to_string()],
    )
    .expect("grant");
    let error = require_error(dispatch_sign(sign_request(Some(worktree))).await);
    assert_eq!(error.code, "Auth");
    assert!(
        rx.try_recv().is_err(),
        "a refused request reached the GPUI side"
    );

    let signing = crate::delegation_grants::grant_for_server(
        &server,
        &[crate::delegation_grants::NOSTR_SIGN.to_string()],
    )
    .expect("grant");
    let error = require_error(dispatch_canned(sign_request(Some(signing.clone()))).await);
    assert_eq!(error.code, "Connection");
    assert!(error.message.contains("sign port not configured"));

    // Granted and ported: the request is enqueued with what the operator
    // will be shown, and the dispatch waits for the GPUI side's answer.
    let pending = tokio::spawn({
        let port = port.clone();
        let tx = tx.clone();
        let request = sign_request(Some(signing));
        async move {
            dispatch(
                &port,
                None,
                &make_list_models_tx(),
                None,
                &make_provider_credential_tx(),
                Some(&tx),
                None,
                request,
            )
            .await
        }
    });
    let enqueued = rx.recv().await.expect("enqueued");
    match &enqueued.operation {
        crate::nostr_signing::NostrSignOperation::Note {
            content, relays, ..
        } => {
            assert_eq!(content, "fixture");
            assert_eq!(relays, &vec!["wss://relay.example".to_string()]);
        }
        other => panic!("expected Note operation, got {other:?}"),
    }
    let _ = enqueued.reply.send(Err(InferenceErrorPayload {
        code: "Cancelled".into(),
        message: "declined in the test".into(),
        status: None,
    }));
    let error = require_error(pending.await.expect("dispatch task"));
    assert_eq!(error.code, "Cancelled");
    crate::delegation_grants::revoke_delegation_grant(&server);
}

#[cfg(test)]
mod ifc_observe_tests {
    use super::*;

    #[test]
    fn child_grant_observation_names_sink_and_delegated_source() {
        use hkask_types::ifc::{
            IfcDecision, IfcEnforcementPoint, SensitiveSink, TaintSource, TrustLabel,
            clear_observe_records, observe_records, set_ifc_enabled,
        };

        set_ifc_enabled(true);
        clear_observe_records();
        observe_ifc_child_tools(&[
            "wallet/wallet_send_ecash".to_string(),
            "research/search".to_string(),
        ]);
        let records = observe_records();
        set_ifc_enabled(false);

        let record = records
            .iter()
            .find(|entry| entry.record.tool == "wallet/wallet_send_ecash")
            .expect("sensitive child tool must produce an observe record");
        let record = &record.record;
        assert_eq!(
            record.enforcement_point,
            IfcEnforcementPoint::InferenceIpcGrant
        );
        assert_eq!(record.sink, SensitiveSink::WalletSpendOrRestore);
        assert_eq!(record.context_label, TrustLabel::UntrustedExternal);
        assert_eq!(record.decision, IfcDecision::WouldRequireApproval);
        assert_eq!(
            record.taint_sources,
            vec![TaintSource::delegated_child("wallet/wallet_send_ecash")]
        );
        assert!(
            !records
                .iter()
                .any(|entry| entry.record.tool == "research/search"),
            "non-sensitive child tools must not produce records"
        );
        clear_observe_records();
    }
}
