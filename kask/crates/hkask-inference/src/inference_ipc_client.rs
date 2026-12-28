//! `InferenceIpcClient` — an `InferencePort` implementation that delegates
//! to a Unix socket connection back to the zed process.
//!
//! This is the MCP-server side of the inference IPC bridge. When zed launches
//! an MCP server child process, it passes a Unix socket path via the
//! `HKASK_INFERENCE_SOCKET` env var. The MCP server constructs an
//! calls are routed back to zed's `LanguageModelRegistry` (with guard,
//! and zed's configured API keys).
//!
//! ## Protocol
//!
//! Newline-delimited JSON over a Unix socket. Each request is a single line;
//! each response is a single line. The `id` field correlates responses to
//! requests.
//!
//! ## Connection management
//!
//! The client opens a **new connection per request**. This allows concurrent
//! requests to run in parallel — the server side already spawns a task per
//! connection (`handle_connection`), so multiple in-flight requests are
//! handled independently. Unix domain socket `connect()` is a kernel-level
//! operation with no network round-trip, so the per-request overhead is
//! negligible (microseconds) compared to the inference call itself (seconds).
//!
//! The previous design held a single `Mutex<UnixStream>` which serialized all
//! requests — even with concurrent `tokio::spawn` tasks, only one request
//! could be in flight at a time, making parallel embedding of large corpora
//! impractical.
//!
//! ## Why not streaming?
//!
//! Streaming is not supported over IPC — the server side collects the stream
//! and returns a single `InferenceResult`. This matches the existing
//! `LanguageModelInferencePort` pattern and is sufficient for MCP server use
//! cases (OCR, classification, summarization, etc.).
//!
//! ## Transport vs. outcome errors
//!
//! Every IPC method shares one transport skeleton — open a connection,
//! serialize the request, write + flush, read the response line, deserialize,
//! verify the correlation id — owned by [`InferenceIpcClient::ipc_roundtrip`].
//! Transport failures (a dead socket, a malformed line, an id mismatch) are
//! [`IpcTransportError`]s, mapped to each method's error type by a `From` impl.
//! What the method then does with the validated [`InferenceResponse`] — which
//! [`InferenceOutcome`] variant it expected — is irreducibly per-method, so
//! the outcome match stays at the call site. The matches are exhaustive (every
//! variant named) so that adding a new `InferenceOutcome` variant is a
//! compile error in every caller, not a silent fall-through.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use futures::FutureExt;
use hkask_ipc_wire::inference_ipc::{
    INFERENCE_SOCKET_ENV, InferenceMethod, InferenceOutcome, InferenceParams, InferenceRequest,
    InferenceResponse, MAX_IPC_LINE_BYTES,
};
use hkask_types::strip_provider_prefix;
use hkask_types::template::LLMParameters;
use hkask_types::{
    ChatMessage, ChatToolDefinition, EmbeddingGenerationError, InferenceError, InferencePort,
    InferenceResult,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

/// Fallback file path for the inference IPC socket path.
///
/// Written by `kask_bridge::set_inference_socket_path` so MCP server child
/// processes can discover the socket even when their env lacks
/// The XDG runtime directory for the inference-socket-path file — the ONE
/// resolver shared by publication (`kask_bridge::inference_socket`) and
/// discovery (this client) so the two sides can never diverge.
///
/// Resolution: `XDG_RUNTIME_DIR` when set and non-empty, else
/// `/run/user/{uid}` from the real UID (`/proc/self/status` — std-only, no
/// libc/unsafe). `None` when neither resolves (no XDG and no readable
/// /proc, e.g. non-Linux): callers must treat that as "no location" —
/// falling back to a hardcoded UID would publish/discover in ANOTHER
/// user's directory, which is worse than nothing.
pub fn runtime_dir() -> Option<String> {
    runtime_dir_with(std::env::var("XDG_RUNTIME_DIR").ok().as_deref(), own_uid())
}

/// The pure resolution core — testable without env/proc access.
/// `xdg` wins when non-empty; otherwise the per-UID fallback; otherwise
/// `None` (never a hardcoded UID).
pub fn runtime_dir_with(xdg: Option<&str>, uid: Option<u32>) -> Option<String> {
    match xdg {
        Some(xdg) if !xdg.is_empty() => Some(xdg.to_string()),
        _ => uid.map(|uid| format!("/run/user/{uid}")),
    }
}

/// Our real UID, std-only (no `unsafe`/`libc` — both forbidden in hkask
/// crates): read from `/proc/self/status`. `None` when unreadable.
fn own_uid() -> Option<u32> {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find(|line| line.starts_with("Uid:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|value| value.parse::<u32>().ok())
        })
}

/// `HKASK_INFERENCE_SOCKET` (e.g. after a self-healing reconnect using a
/// stale `LaunchSpec`).
fn read_socket_path_from_file() -> Option<String> {
    let read = |path: std::path::PathBuf| {
        std::fs::read_to_string(path)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };

    // Primary: the XDG/runtime-dir location used when XDG_RUNTIME_DIR is set.
    if let Some(dir) = runtime_dir()
        && let Some(path) = read(std::path::PathBuf::from(format!(
            "{dir}/kask/inference-socket-path"
        )))
    {
        return Some(path);
    }

    // Fallback: the listener's temp-dir location when XDG_RUNTIME_DIR is
    // unset. `kask_bridge::inference_ipc_server::inference_socket_dir`
    // binds here; publication writes here too. Without this fallback a
    // stale-env child cannot discover the socket.
    let uid = own_uid()?;
    read(
        std::env::temp_dir()
            .join(format!("kask-inference-{uid}"))
            .join("inference-socket-path"),
    )
}

/// Grace margin added on top of the server's admission-to-completion timeout
/// when computing the IPC read deadline.
///
/// The client must strictly outlast the server: when the server gives up at
/// `T` (its `inference_timeout`), the response is written shortly after, and
/// the client must still be reading to receive it instead of having already
/// closed the socket and triggered a `BrokenPipe` on the server's write. The
/// grace covers scheduling jitter on the server's timeout future and the
/// round-trip from the server's timeout firing to the response line being
/// flushed. 30s is generous relative to those (microseconds-to-milliseconds)
/// and short relative to a genuine server hang (minutes).
const IPC_READ_TIMEOUT_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// Fallback read deadline when the server has not published
/// `HKASK_INFERENCE_TIMEOUT_SECS` — e.g. an older server, or an out-of-process
/// client. Conservative: longer than the historical 120s default, so a
/// server running the current default (300s) doesn't trigger a storm of
/// premature `BrokenPipe` writes when this client is paired with it. The
/// server's own `inference_timeout` still bounds the request, so this only
/// affects how long the client waits for the server's response (or its
/// timeout response) — never the inference itself.
const IPC_READ_TIMEOUT_FALLBACK: std::time::Duration = std::time::Duration::from_secs(600);

/// Compute the IPC read deadline for a single response line.
///
/// Reads `HKASK_INFERENCE_TIMEOUT_SECS` (the server's total admitted lifetime
/// bound) and returns `server_timeout + IPC_READ_TIMEOUT_GRACE` so the client
/// strictly outlasts the server. Without this alignment, a slow-but-alive
/// request whose queue/establishment/drain takes `T_client < T_request < T_server`
/// produces a `BrokenPipe` warn storm: the client gives up at `T_client`,
/// closes its socket, and the server's response write at `T_server` hits EPIPE.
/// With alignment, the client waits past `T_server`, so a timed-out inference
/// produces one timeout (the server's), not two contradictory warnings.
///
/// Falls back to `IPC_READ_TIMEOUT_FALLBACK` when the env var is unset or
/// unparseable — the server's own `inference_timeout` still bounds the
/// inference, so the fallback only affects how long the client waits for the
/// server's response (or its timeout response), not the inference itself. A
/// malformed value is logged once via `tracing::warn!` naming the offending
/// value (see `.rules` — "Numeric env vars that fail to parse must `log::warn!`
/// naming the malformed value, not silently fall back").
fn ipc_read_timeout() -> std::time::Duration {
    match std::env::var(hkask_ipc_wire::inference_ipc::INFERENCE_TIMEOUT_ENV) {
        Ok(raw) if !raw.is_empty() => match raw.parse::<u64>() {
            Ok(0) => {
                tracing::warn!(
                    target: "hkask.inference",
                    env_var = hkask_ipc_wire::inference_ipc::INFERENCE_TIMEOUT_ENV,
                    raw = %raw,
                    "HKASK_INFERENCE_TIMEOUT_SECS is 0 — using fallback {}s \
                     (0 means disable on the server side and is not a valid client \
                     read deadline)",
                    IPC_READ_TIMEOUT_FALLBACK.as_secs(),
                );
                IPC_READ_TIMEOUT_FALLBACK
            }
            Ok(secs) => std::time::Duration::from_secs(secs) + IPC_READ_TIMEOUT_GRACE,
            Err(_) => {
                tracing::warn!(
                    target: "hkask.inference",
                    env_var = hkask_ipc_wire::inference_ipc::INFERENCE_TIMEOUT_ENV,
                    raw = %raw,
                    "HKASK_INFERENCE_TIMEOUT_SECS is not a valid u64 — using fallback \
                     {}s",
                    IPC_READ_TIMEOUT_FALLBACK.as_secs(),
                );
                IPC_READ_TIMEOUT_FALLBACK
            }
        },
        _ => IPC_READ_TIMEOUT_FALLBACK,
    }
}

/// Resolve the read deadline for one request.
///
/// The server honors a per-request `timeout_hint_secs` (for example the OCR
/// pipeline's 1200s budget) on top of its global `inference_timeout`, so the
/// client must outlast the larger of the two. Without this, a hinted request
/// is cut off at the global deadline while the server is still working — the
/// client closes the socket and the server's eventual write hits `BrokenPipe`.
fn ipc_read_timeout_for(
    base: std::time::Duration,
    timeout_hint_secs: Option<u64>,
) -> std::time::Duration {
    match timeout_hint_secs {
        Some(secs) if secs > 0 => {
            base.max(std::time::Duration::from_secs(secs) + IPC_READ_TIMEOUT_GRACE)
        }
        _ => base,
    }
}

/// Deadline for the local IPC connect phase.
const IPC_CONNECT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
/// Deadline for writing one request and flushing it to the local IPC socket.
const IPC_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Bound one transport phase with a typed timeout. The read path has its own
/// server-aligned deadline; this covers the stages before that read starts.
async fn transport_phase_timeout<F, T>(
    future: F,
    timeout: std::time::Duration,
    phase: &str,
) -> std::io::Result<T>
where
    F: std::future::Future<Output = std::io::Result<T>>,
{
    tokio::time::timeout(timeout, future).await.map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("IPC {phase} timed out after {}s", timeout.as_secs()),
        )
    })?
}

/// Read one newline-delimited response from the socket, capped at
/// `MAX_IPC_LINE_BYTES`. Returns `None` when the server closed the
/// connection before sending any bytes; a line without a terminating
/// newline (overlong or truncated) is an error.
async fn read_response_line(
    stream: &mut UnixStream,
    timeout_hint_secs: Option<u64>,
) -> Result<Option<String>, std::io::Error> {
    read_response_line_with_timeout(
        stream,
        ipc_read_timeout_for(ipc_read_timeout(), timeout_hint_secs),
    )
    .await
}

/// Read one newline-delimited response with an explicit timeout.
async fn read_response_line_with_timeout(
    stream: &mut UnixStream,
    timeout: std::time::Duration,
) -> Result<Option<String>, std::io::Error> {
    // +1 so a line of exactly cap bytes followed by a newline is accepted
    // while anything longer is detected as missing-newline.
    let mut reader = BufReader::new(stream.take(MAX_IPC_LINE_BYTES + 1));
    let mut line = String::new();
    let bytes_read = tokio::time::timeout(timeout, reader.read_line(&mut line))
        .await
        .map_err(|_elapsed| {
            std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                format!("IPC read timed out after {}s", timeout.as_secs()),
            )
        })??;
    if bytes_read == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "IPC response exceeds MAX_IPC_LINE_BYTES or is truncated",
        ));
    }
    line.pop();
    Ok(Some(line))
}

/// A transport-layer failure in the IPC roundtrip — distinct from an
/// [`InferenceOutcome::Error`] returned by the bridge. [`ipc_roundtrip`]
/// returns this; each method maps it to its own error type via a `From` impl,
/// so the transport skeleton stays error-type-agnostic.
///
/// [`ipc_roundtrip`]: InferenceIpcClient::ipc_roundtrip
#[derive(Debug)]
enum IpcTransportError {
    /// Serialize or deserialize failure — maps to the `Json` variant of the
    /// method's error type.
    Json(String),
    /// Connection-level failure (write/flush/read/closed/id-mismatch) — maps to
    /// the `Connection` variant of the method's error type.
    Connection(String),
}

impl From<IpcTransportError> for InferenceError {
    fn from(e: IpcTransportError) -> Self {
        match e {
            IpcTransportError::Json(m) => InferenceError::Json(m),
            IpcTransportError::Connection(m) => InferenceError::Connection(m),
        }
    }
}

impl From<IpcTransportError> for EmbeddingGenerationError {
    fn from(e: IpcTransportError) -> Self {
        match e {
            IpcTransportError::Json(m) => EmbeddingGenerationError::Json(m),
            IpcTransportError::Connection(m) => EmbeddingGenerationError::Connection(m),
        }
    }
}

/// Format the diagnostic message for an [`InferenceOutcome`] variant that the
/// request did not expect. Centralizes the "unexpected outcome" wording so the
/// per-method outcome matches stay exhaustive (every variant named) without
/// duplicating the message string across five call sites. Takes `method` by
/// reference so the caller can keep its owned value for the match arms.
fn unexpected_outcome_msg(method: &InferenceMethod, variant: &'static str) -> String {
    format!("received {variant} outcome for a {method:?} request")
}

/// The variant-name half of an unexpected-outcome message, derived from the
/// outcome value so the per-call match arms and the message cannot drift
/// apart.
fn outcome_variant_name(outcome: &InferenceOutcome) -> &'static str {
    match outcome {
        InferenceOutcome::Result { .. } => "Result",
        InferenceOutcome::Error { .. } => "Error",
        InferenceOutcome::Embeddings { .. } => "Embeddings",
        InferenceOutcome::ModelList { .. } => "ModelList",
        InferenceOutcome::WorktreeThread { .. } => "WorktreeThread",
        InferenceOutcome::RerankScores { .. } => "RerankScores",
        InferenceOutcome::DecisionAnswers { .. } => "DecisionAnswers",
        InferenceOutcome::NostrSignedEvent { .. } => "NostrSignedEvent",
        InferenceOutcome::WalletSpendApproved { .. } => "WalletSpendApproved",
        InferenceOutcome::WalletNwcResult { .. } => "WalletNwcResult",
        InferenceOutcome::WalletToolResult { .. } => "WalletToolResult",
    }
}

/// The shared tail of every IPC call method's outcome match: an `Error`
/// outcome maps through, and any other unexpected variant surfaces as a
/// Connection error naming what arrived instead. Each call method matches
/// its one expected variant first and routes everything else here, so the
/// per-method matches stay one arm instead of eight.
fn unexpected_outcome_error(method: &InferenceMethod, outcome: InferenceOutcome) -> InferenceError {
    match outcome {
        InferenceOutcome::Error { error } => error.into(),
        other => {
            InferenceError::Connection(unexpected_outcome_msg(method, outcome_variant_name(&other)))
        }
    }
}

/// An `InferencePort` that delegates to a Unix socket connection back to zed.
///
/// Construct with `InferenceIpcClient::connect()` or
/// `InferenceIpcClient::from_env()`.
///
/// Opens a new connection per request so concurrent callers are not
/// serialized behind a single stream lock. The server side spawns a task
/// per connection, so parallel requests are handled independently.
#[derive(Clone)]
pub struct InferenceIpcClient {
    /// The socket path — each `ipc_roundtrip` opens a fresh connection here.
    socket_path: Arc<std::path::PathBuf>,
    /// Next request ID. Shared across clones so each request gets a unique id.
    next_id: Arc<AtomicU64>,
}

impl InferenceIpcClient {
    /// Connect to a Unix socket at the given path.
    ///
    /// Verifies the socket is reachable by opening and immediately closing a
    /// test connection. The actual socket path is stored for per-request
    /// connections in `ipc_roundtrip`.
    pub async fn connect(socket_path: &Path) -> Result<Self, InferenceError> {
        // Verify the socket is reachable — open a connection and drop it.
        let _ = transport_phase_timeout(
            UnixStream::connect(socket_path),
            IPC_CONNECT_TIMEOUT,
            "connect",
        )
        .await
        .map_err(|e| InferenceError::Connection(format!("IPC connect failed: {e}")))?;
        Ok(Self {
            socket_path: Arc::new(socket_path.to_path_buf()),
            next_id: Arc::new(AtomicU64::new(1)),
        })
    }

    /// Construct from the `HKASK_INFERENCE_SOCKET` env var, with a
    /// file-based fallback.
    ///
    /// Returns `None` if neither the env var nor the fallback file is
    /// set (MCP server falls back to `MediaRouter::from_env()`). The
    /// fallback file (`$XDG_RUNTIME_DIR/kask/inference-socket-path`) is
    /// written by `set_inference_socket_path` in `kask_bridge` and covers
    /// the case where the MCP server was relaunched by the self-healing
    /// mechanism with a stale `LaunchSpec` that predates the IPC server
    /// start — the env var is absent in the stale env, but the file
    /// always reflects the current socket path.
    pub async fn from_env() -> Option<Result<Self, InferenceError>> {
        let path = std::env::var(INFERENCE_SOCKET_ENV)
            .ok()
            .filter(|p| !p.is_empty())
            .or_else(read_socket_path_from_file)?;
        Some(Self::connect(Path::new(&path)).await)
    }

    /// Send a request and receive the validated response.
    ///
    /// Opens a **new connection** to the IPC socket for each call, so
    /// concurrent callers are not serialized behind a single stream lock.
    /// The server side spawns a task per connection, so parallel requests
    /// are handled independently. Unix domain socket `connect()` is a
    /// kernel-level operation with no network round-trip — the overhead is
    /// negligible compared to the inference call itself.
    ///
    /// Takes `method` by reference (cloning once for the wire request) so the
    /// caller keeps its owned value for the per-method outcome match. The
    /// outcome classification is irreducibly per-method — each expects a
    /// different `InferenceOutcome` variant and success type — so it lives at
    /// the call site.
    async fn ipc_roundtrip(
        &self,
        method: &InferenceMethod,
        params: InferenceParams,
    ) -> Result<InferenceResponse, IpcTransportError> {
        let mut params = params;
        if params.calling_actor.is_none() {
            params.calling_actor = hkask_types::ifc::current_calling_actor();
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = InferenceRequest {
            id,
            method: method.clone(),
            params,
        };
        let request_json = serde_json::to_string(&request)
            .map_err(|e| IpcTransportError::Json(format!("IPC serialize failed: {e}")))?;

        // Open a fresh connection for this request. Each connection is
        // handled by its own server-side task, so concurrent callers run
        // in parallel.
        let mut stream = transport_phase_timeout(
            UnixStream::connect(&*self.socket_path),
            IPC_CONNECT_TIMEOUT,
            "connect",
        )
        .await
        .map_err(|e| IpcTransportError::Connection(format!("IPC connect failed: {e}")))?;

        // Send the request as one bounded write phase. A peer that accepts
        // the connection but never drains the socket must not block the
        // caller before the server's admission/deadline machinery sees it.
        let mut request_bytes = request_json.into_bytes();
        request_bytes.push(b'\n');
        transport_phase_timeout(
            async {
                stream.write_all(&request_bytes).await?;
                stream.flush().await
            },
            IPC_WRITE_TIMEOUT,
            "write",
        )
        .await
        .map_err(|e| IpcTransportError::Connection(format!("IPC write failed: {e}")))?;

        let line = read_response_line(&mut stream, request.params.parameters.timeout_hint_secs)
            .await
            .map_err(|e| IpcTransportError::Connection(format!("IPC read failed: {e}")))?;
        let line = match line {
            Some(line) => line,
            None => {
                return Err(IpcTransportError::Connection(
                    "IPC socket closed by server".into(),
                ));
            }
        };

        let response: InferenceResponse = serde_json::from_str(&line)
            .map_err(|e| IpcTransportError::Json(format!("IPC deserialize failed: {e}")))?;

        if response.id != id {
            return Err(IpcTransportError::Connection(format!(
                "IPC ID mismatch: expected {id}, got {}",
                response.id
            )));
        }

        Ok(response)
    }

    /// Send a generate request and return the result.
    async fn call(
        &self,
        method: InferenceMethod,
        params: InferenceParams,
    ) -> Result<InferenceResult, InferenceError> {
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::Result { result } => Ok(result),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Send an embedding request and receive the response.
    async fn call_embed(
        &self,
        model: &str,
        texts: &[String],
        dimensions: Option<u32>,
    ) -> Result<hkask_types::EmbeddingBatch, EmbeddingGenerationError> {
        let method = InferenceMethod::Embed;
        let params = InferenceParams {
            embed_model: Some(model.to_string()),
            embed_texts: Some(texts.to_vec()),
            embed_dimensions: dimensions,
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::Embeddings {
                embeddings,
                requested_model,
                actual_model,
                usage,
            } => Ok(hkask_types::EmbeddingBatch {
                vectors: embeddings,
                requested_model: if requested_model.is_empty() {
                    model.to_string()
                } else {
                    requested_model
                },
                actual_model,
                usage,
            }),
            InferenceOutcome::Error { error } => Err(match error.code.as_str() {
                "InvalidRequest" => EmbeddingGenerationError::InvalidRequest(error.message),
                "Json" => EmbeddingGenerationError::Json(error.message),
                // A configuration failure must survive the boundary as
                // NotConfigured — the `_` fallback would rebuild it as
                // Connection and make a config failure retryable, exactly
                // what the variant forbids.
                "NotConfigured" => EmbeddingGenerationError::NotConfigured(error.message),
                // The server carries the provider's original status
                // structurally; reconstructing it keeps retry policy
                // status-accurate (a 401 is not retryable, a 429 is).
                // Status-less Api-coded payloads (EmptyResponse,
                // DimensionMismatch) fall back to Connection — absence,
                // never a fabricated status.
                "Api" => match error.status {
                    Some(status) => EmbeddingGenerationError::Api(status, error.message),
                    None => {
                        EmbeddingGenerationError::Connection(error.code + ": " + &error.message)
                    }
                },
                _ => EmbeddingGenerationError::Connection(error.code + ": " + &error.message),
            }),
            other => Err(EmbeddingGenerationError::Connection(
                unexpected_outcome_msg(&method, outcome_variant_name(&other)),
            )),
        }
    }

    /// Generate embeddings for a batch of texts via the IPC bridge.
    ///
    /// `model` is the provider-prefixed model string (e.g.
    /// `DEFAULT_EMBEDDING_MODEL`). The zed process strips the
    /// prefix and resolves credentials from its `LanguageModelRegistry`.
    pub async fn embed(
        &self,
        model: &str,
        texts: &[String],
    ) -> Result<Vec<Vec<f32>>, EmbeddingGenerationError> {
        if texts.is_empty() {
            return Err(EmbeddingGenerationError::EmptyResponse);
        }
        Ok(self.call_embed(model, texts, None).await?.vectors)
    }

    /// List available models from zed's `LanguageModelRegistry` via the IPC bridge.
    async fn call_list_models(
        &self,
    ) -> Result<Vec<hkask_ipc_wire::inference_ipc::ModelListEntry>, InferenceError> {
        let method = InferenceMethod::ListModels;
        let response = self
            .ipc_roundtrip(&method, InferenceParams::default())
            .await?;
        match response.outcome {
            InferenceOutcome::ModelList { models } => Ok(models),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Rerank documents against a query with a dedicated reranker via the
    /// IPC bridge. The zed side holds the provider API key and calls the
    /// provider's rerank endpoint directly.
    async fn call_rerank(
        &self,
        model: &str,
        query: &str,
        documents: &[String],
    ) -> Result<hkask_types::RerankBatch, InferenceError> {
        let method = InferenceMethod::Rerank;
        let params = InferenceParams {
            rerank_model: Some(model.to_string()),
            rerank_query: Some(query.to_string()),
            rerank_documents: Some(documents.to_vec()),
            ..InferenceParams::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::RerankScores { scores, usage } => {
                Ok(hkask_types::RerankBatch { scores, usage })
            }
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Rerank documents against a query via the IPC bridge. Public entry
    /// point — validates inputs, then delegates to `call_rerank`.
    pub async fn rerank_documents(
        &self,
        model: &str,
        query: &str,
        documents: &[String],
    ) -> Result<hkask_types::RerankBatch, InferenceError> {
        if documents.is_empty() {
            return Err(InferenceError::Generation(
                "rerank requires at least one document".to_string(),
            ));
        }
        self.call_rerank(model, query, documents).await
    }

    /// Ask a decision model typed score questions about a state via the
    /// IPC bridge. The zed side holds the provider API key and calls the
    /// provider's Decisions endpoint directly.
    async fn call_decision(
        &self,
        model: &str,
        state: &str,
        questions: &[hkask_ipc_wire::inference_ipc::DecisionQuestion],
    ) -> Result<hkask_types::ports::DecisionBatch, InferenceError> {
        let method = InferenceMethod::Decision;
        let params = InferenceParams {
            decision_model: Some(model.to_string()),
            decision_state: Some(state.to_string()),
            decision_questions: Some(questions.to_vec()),
            ..InferenceParams::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::DecisionAnswers {
                answers,
                model,
                usage,
            } => Ok(hkask_types::ports::DecisionBatch {
                answers,
                model,
                usage,
            }),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask a decision model typed questions about a state. Public entry
    /// point — validates inputs, then delegates to `call_decision`.
    pub async fn decide_questions(
        &self,
        model: &str,
        state: &str,
        questions: &[hkask_ipc_wire::inference_ipc::DecisionQuestion],
    ) -> Result<hkask_types::ports::DecisionBatch, InferenceError> {
        if state.trim().is_empty() {
            return Err(InferenceError::Generation(
                "decision requires a non-empty state".to_string(),
            ));
        }
        if questions.is_empty() {
            return Err(InferenceError::Generation(
                "decision requires at least one question".to_string(),
            ));
        }
        self.call_decision(model, state, questions).await
    }

    /// Create a sibling agent thread in a new git worktree workspace on the
    /// zed side. The thread runs in an isolated worktree (separate from the
    /// user's working tree). Used by `kanban_task_spawn` to isolate spawned
    /// agents (P1: worktree/terminal model). Returns the new thread's id and
    /// worktree path.
    pub async fn create_worktree_thread(
        &self,
        prompt: &str,
        title: &str,
        worktree_name: Option<&str>,
        base_ref: Option<&str>,
        allowed_tools: &[String],
    ) -> Result<hkask_ipc_wire::inference_ipc::WorktreeThreadInfo, InferenceError> {
        let method = InferenceMethod::CreateWorktreeThread;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            tool_allowlist: Some(allowed_tools.to_vec()),
            worktree_prompt: Some(prompt.to_string()),
            worktree_title: Some(title.to_string()),
            worktree_name: worktree_name.map(str::to_string),
            worktree_base_ref: base_ref.map(str::to_string),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::WorktreeThread { thread } => Ok(thread),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign one kind 1 Nostr note with optional NIP-92
    /// `imeta` attachments, optional NIP-10 quote target (`q` + `p` tags),
    /// optional NIP-13 PoW difficulty (`1..=24` bits), and optional decoupled
    /// hashtags (`t` tags).
    pub async fn sign_nostr_note_with_options(
        &self,
        content: &str,
        created_at: u64,
        relays: &[String],
        imeta: &[hkask_ipc_wire::nostr_wire::NostrMediaAttachment],
        quote: Option<&hkask_ipc_wire::nostr_wire::NostrQuoteWire>,
        pow_bits: Option<u8>,
        hashtags: &[String],
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrNote;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_content: Some(content.to_string()),
            nostr_created_at: Some(created_at),
            nostr_relays: Some(relays.to_vec()),
            nostr_imeta: imeta.to_vec(),
            nostr_quote: quote.cloned(),
            nostr_pow_bits: pow_bits,
            nostr_hashtags: hashtags.to_vec(),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a short-lived BUD-11 `kind: 24242` Blossom
    /// upload authorization token before any media bytes leave the machine.
    pub async fn sign_blossom_upload(
        &self,
        created_at: u64,
        expiration: u64,
        server_domains: &[String],
        server_urls: &[String],
        blobs: &[hkask_ipc_wire::nostr_wire::BlossomBlobSummary],
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignBlossomUpload;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_created_at: Some(created_at),
            nostr_relays: Some(server_urls.to_vec()),
            blossom_expiration: Some(expiration),
            blossom_server_domains: server_domains.to_vec(),
            blossom_blobs: blobs.to_vec(),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Request mandatory native GPUI spend approval, cap validation, and budget
    /// reservation for one bounded payment intent (D110).
    pub async fn wallet_spend_approve(
        &self,
        request: hkask_ipc_wire::wallet_wire::WalletSpendRequestWire,
    ) -> Result<hkask_ipc_wire::wallet_wire::WalletSpendApprovalWire, InferenceError> {
        let method = InferenceMethod::WalletSpendApprove;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            wallet_spend_request: Some(request),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::WalletSpendApproved { approval } => Ok(approval),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Execute a non-spending editor-side NIP-47 NWC query (`get_balance`,
    /// `make_invoice`, `lookup_invoice`) so `wallet_nwc_uri` never leaves the
    /// editor keychain (D110 Phase 3).
    pub async fn wallet_nwc_query(
        &self,
        operation: hkask_ipc_wire::wallet_wire::WalletNwcOperationWire,
    ) -> Result<hkask_ipc_wire::wallet_wire::WalletNwcResultWire, InferenceError> {
        let method = InferenceMethod::WalletNwcQuery;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            wallet_nwc_query: Some(operation),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::WalletNwcResult { result } => Ok(result),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Execute one wallet tool against the editor-hosted wallet engine (D110).
    /// The child sends only the typed tool name and JSON arguments; the seed
    /// and SQLCipher passphrase never leave the editor.
    pub async fn wallet_tool_call(
        &self,
        tool_name: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::WalletToolCall;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            wallet_tool_name: Some(tool_name.to_string()),
            wallet_tool_args: Some(arguments),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::WalletToolResult { result } => Ok(result),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-57 `kind: 9734` zap request (D110 Phase 4).
    /// Gated by `host/sign_nostr_zap`; never bypassed by `autopublish`.
    pub async fn sign_nostr_zap_request(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrZapRequestWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrZapRequest;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_zap_request: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-61 `kind: 9321` nutzap event (D110 Phase 4).
    /// Gated by `host/sign_nostr_zap`; never bypassed by `autopublish`.
    pub async fn sign_nostr_nutzap(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrNutzapWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrNutzap;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_nutzap: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-25 `kind: 7` reaction (<https://nostr-nips.com/nip-25>).
    /// Gated by `host/sign_nostr_note`.
    pub async fn sign_nostr_reaction(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrReactionWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrReaction;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_reaction: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-09 `kind: 5` event deletion request.
    /// Gated by `host/sign_nostr_note` and always requires native confirmation.
    pub async fn sign_nostr_deletion(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrDeletionWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrDeletion;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_deletion: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-18 repost (`kind: 6` or `kind: 16`).
    /// Gated by `host/sign_nostr_note`.
    pub async fn sign_nostr_repost(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrRepostWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrRepost;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_repost: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-02 `kind: 3` follow list.
    /// Gated by `host/sign_nostr_note` and always requires native confirmation.
    pub async fn sign_nostr_follows(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrFollowsWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrFollows;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_follows: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-23 `kind: 30023` long-form Markdown article.
    /// Gated by `host/sign_nostr_note` and always requires native confirmation.
    pub async fn sign_nostr_article(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrArticleWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrArticle;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_article: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    pub async fn sign_nostr_profile(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrProfileWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrProfile;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_profile: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    pub async fn sign_nostr_highlight(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrHighlightWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrHighlight;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_highlight: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    pub async fn sign_nostr_git_nip34(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrGitNip34Wire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrGitNip34;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_git_nip34: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    pub async fn sign_nostr_kanban(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrKanbanNip100Wire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrKanban;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_kanban: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    pub async fn sign_nostr_won(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrWonWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrWon;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_won: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-51 `kind: 10000` (mute) or `kind: 10003` (bookmark) list.
    /// Gated by `host/sign_nostr_note` and always requires native confirmation.
    pub async fn sign_nostr_list(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrListWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrList;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_list: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }

    /// Ask the editor to sign a NIP-10 (`kind: 1`) or NIP-22 (`kind: 1111`) reply/comment.
    /// Gated by `host/sign_nostr_note`.
    pub async fn sign_nostr_reply(
        &self,
        payload: hkask_ipc_wire::nostr_wire::NostrReplyWire,
    ) -> Result<serde_json::Value, InferenceError> {
        let method = InferenceMethod::SignNostrReply;
        let params = InferenceParams {
            tool_grant: std::env::var(hkask_ipc_wire::inference_ipc::TOOL_GRANT_ENV).ok(),
            nostr_reply: Some(payload),
            ..Default::default()
        };
        let response = self.ipc_roundtrip(&method, params).await?;
        match response.outcome {
            InferenceOutcome::NostrSignedEvent { event } => Ok(event),
            other => Err(unexpected_outcome_error(&method, other)),
        }
    }
}

impl InferencePort for InferenceIpcClient {
    fn generate(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        // No override — the same construction `generate_with_model` runs with
        // `model_override: None` (the params default this body used to rely on).
        self.generate_with_model(prompt, parameters, None, tools)
    }

    fn generate_with_model(
        &self,
        prompt: &str,
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let params = InferenceParams {
            prompt: Some(prompt.to_string()),
            parameters: parameters.clone(),
            model_override: model_override.map(|s| s.to_string()),
            tools: tools.map(|t| t.to_vec()),
            ..Default::default()
        };
        let this = self;
        async move { this.call(InferenceMethod::GenerateWithModel, params).await }.boxed()
    }

    fn generate_with_messages(
        &self,
        messages: &[ChatMessage],
        parameters: &LLMParameters,
        model_override: Option<&str>,
        tools: Option<&[ChatToolDefinition]>,
    ) -> hkask_types::InferenceFuture<'_> {
        let params = InferenceParams {
            messages: Some(messages.to_vec()),
            parameters: parameters.clone(),
            model_override: model_override.map(|s| s.to_string()),
            tools: tools.map(|t| t.to_vec()),
            ..Default::default()
        };
        let this = self;
        async move {
            this.call(InferenceMethod::GenerateWithMessages, params)
                .await
        }
        .boxed()
    }

    fn generate_vision(
        &self,
        prompt: &str,
        images: &[String],
        parameters: &LLMParameters,
        model_override: Option<&str>,
    ) -> hkask_types::InferenceFuture<'_> {
        let params = InferenceParams {
            prompt: Some(prompt.to_string()),
            images: Some(images.to_vec()),
            parameters: parameters.clone(),
            model_override: model_override.map(|s| s.to_string()),
            ..Default::default()
        };
        let this = self;
        async move { this.call(InferenceMethod::GenerateVision, params).await }.boxed()
    }

    fn embed<'a>(&'a self, model: &str, texts: &[String]) -> hkask_types::EmbedFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        let this = self;
        async move { this.embed_with_identity(&model, &texts).await }.boxed()
    }

    fn embed_with_identity<'a>(
        &'a self,
        model: &str,
        texts: &[String],
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        async move { self.call_embed(&model, &texts, None).await }.boxed()
    }

    fn embed_with_dimensions<'a>(
        &'a self,
        model: &str,
        texts: &[String],
        dimensions: Option<u32>,
    ) -> hkask_types::EmbedWithIdentityFuture<'a> {
        let model = model.to_string();
        let texts = texts.to_vec();
        async move { self.call_embed(&model, &texts, dimensions).await }.boxed()
    }

    fn rerank<'a>(
        &'a self,
        model: &str,
        query: &str,
        documents: &[String],
    ) -> hkask_types::RerankFuture<'a> {
        let model = model.to_string();
        let query = query.to_string();
        let documents = documents.to_vec();
        let this = self;
        async move { this.rerank_documents(&model, &query, &documents).await }.boxed()
    }

    fn decide<'a>(
        &'a self,
        model: &str,
        state: &str,
        questions: &[hkask_ipc_wire::inference_ipc::DecisionQuestion],
    ) -> hkask_types::DecisionFuture<'a> {
        let model = model.to_string();
        let state = state.to_string();
        let questions = questions.to_vec();
        let this = self;
        async move { this.decide_questions(&model, &state, &questions).await }.boxed()
    }

    fn list_models<'a>(&'a self) -> hkask_types::PortFuture<'a, Vec<hkask_types::ModelEntry>> {
        let this = self;
        Box::pin(async move {
            let entries = this.call_list_models().await.map_err(|e| {
                tracing::warn!(
                    target: "hkask.inference",
                    error = %e,
                    "IPC list_models failed — returning Err (not empty vec)"
                );
                InferenceError::Connection(format!("list_models IPC failed: {e}"))
            })?;
            Ok(entries
                .into_iter()
                .map(|e| {
                    let name = e.name.clone();
                    hkask_types::ModelEntry {
                        prefixed_name: name.clone(),
                        model: strip_provider_prefix(&name).to_string(),
                        supports_vision: e.supports_vision,
                    }
                })
                .collect())
        })
    }
}

impl hkask_types::WorktreeSpawnPort for InferenceIpcClient {
    fn create_worktree_thread<'a>(
        &'a self,
        prompt: &'a str,
        title: &'a str,
        worktree_name: Option<&'a str>,
        base_ref: Option<&'a str>,
        allowed_tools: &'a [String],
    ) -> hkask_types::PortFuture<'a, String> {
        Box::pin(async move {
            let info = self
                .create_worktree_thread(prompt, title, worktree_name, base_ref, allowed_tools)
                .await?;
            Ok(info.message)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    #[tokio::test]
    async fn ipc_transport_phase_deadline_expires() {
        let start = std::time::Instant::now();
        let result: std::io::Result<()> = transport_phase_timeout(
            std::future::pending(),
            std::time::Duration::from_millis(50),
            "test phase",
        )
        .await;
        let error = result.expect_err("a pending transport phase must time out");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "the deadline must fire promptly"
        );
    }

    #[tokio::test]
    async fn ipc_write_phase_times_out_on_a_stalled_socket() {
        let (mut client, _server) = tokio::net::UnixStream::pair().expect("socket pair");
        let payload = vec![b'x'; 8 * 1024 * 1024];
        let error = transport_phase_timeout(
            async {
                client.write_all(&payload).await?;
                client.flush().await
            },
            std::time::Duration::from_millis(50),
            "write",
        )
        .await
        .expect_err("a socket peer that never reads must hit the write deadline");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    }

    /// Test harness: binds a Unix listener, returns the socket path and a
    /// handle that accepts one connection and feeds it a canned response.
    ///
    /// The client opens a fresh connection per `ipc_roundtrip` call, so each
    /// test spawns a listener that accepts exactly one connection, writes the
    /// pre-buffered response, and closes.
    struct TestBridge {
        path: std::path::PathBuf,
        _dir: tempfile::TempDir,
    }

    impl TestBridge {
        /// Create a test bridge that accepts one connection and writes
        /// `response_bytes` to it.
        fn with_response(response_bytes: Vec<u8>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("test.sock");
            let listener = UnixListener::bind(&path).unwrap();
            tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream.write_all(&response_bytes).await.unwrap();
                // Keep the stream open until the client reads — don't drop
                // immediately. The client's `read_response_line` will get
                // the data before EOF.
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            });
            Self { path, _dir: dir }
        }

        /// Create a client connected to this bridge's socket.
        fn client(&self) -> InferenceIpcClient {
            InferenceIpcClient {
                socket_path: Arc::new(self.path.clone()),
                next_id: Arc::new(AtomicU64::new(1)),
            }
        }
    }

    /// Serialize a newline-terminated response line for the bridge end.
    fn response_line(outcome: InferenceOutcome, id: u64) -> String {
        let resp = InferenceResponse { id, outcome };
        serde_json::to_string(&resp).unwrap() + "\n"
    }

    /// expect: "The IPC caller receives typed server lifetime errors, not a transport timeout or automatic replay" [P1]
    #[tokio::test]
    async fn ipc_client_receives_server_timeout_before_closing() {
        for error in [
            InferenceError::Timeout("admission deadline".into()),
            InferenceError::Overloaded("not dispatched".into()),
        ] {
            let payload: hkask_ipc_wire::inference_ipc::InferenceErrorPayload = error.into();
            let expected = payload.code.clone();
            let directory = tempfile::tempdir().expect("tempdir");
            let path = directory.path().join("deadline.sock");
            let listener = UnixListener::bind(&path).expect("listener");
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.expect("accept");
                let mut request = String::new();
                BufReader::new(&mut stream)
                    .read_line(&mut request)
                    .await
                    .expect("request");
                let request: InferenceRequest = serde_json::from_str(&request).expect("JSON");
                // Short fixture deadline; production uses admission's configured timer.
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                stream
                    .write_all(
                        response_line(InferenceOutcome::Error { error: payload }, request.id)
                            .as_bytes(),
                    )
                    .await
                    .expect("response");
            });
            let client = InferenceIpcClient {
                socket_path: Arc::new(path),
                next_id: Arc::new(AtomicU64::new(1)),
            };
            let error = tokio::time::timeout(
                IPC_READ_TIMEOUT_GRACE,
                client.generate("hold", &LLMParameters::default(), None),
            )
            .await
            .expect("server precedes grace")
            .expect_err("server lifetime error");
            assert!(matches!(
                (&*expected, error),
                ("Timeout", InferenceError::Timeout(_))
                    | ("Overloaded", InferenceError::Overloaded(_))
            ));
            server.await.expect("server joined");
        }
    }

    #[test]
    fn ipc_read_timeout_honors_request_hint() {
        let base = std::time::Duration::from_secs(600);
        // No hint: the env-derived base is the deadline.
        assert_eq!(ipc_read_timeout_for(base, None), base);
        // Zero disables the server timeout; it is not a client deadline.
        assert_eq!(ipc_read_timeout_for(base, Some(0)), base);
        // A short hint must not shorten the base deadline.
        assert_eq!(ipc_read_timeout_for(base, Some(60)), base);
        // A long hint (the OCR 1200s budget) extends past the server's
        // hinted completion by the grace margin.
        assert_eq!(
            ipc_read_timeout_for(base, Some(1200)),
            std::time::Duration::from_secs(1200) + IPC_READ_TIMEOUT_GRACE
        );
    }

    #[test]
    fn strip_provider_prefix_strips_first_segment_only() {
        // The bug at the old inline `split('/').nth(1)`: this returned "z-ai".
        assert_eq!(
            strip_provider_prefix("OpenRouter/z-ai/glm-5.2"),
            "z-ai/glm-5.2"
        );
        assert_eq!(
            strip_provider_prefix("OpenRouter/qwen/qwen3-embedding-8b"),
            "qwen/qwen3-embedding-8b"
        );
        assert_eq!(strip_provider_prefix("no-slash"), "no-slash");
        assert_eq!(strip_provider_prefix("/leading-slash"), "leading-slash");
        assert_eq!(strip_provider_prefix("trailing-slash/"), "");
    }

    #[tokio::test]
    async fn embedding_ipc_preserves_requested_and_actual_model_identity() {
        for actual_model in [Some("provider/substituted".to_string()), None] {
            let bridge = TestBridge::with_response(
                response_line(
                    InferenceOutcome::Embeddings {
                        embeddings: vec![vec![1.0, 0.0]],
                        requested_model: "Provider/requested-alias".to_string(),
                        actual_model: actual_model.clone(),
                        usage: hkask_types::InferenceUsage::default(),
                    },
                    1,
                )
                .into_bytes(),
            );
            let batch = bridge
                .client()
                .call_embed(
                    "Provider/requested-alias",
                    &["source text".to_string()],
                    None,
                )
                .await
                .expect("IPC embedding succeeds");
            assert_eq!(batch.requested_model, "Provider/requested-alias");
            assert_eq!(batch.actual_model, actual_model);
            assert_eq!(batch.vectors, vec![vec![1.0, 0.0]]);
        }
    }

    #[tokio::test]
    async fn embedding_ipc_preserves_json_error_class() {
        let bridge = TestBridge::with_response(
            response_line(
                InferenceOutcome::Error {
                    error: hkask_ipc_wire::inference_ipc::InferenceErrorPayload {
                        code: "Json".into(),
                        message: "malformed embedding payload".into(),
                        status: None,
                    },
                },
                1,
            )
            .into_bytes(),
        );
        let error = bridge
            .client()
            .embed("provider/model", &["text".to_string()])
            .await
            .expect_err("embedding error");
        assert!(matches!(
            error,
            EmbeddingGenerationError::Json(message) if message == "malformed embedding payload"
        ));
    }

    /// The provider's original HTTP status must survive the IPC boundary:
    /// the server carries it in the payload's structured `status` field,
    /// and the client reconstructs `EmbeddingGenerationError::Api(status, _)`
    /// so retry policy stays status-accurate (a 401 is not retryable).
    #[tokio::test]
    async fn embedding_ipc_preserves_api_error_status() {
        let bridge = TestBridge::with_response(
            response_line(
                InferenceOutcome::Error {
                    error: hkask_ipc_wire::inference_ipc::InferenceErrorPayload {
                        code: "Api".into(),
                        message: "rate limited".into(),
                        status: Some(429),
                    },
                },
                1,
            )
            .into_bytes(),
        );
        let error = bridge
            .client()
            .embed("provider/model", &["text".to_string()])
            .await
            .expect_err("embedding error");
        assert!(
            matches!(
                &error,
                EmbeddingGenerationError::Api(status, message)
                    if *status == 429 && message == "rate limited"
            ),
            "the provider's original status must survive the IPC boundary: {error:?}"
        );
    }

    /// A configuration failure must survive the IPC boundary as
    /// `NotConfigured` — reconstructing it as `Connection` would classify a
    /// config gap as a transient, retryable outage, exactly what the
    /// variant's contract forbids.
    #[tokio::test]
    async fn embedding_ipc_preserves_not_configured_class() {
        let bridge = TestBridge::with_response(
            response_line(
                InferenceOutcome::Error {
                    error: hkask_ipc_wire::inference_ipc::InferenceErrorPayload {
                        code: "NotConfigured".into(),
                        message: "DEEPINFRA_API_KEY not set".into(),
                        status: None,
                    },
                },
                1,
            )
            .into_bytes(),
        );
        let error = bridge
            .client()
            .embed("provider/model", &["text".to_string()])
            .await
            .expect_err("embedding error");
        assert!(
            matches!(
                &error,
                EmbeddingGenerationError::NotConfigured(message)
                    if message == "DEEPINFRA_API_KEY not set"
            ),
            "a config failure must not degrade to Connection: {error:?}"
        );
    }

    #[test]
    fn unexpected_outcome_msg_names_method_and_variant() {
        let msg = unexpected_outcome_msg(&InferenceMethod::Generate, "Embeddings");
        assert!(
            msg.contains("Embeddings"),
            "msg should name the variant: {msg}"
        );
        assert!(
            msg.contains("Generate"),
            "msg should name the method: {msg}"
        );
    }

    #[tokio::test]
    async fn ipc_roundtrip_returns_validated_response() {
        let bridge = TestBridge::with_response(
            response_line(InferenceOutcome::ModelList { models: vec![] }, 1).into_bytes(),
        );
        let client = bridge.client();
        let response = client
            .ipc_roundtrip(&InferenceMethod::ListModels, InferenceParams::default())
            .await
            .expect("happy path returns the validated response");
        assert_eq!(response.id, 1);
        assert!(matches!(
            response.outcome,
            InferenceOutcome::ModelList { .. }
        ));
    }

    #[tokio::test]
    async fn ipc_roundtrip_returns_connection_error_on_dead_socket() {
        // A path that doesn't exist — connect will fail.
        let client = InferenceIpcClient {
            socket_path: Arc::new(std::path::PathBuf::from("/nonexistent/ipc/sock")),
            next_id: Arc::new(AtomicU64::new(1)),
        };
        let err = client
            .ipc_roundtrip(&InferenceMethod::Generate, InferenceParams::default())
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            IpcTransportError::Connection(ref m) if m.contains("IPC connect failed")
        ));
    }

    #[tokio::test]
    async fn ipc_roundtrip_returns_error_on_id_mismatch() {
        let bridge = TestBridge::with_response(
            response_line(
                InferenceOutcome::ModelList { models: vec![] },
                999, // wrong id — client expects 1
            )
            .into_bytes(),
        );
        let client = bridge.client();
        let err = client
            .ipc_roundtrip(&InferenceMethod::Generate, InferenceParams::default())
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            IpcTransportError::Connection(ref m) if m.contains("ID mismatch")
        ));
    }

    #[tokio::test]
    async fn ipc_roundtrip_returns_error_on_malformed_json() {
        let bridge = TestBridge::with_response(b"not valid json\n".to_vec());
        let client = bridge.client();
        let err = client
            .ipc_roundtrip(&InferenceMethod::Generate, InferenceParams::default())
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            IpcTransportError::Json(ref m) if m.contains("deserialize failed")
        ));
    }

    #[tokio::test]
    async fn call_rejects_unexpected_outcome() {
        let bridge = TestBridge::with_response(
            response_line(
                InferenceOutcome::Embeddings {
                    embeddings: vec![vec![0.0]],
                    requested_model: "fixture/requested".to_string(),
                    actual_model: Some("fixture/actual".to_string()),
                    usage: hkask_types::InferenceUsage::default(),
                },
                1,
            )
            .into_bytes(),
        );
        let client = bridge.client();
        // `call` with `Generate` expects `Result`; feed `Embeddings`.
        let err = client
            .call(InferenceMethod::Generate, InferenceParams::default())
            .await
            .unwrap_err();
        assert!(
            matches!(err, InferenceError::Connection(ref m) if m.contains("Embeddings") && m.contains("Generate")),
            "unexpected-outcome error should name both the variant and the method: {err:?}"
        );
    }

    /// The shared runtime-dir resolution table — the ONE resolver
    /// publication and discovery both use. XDG wins when non-empty; the
    /// per-UID fallback otherwise; `None` when neither resolves (never a
    /// hardcoded UID — a wrong-user path is worse than none).
    #[test]
    fn runtime_dir_resolution_table() {
        use super::{own_uid, runtime_dir_with};
        // XDG set and non-empty wins.
        assert_eq!(
            runtime_dir_with(Some("/tmp/xdg-runtime"), Some(1001)),
            Some("/tmp/xdg-runtime".to_string())
        );
        // Empty XDG is ignored — the per-UID fallback applies.
        assert_eq!(
            runtime_dir_with(Some(""), Some(1001)),
            Some("/run/user/1001".to_string())
        );
        // No XDG → per-UID, for ANY uid (the pre-fix publication hardcoded
        // 1000 — discovery silently failed for every other user).
        assert_eq!(
            runtime_dir_with(None, Some(1001)),
            Some("/run/user/1001".to_string())
        );
        assert_eq!(
            runtime_dir_with(None, Some(0)),
            Some("/run/user/0".to_string())
        );
        // Neither resolves → None, never a hardcoded path.
        assert_eq!(runtime_dir_with(None, None), None);
        // The live resolver agrees with the core for the current process.
        let live = super::runtime_dir();
        assert_eq!(
            live,
            runtime_dir_with(std::env::var("XDG_RUNTIME_DIR").ok().as_deref(), own_uid())
        );
    }
}
