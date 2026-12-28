//! `InferenceIpcServer` — the zed-side listener that serves inference requests
//! from MCP server child processes over a Unix socket.
//!
//! When zed launches an MCP server, it creates a Unix socket, starts this
//! server listening on it, and passes the socket path to the child process
//! via the `HKASK_INFERENCE_SOCKET` env var. The MCP server connects and
//! sends inference requests; this server dispatches them to zed's
//! `InferencePort` (which uses `LanguageModelRegistry` with guard,
//! and zed's configured API keys).
//!
//! ## Architecture
//!
//! ```text
//! zed process
//!   ├── InferenceIpcServer (Unix socket listener)
//!   │     └── dispatches to Arc<dyn InferencePort>
//!   │           └── LanguageModelInferencePort → zed's LanguageModelRegistry
//!   │
//!   └── spawns MCP server child process
//!         └── InferenceIpcClient (connects to the socket)
//!               └── implements InferencePort
//! ```
//!
//! ## Connection handling
//!
//! MCP children share the parent's listener and open a fresh connection per
//! request. EOF cancels pending local dispatch; pipelining is refused. Cancellation
//! cannot reverse work already accepted by a provider or tool, so no unknown-effect
//! request is automatically replayed.

use std::path::PathBuf;
use std::sync::Arc;

use hkask_ipc_wire::inference_ipc::{
    InferenceErrorPayload, InferenceMethod, InferenceOutcome, InferenceRequest, InferenceResponse,
    LINE_TOO_LONG, MAX_IPC_LINE_BYTES, ModelListEntry, WorktreeThreadInfo,
};
use hkask_types::process_global::ProcessGlobal;
use hkask_types::{InferenceError, InferencePort, InferenceResult};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::oneshot;

use crate::inference_embedding::LanguageModelEmbeddingPort;
use crate::nostr_signing::{NOSTR_SIGN_QUEUE_CAPACITY, NostrSignRequest};
use crate::wallet_approval::{
    WALLET_APPROVAL_QUEUE_CAPACITY, WalletApprovalRequest, WalletApprovalResponse,
};

/// A request to spawn a worktree-backed agent thread, sent from the tokio
/// dispatch task to the GPUI-side task via a channel (same pattern as
/// `ListModels`). The GPUI-side task calls the `WorktreeSpawner` and returns
/// the result via the oneshot reply channel.
pub(crate) struct WorktreeSpawnRequest {
    prompt: String,
    title: String,
    worktree_name: Option<String>,
    base_ref: Option<String>,
    grant: String,
    allowed_tools: Vec<String>,
    reply: oneshot::Sender<Result<WorktreeThreadInfo, InferenceErrorPayload>>,
}

const WORKTREE_QUEUE_CAPACITY: usize = 32;

/// Ceiling on concurrently served IPC connections. Each accepted connection
/// holds a task while it waits up to `IPC_REQUEST_READ_TIMEOUT` for a request,
/// so without a ceiling a looping or stalled same-user client could pin an
/// unbounded number of tasks. The socket is `0600` inside a `0700` per-user
/// directory, so this bounds blast radius rather than authenticating peers;
/// the refusal is logged so the ceiling stays visible.
const MAX_CONCURRENT_CONNECTIONS: usize = 64;
/// The GPUI side creates a worktree and thread; a wedged workspace must not
/// leave the child's request pending forever after its own IPC deadline.
const WORKTREE_REPLY_TIMEOUT: Duration = Duration::from_secs(300);
/// Bound non-interactive GPUI reply channels (credential lookup, list_models)
/// so a stalled UI loop cannot pin an IPC handler slot indefinitely.
const GPUI_REPLY_TIMEOUT: Duration = Duration::from_secs(30);
/// A connected child must send its request line within this window. Without
/// it, a same-UID peer can hold a server task open without dispatching work.
const IPC_REQUEST_READ_TIMEOUT: Duration = Duration::from_secs(30);
/// A peer that stops draining its socket must not hold a handler task open
/// after the response is ready.
const IPC_RESPONSE_WRITE_TIMEOUT: Duration = Duration::from_secs(30);
/// Accept errors are retried with capped exponential backoff instead of
/// terminating the only listener in the editor.
const ACCEPT_RETRY_INITIAL: Duration = Duration::from_millis(100);
const ACCEPT_RETRY_MAX: Duration = Duration::from_secs(5);

fn accept_retry_delay(failures: u32) -> Duration {
    let shift = failures.min(6);
    (ACCEPT_RETRY_INITIAL * (1u32 << shift)).min(ACCEPT_RETRY_MAX)
}

/// Accept one connection, retrying transient accept errors with capped
/// backoff. The outer listener loop calls this again after each admitted
/// connection, so a success resets the failure budget naturally.
async fn accept_one_with_retry<F, Fut>(
    mut accept: F,
    mut on_connection: impl FnMut(tokio::net::UnixStream),
) where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<tokio::net::UnixStream>>,
{
    let mut accept_failures = 0u32;
    loop {
        match accept().await {
            Ok(stream) => {
                on_connection(stream);
                return;
            }
            Err(error) => {
                accept_failures = accept_failures.saturating_add(1);
                let delay = accept_retry_delay(accept_failures);
                tracing::warn!(
                    target: "reg.inference",
                    %error,
                    consecutive_failures = accept_failures,
                    retry_in_ms = delay.as_millis(),
                    "Inference IPC accept failed — retrying"
                );
                tokio::time::sleep(delay).await;
            }
        }
    }
}

/// Take one connection permit, or `None` when the ceiling is reached. Split
/// out of the accept loop so the refusal decision is testable without opening
/// 64 real sockets.
fn try_take_connection_slot(
    slots: &std::sync::Arc<tokio::sync::Semaphore>,
) -> Option<tokio::sync::OwnedSemaphorePermit> {
    slots.clone().try_acquire_owned().ok()
}

async fn write_response_frame(
    writer: &mut tokio::net::unix::OwnedWriteHalf,
    response_json: &str,
    timeout: Duration,
) -> std::io::Result<()> {
    tokio::time::timeout(timeout, async {
        writer.write_all(response_json.as_bytes()).await?;
        writer.write_all(b"\n").await?;
        writer.flush().await?;
        Ok::<(), std::io::Error>(())
    })
    .await
    .map_err(|_| {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "Inference IPC response write timed out after {}s",
                timeout.as_secs()
            ),
        )
    })?
}

/// S1 Phase 1: read `kask.security.ifc_enabled` from merged settings.
/// Missing settings (tests, embedders) read as false — the flag-off path.
fn ifc_enabled_from_settings(cx: &gpui::App) -> bool {
    cx.try_global::<settings::SettingsStore>()
        .and_then(|store| {
            store
                .merged_settings()
                .kask
                .as_ref()?
                .security
                .as_ref()?
                .ifc_enabled
        })
        .unwrap_or(false)
}

/// S1 Phase 1: observe sensitive tools in a delegated child's grant
/// intersection. Child-originated requests are outside the operator's
/// direct authorship, so they carry the `untrusted_external` label at the
/// delegation boundary; the intersection itself is unchanged and the
/// child is never blocked here.
fn observe_ifc_child_tools(tools: &[String]) {
    if !hkask_types::ifc::ifc_enabled() {
        return;
    }
    for tool in tools {
        let Some(sink) = hkask_types::ifc::SensitiveSink::classify_tool_name(tool) else {
            continue;
        };
        if let Some(record) = hkask_types::ifc::IfcObserveRecord::for_decision(
            hkask_types::ifc::IfcEnforcementPoint::InferenceIpcGrant,
            "delegated-child",
            "grant-intersection",
            tool.clone(),
            sink,
            hkask_types::TrustLabel::UntrustedExternal,
            vec![hkask_types::ifc::TaintSource::delegated_child(tool.clone())],
        ) {
            hkask_types::ifc::record_observe(record);
        }
    }
}

impl WorktreeSpawnRequest {
    /// Recheck revocation and cancellation at the actual admission boundary.
    async fn execute<F, Fut>(self, spawn: F)
    where
        F: FnOnce(String, String, Option<String>, Option<String>, Vec<String>) -> Fut,
        Fut: std::future::Future<Output = Result<WorktreeThreadInfo, String>>,
    {
        if self.reply.is_closed() {
            return;
        }
        let result = match crate::delegation_grants::worktree_tools(
            Some(&self.grant),
            Some(&self.allowed_tools),
        ) {
            Some(tools) => {
                // S1 Phase 1: observe only; the intersection is unchanged.
                observe_ifc_child_tools(&tools);
                spawn(
                    self.prompt,
                    self.title,
                    self.worktree_name,
                    self.base_ref,
                    tools,
                )
                .await
                .map_err(|message| InferenceErrorPayload {
                    code: "WorktreeSpawn".into(),
                    message,
                    status: None,
                })
            }
            None => Err(InferenceErrorPayload {
                code: "Auth".into(),
                message: "Parent worktree grant was revoked before execution".into(),
                status: None,
            }),
        };
        if self.reply.send(result).is_err() {
            tracing::debug!(target: "reg.inference", "Worktree caller disconnected after admission; effects may have occurred");
        }
    }
}

/// A request to read a provider API key from zed's `CredentialsProvider`,
/// sent from the tokio dispatch task to the GPUI-side task via a channel
/// (same pattern as `ListModels`). The GPUI-side task reads the key from the
/// keychain and returns it via the oneshot reply channel.
///
/// `credential_url` is the keychain URL the API key is stored under — for
/// inference providers (openrouter, deepinfra), the provider's `api_url`
/// slot, resolved via `provider_by_credential_key` (one key, one location).
pub(crate) type BatchCredentialRequest = (
    String,                                  // credential_url
    oneshot::Sender<Result<String, String>>, // api_key or error
);

/// Spawns a worktree-backed agent thread. Implemented by `main.rs` using
/// `AgentPanelSiblingHost` (which `kask_bridge` can't depend on directly due to
/// a cyclic dependency via `auto_update` → `kask_bridge`). The impl holds a
/// `WeakEntity<AgentPanel>` + `AnyWindowHandle` (both `Send + Sync`) and calls
/// `SiblingThreadHost::create_sibling_thread` inside the GPUI task.
pub trait WorktreeSpawner: Send + Sync {
    /// Create a worktree-backed agent thread. Called from the GPUI-side task
    /// with `&mut AsyncApp`. Returns a `gpui::Task` that resolves to the
    /// thread info or an error message.
    fn spawn(
        &self,
        prompt: String,
        title: String,
        worktree_name: Option<String>,
        base_ref: Option<String>,
        allowed_tools: Vec<String>,
        cx: &mut gpui::AsyncApp,
    ) -> gpui::Task<Result<WorktreeThreadInfo, String>>;
}

/// Process-global worktree spawner. Set by `main.rs` when a workspace with an
/// `AgentPanel` opens; read by the GPUI-side IPC task at admission. When absent,
/// worktree spawn fails visibly; the caller must not start a fallback executor.
static WORKTREE_SPAWNER: ProcessGlobal<Arc<dyn WorktreeSpawner>> = ProcessGlobal::new();

/// Inject the global worktree spawner (composition root — `main.rs`). Called
/// when a workspace with an `AgentPanel` opens. Replaces any prior spawner
/// (e.g. when the user switches workspaces).
pub fn set_worktree_spawner(spawner: Option<Arc<dyn WorktreeSpawner>>) {
    WORKTREE_SPAWNER.set(spawner);
}

/// Read the global worktree spawner. Returns `None` when no workspace with an
/// `AgentPanel` is open. Called only by the GPUI-side IPC task in this crate
/// (`InferenceIpcServer::start`'s worktree spawn task); not re-exported.
pub(crate) fn shared_worktree_spawner() -> Option<Arc<dyn WorktreeSpawner>> {
    WORKTREE_SPAWNER.get()
}

/// The zed-side inference IPC server.
///
/// Listens on a Unix socket and dispatches inference requests to the
/// provided `InferencePort`. Each connection is handled in its own task.
///
/// # Socket cleanup
///
/// The socket file is intentionally leaked: `start` spawns a detached tokio
/// task that owns the `UnixListener`, and the GPUI-side channel tasks
/// (list_models, worktree_spawn, provider_credential) are **detached** in
/// `start` so they run for the process lifetime. This is load-bearing: a
/// GPUI `Task` is cancelled immediately when its handle is dropped (unlike a
/// tokio `JoinHandle`, whose drop detaches) — storing the handles in this
/// struct made the tasks' lifetime depend on the caller keeping the
/// `InferenceIpcServer` value alive, and every caller binds it as a
/// closure-local that drops at the end of startup, silently cancelling the
/// credential/list_models/worktree channels while the detached listener kept
/// serving (rerank then fails with "GPUI-side credential task dropped").
/// There is no `Drop` impl because it could never run — Rust does not drop
/// detached async tasks or process-global statics on process exit. The
/// socket lives in a per-user private tmpdir (pid + nonce, 0600 file inside
/// a 0700 dir, see `generate_socket_path` / `inference_socket_dir`), so the
/// OS reaps it on reboot or tmpdir cleanup. Adding a `Drop` impl that calls
/// `std::fs::remove_file` would be dead code and silently swallow the io
/// result (the `let _ =` trap).
pub struct InferenceIpcServer {
    /// The socket path — passed to MCP server child processes via env var.
    socket_path: PathBuf,
    /// The background listener task. Dropping a tokio `JoinHandle` detaches
    /// the task, so this field is decorative — kept for symmetry with the
    /// detached GPUI tasks above.
    _task: tokio::task::JoinHandle<()>,
}

/// A connection-side reader that hands out one capped line at a time.
struct CappedReader<R> {
    inner: BufReader<R>,
}

impl<R: tokio::io::AsyncRead + Unpin> CappedReader<R> {
    fn new(reader: R) -> Self {
        Self {
            inner: BufReader::new(reader),
        }
    }

    /// Read one newline-delimited message, capped at `MAX_IPC_LINE_BYTES`.
    ///
    /// Returns `Ok(None)` on clean EOF before any bytes. An oversized line
    /// is an error; the connection is unusable afterward because the
    /// buffered remainder cannot be re-synchronized to a message boundary.
    async fn read_line(&mut self) -> Result<Option<String>, std::io::Error> {
        let mut line = String::new();
        // Read at most cap+1 bytes so a line of exactly cap bytes followed by
        // a newline is accepted, but anything longer is detected.
        let mut capped = (&mut self.inner).take(MAX_IPC_LINE_BYTES + 1);
        let bytes_read = capped.read_line(&mut line).await?;
        if bytes_read == 0 {
            return Ok(None);
        }
        if !line.ends_with('\n') {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                LINE_TOO_LONG,
            ));
        }
        line.pop();
        Ok(Some(line))
    }
}

/// The directory inference IPC sockets live in. Private to the current user
/// (mode 0700) so other local users cannot reach the socket — the socket
/// drives LLM calls billed to the operator's API keys.
pub(crate) fn inference_socket_dir() -> Result<PathBuf, std::io::Error> {
    let dir = match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(runtime_dir) if !runtime_dir.is_empty() => PathBuf::from(runtime_dir).join("kask"),
        _ => {
            let uid = own_uid();
            std::env::temp_dir().join(format!("kask-inference-{uid}"))
        }
    };

    ensure_private_dir(&dir)?;
    Ok(dir)
}

/// Our real uid without `unsafe`/`libc` (both forbidden in hkask crates).
/// std exposes uid only through `MetadataExt` on files, so on Linux we read
/// the owner of `/proc/self`. Elsewhere there is no std-only source; the
/// fallback directory name uses 0, which is still per-user-private because
/// the directory is created mode 0700.
#[cfg(target_os = "linux")]
fn own_uid() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self")
        .map(|metadata| metadata.uid())
        .unwrap_or(0)
}

#[cfg(not(target_os = "linux"))]
fn own_uid() -> u32 {
    0
}

/// Create `dir` (and parents) with mode 0700, or tighten an existing dir to
/// 0700. Fails rather than proceeding with a world-accessible directory.
fn ensure_private_dir(dir: &std::path::Path) -> Result<(), std::io::Error> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(dir).or_else(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            Ok(())
        } else {
            Err(e)
        }
    })?;

    let current = std::fs::metadata(dir)?.permissions().mode() & 0o777;
    if current != 0o700 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| {
            std::io::Error::other(format!(
                "inference socket dir {} exists with mode {current:o} and chmod to 0700 failed: {e}",
                dir.display()
            ))
        })?;
    }
    Ok(())
}

/// Verify the connecting peer is the same unix user as this process.
///
/// On Linux, `SO_PEERCRED` (via tokio's safe `peer_cred()`) gives the peer
/// uid; a mismatch is logged and rejected. On other unix platforms tokio has
/// no safe peer-credential API, so we warn and rely on the 0700 directory +
/// 0600 socket file as the access-control boundary.
#[cfg(target_os = "linux")]
fn peer_is_owner(stream: &tokio::net::UnixStream) -> bool {
    match stream.peer_cred() {
        Ok(cred) if cred.uid() == own_uid() => true,
        Ok(cred) => {
            tracing::warn!(
                target: "reg.inference",
                peer_uid = cred.uid(),
                "Inference IPC rejected connection from different uid"
            );
            false
        }
        Err(e) => {
            tracing::warn!(
                target: "reg.inference",
                error = %e,
                "Inference IPC peer_cred failed — rejecting connection"
            );
            false
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn peer_is_owner(_stream: &tokio::net::UnixStream) -> bool {
    // Warn once, not per connection — an accept loop would otherwise emit a
    // warn storm for a platform property that never changes at runtime.
    static WARN_ONCE: std::sync::Once = std::sync::Once::new();
    WARN_ONCE.call_once(|| {
        tracing::warn!(
            target: "reg.inference",
            "Inference IPC peer-credential check unavailable on this platform — relying on filesystem permissions"
        );
    });
    true
}

impl InferenceIpcServer {
    /// Start listening on a new Unix socket.
    ///
    /// The socket path is pid-keyed and stable for the process lifetime
    /// (see the struct doc: the socket is intentionally leaked — there is
    /// no `Drop` cleanup, and the path carries no per-instance nonce).
    ///
    /// `inference_port` is the port to dispatch chat requests to (typically
    /// the `LanguageModelInferencePort` backed by zed's `LanguageModelRegistry`).
    /// `embedding_port` is the port to dispatch embedding requests to (the
    /// `LanguageModelEmbeddingPort`). When `None`, `embed` requests return an
    /// error.
    /// Media generation (image, video, speech, transcription) never crosses
    /// this bridge — it is child-local in each MCP server process.
    pub fn start(
        inference_port: Arc<dyn InferencePort>,
        embedding_port: Option<LanguageModelEmbeddingPort>,
        cx: &gpui::App,
    ) -> Result<Self, std::io::Error> {
        // S1 Phase 1: mirror `kask.security.ifc_enabled` for the IPC/MCP
        // boundary. The agent refreshes it at every turn start, so a
        // settings change takes effect on the next turn.
        hkask_types::ifc::set_ifc_enabled(ifc_enabled_from_settings(cx));

        // Generate a unique socket path inside a per-user private directory
        // so other local users cannot connect and spend the operator's API
        // quota.
        let socket_path = generate_socket_path()?;

        // Bind the listener on the tokio runtime (via gpui_tokio, not GPUI's
        // background executor — UnixListener::bind and accept require a tokio
        // reactor, and GPUI's executor is not tokio).
        let tokio_handle = gpui_tokio::Tokio::handle(cx);

        // Use a oneshot channel to get the bind result synchronously.
        let (tx, rx) = std::sync::mpsc::channel();
        let socket_path_for_bind = socket_path.clone();
        tokio_handle.spawn(async move {
            // Remove any stale socket file. A failure here (file doesn't
            // exist, permission denied) is expected on first launch — log
            // rather than silently discarding so a persistent permission
            // issue is visible.
            if let Err(e) = std::fs::remove_file(&socket_path_for_bind) {
                tracing::debug!(
                    target: "hkask.inference.ipc",
                    error = %e,
                    path = %socket_path_for_bind.display(),
                    "Stale socket removal (expected on first launch)"
                );
            }
            let result = UnixListener::bind(&socket_path_for_bind);
            let _ = tx.send(result);
        });

        let listener = rx
            .recv()
            .map_err(|e| std::io::Error::other(format!("IPC socket bind channel failed: {e}")))?
            .map_err(|e| {
                std::io::Error::other(format!("Failed to bind inference IPC socket: {e}"))
            })?;

        // Belt-and-braces: the parent dir is 0700, but also pin the socket
        // itself to owner-only in case the dir mode is ever relaxed.
        std::fs::set_permissions(
            &socket_path,
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o600),
        )
        .map_err(|e| {
            std::io::Error::other(format!(
                "Failed to set 0600 on inference IPC socket {}: {e}",
                socket_path.display()
            ))
        })?;

        // The serving backend lives behind a swappable slot
        // so the model-resolved re-wire replaces the ports in place
        // (`swap_inference_ipc_ports`) instead of starting a second server
        // at a new socket path. The per-instance path made the no-op→real
        // transition an env CHANGE — restart-by-design — killing and
        // respawning every MCP child launched against the no-op server
        // (measured 2026-10-02: 30 restart events, portfolio 4× in 13 s,
        // ~2.5 min to fleet stability).
        let backend_slot = Arc::new(IpcBackendSlot::new(IpcBackend {
            inference: inference_port,
            embedding: embedding_port,
        }));
        {
            let mut guard = match IPC_BACKEND_SLOT.lock() {
                Ok(guard) => guard,
                Err(poisoned) => {
                    tracing::warn!(
                        target: "hkask.inference.ipc",
                        "IPC_BACKEND_SLOT mutex poisoned — recovering via into_inner"
                    );
                    poisoned.into_inner()
                }
            };
            if guard.is_some() {
                tracing::warn!(
                    target: "hkask.inference.ipc",
                    "a second InferenceIpcServer::start is replacing the running server's \
                     backend slot — one server per process is the design (P7h); the previous \
                     socket is orphaned"
                );
            }
            *guard = Some(backend_slot.clone());
        }

        // Spawn a GPUI-side task for ListModels requests. `AsyncApp` is not
        // `Send`, so we can't pass it into tokio::spawn. Instead, this task
        // holds the `AsyncApp` and responds to channel requests — the same
        // pattern as `LanguageModelEmbeddingPort`.
        let (list_models_tx, mut list_models_rx) = tokio::sync::mpsc::unbounded_channel::<(
            tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,
        )>();
        // Detached: the task must outlive the `InferenceIpcServer` value —
        // a GPUI `Task` is cancelled on handle drop (see the struct doc).
        cx.spawn(async move |cx| {
            while let Some(reply) = list_models_rx.recv().await {
                let result = cx.update(|cx| {
                    let registry = language_model::LanguageModelRegistry::read_global(cx);
                    registry
                        .providers()
                        .into_iter()
                        .flat_map(|provider| {
                            let provider_id = provider.id().0;
                            provider.provided_models(cx).into_iter().map(move |model| {
                                ModelListEntry {
                                    name: format!("{}/{}", provider_id, model.name.0),
                                    provider: provider_id.to_string(),
                                    supports_vision: model.supports_images(),
                                }
                            })
                        })
                        .collect::<Vec<_>>()
                });
                let _ = reply.0.send(result);
            }
        })
        .detach();

        let list_models_tx = Arc::new(list_models_tx);

        // Worktree spawn channel — same pattern as `list_models_tx`. The
        // GPUI-side task holds `AsyncApp` and responds to channel requests;
        // the tokio-side dispatch sends requests via the channel. The GPUI
        // task looks up the active workspace's `AgentPanel` on each request
        // (the panel may not exist when the server starts, e.g. before the
        // user opens a project).
        let (worktree_spawn_tx, mut worktree_spawn_rx) =
            tokio::sync::mpsc::channel::<WorktreeSpawnRequest>(WORKTREE_QUEUE_CAPACITY);
        // Detached: see the list_models task above.
        cx.spawn(async move |cx| {
            while let Some(request) = worktree_spawn_rx.recv().await {
                // S1 Phase 1: refresh the enable mirror from settings at
                // the GPUI boundary (the tokio dispatch side has no cx).
                let ifc_enabled = cx.update(|cx| ifc_enabled_from_settings(cx));
                hkask_types::ifc::set_ifc_enabled(ifc_enabled);
                request
                    .execute(|prompt, title, name, base_ref, tools| {
                        match shared_worktree_spawner() {
                            Some(spawner) => {
                                spawner.spawn(prompt, title, name, base_ref, tools, cx)
                            }
                            None => gpui::Task::ready(Err(
                                "worktree spawner not configured (no active workspace)".into(),
                            )),
                        }
                    })
                    .await;
            }
        })
        .detach();

        let worktree_spawn_tx = Arc::new(worktree_spawn_tx);

        // Nostr sign channel (D106) — the worktree pattern. The GPUI-side task
        // reads the autopublish setting, asks the operator when it is off,
        // and signs with the keychain-held key. The key stays on this side.
        let (nostr_sign_tx, mut nostr_sign_rx) =
            tokio::sync::mpsc::channel::<NostrSignRequest>(NOSTR_SIGN_QUEUE_CAPACITY);
        // Detached: see the list_models task above.
        cx.spawn(async move |cx| {
            while let Some(request) = nostr_sign_rx.recv().await {
                crate::nostr_signing::handle(request, cx).await;
            }
        })
        .detach();
        let nostr_sign_tx = Arc::new(nostr_sign_tx);

        // Wallet approval & DB unlock channel (D110) — mirrors `nostr_sign_tx`
        // with mandatory native GPUI spend confirmation and zero autopublish bypass.
        let (wallet_approval_tx, mut wallet_approval_rx) =
            tokio::sync::mpsc::channel::<WalletApprovalRequest>(WALLET_APPROVAL_QUEUE_CAPACITY);
        cx.spawn(async move |cx| {
            while let Some(request) = wallet_approval_rx.recv().await {
                crate::wallet_approval::handle(request, cx).await;
            }
        })
        .detach();
        let wallet_approval_tx = Arc::new(wallet_approval_tx);

        // Editor-hosted wallet runtime — the child is a thin proxy, so this
        // task owns the engine, proof store, seed, and DB passphrase.
        let (wallet_tool_tx, mut wallet_tool_rx) = crate::wallet_runtime::wallet_tool_channel();
        let mut wallet_runtime =
            crate::wallet_runtime::WalletRuntime::new(wallet_approval_tx.as_ref().clone());
        cx.spawn(async move |cx| {
            while let Some(request) = wallet_tool_rx.recv().await {
                wallet_runtime.handle(request, cx).await;
            }
        })
        .detach();
        crate::wallet_runtime::set_wallet_tool_sender(wallet_tool_tx);

        // Batch credential channel — same pattern as `list_models_tx`. The
        // GPUI-side task reads API keys from zed's `CredentialsProvider`
        // keychain and returns them via the oneshot reply channel. The tokio-
        // side dispatch uses this to get the provider API key for batch
        // inference calls — the key never leaves the zed process.
        let (provider_credential_tx, mut provider_credential_rx) =
            tokio::sync::mpsc::unbounded_channel::<BatchCredentialRequest>();
        // Detached: see the list_models task above. This is the channel the
        // rerank dispatch reads the OpenRouter key through — if this task
        // dies, every deep-strategy rerank fails with "GPUI-side credential
        // task dropped".
        cx.spawn(async move |cx| {
            while let Some((credential_url, reply)) = provider_credential_rx.recv().await {
                let credentials_provider = cx.update(|cx| zed_credentials_provider::global(cx));
                let result = credentials_provider
                    .read_credentials(&credential_url, cx)
                    .await;
                match result {
                    Ok(Some((_username, password_bytes))) => {
                        let password_bytes = zeroize::Zeroizing::new(password_bytes);
                        match std::str::from_utf8(&password_bytes) {
                            Ok(password) => {
                                let _ = reply.send(Ok(password.to_owned()));
                            }
                            Err(_) => {
                                let _ = reply.send(Err(format!(
                                    "credential '{credential_url}' contains invalid UTF-8 bytes"
                                )));
                            }
                        }
                    }
                    Ok(None) => {
                        let _ = reply.send(Err(format!(
                            "credential '{credential_url}' not found in keychain"
                        )));
                    }
                    Err(e) => {
                        let _ = reply.send(Err(format!(
                            "failed to read credential '{credential_url}': {e}"
                        )));
                    }
                }
            }
        })
        .detach();
        let provider_credential_tx = Arc::new(provider_credential_tx);

        let task = tokio_handle.spawn(async move {
            let listener = std::sync::Arc::new(listener);
            let connection_slots =
                std::sync::Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
            loop {
                let accept_listener = std::sync::Arc::clone(&listener);
                accept_one_with_retry(
                    || {
                        let listener = std::sync::Arc::clone(&accept_listener);
                        async move { listener.accept().await.map(|(stream, _address)| stream) }
                    },
                    |stream| {
                        let Some(permit) = try_take_connection_slot(&connection_slots) else {
                            tracing::warn!(
                                target: "reg.inference",
                                limit = MAX_CONCURRENT_CONNECTIONS,
                                "Inference IPC connection ceiling reached — refusing connection"
                            );
                            return;
                        };
                        let backend_slot = backend_slot.clone();
                        let list_models_tx = list_models_tx.clone();
                        let worktree_spawn_tx = worktree_spawn_tx.clone();
                        let provider_credential_tx = provider_credential_tx.clone();
                        let nostr_sign_tx = nostr_sign_tx.clone();
                        let wallet_approval_tx = wallet_approval_tx.clone();
                        tokio::spawn(async move {
                            let _connection_permit = permit;
                            handle_connection(
                                stream,
                                backend_slot,
                                list_models_tx,
                                Some(worktree_spawn_tx),
                                provider_credential_tx,
                                Some(nostr_sign_tx),
                                Some(wallet_approval_tx),
                            )
                            .await;
                        });
                    },
                )
                .await;
            }
        });

        Ok(Self {
            socket_path,
            _task: task,
        })
    }

    /// The socket path — pass this to MCP server child processes via the
    /// `HKASK_INFERENCE_SOCKET` env var.
    pub fn socket_path(&self) -> &std::path::Path {
        &self.socket_path
    }
}

/// The per-request dispatch targets of the running inference IPC server.
/// Held behind [`IpcBackendSlot`] so the model-resolved re-wire replaces
/// them in place — the socket path (and therefore every MCP child's
/// `HKASK_INFERENCE_SOCKET` env) never changes across the no-op→real
/// transition (P7h).
#[derive(Clone)]
pub(crate) struct IpcBackend {
    pub(crate) inference: Arc<dyn InferencePort>,
    pub(crate) embedding: Option<LanguageModelEmbeddingPort>,
}

/// The swappable backend holder shared by the accept loop and the
/// model-resolved re-wire.
pub(crate) struct IpcBackendSlot {
    backend: std::sync::RwLock<IpcBackend>,
}

impl IpcBackendSlot {
    pub(crate) fn new(backend: IpcBackend) -> Self {
        Self {
            backend: std::sync::RwLock::new(backend),
        }
    }

    /// Replace the serving backend. In-flight requests complete on the
    /// backend they started with; each connection reads the backend per
    /// request, so subsequent requests dispatch to the new one.
    pub(crate) fn swap(
        &self,
        inference: Arc<dyn InferencePort>,
        embedding: Option<LanguageModelEmbeddingPort>,
    ) {
        let mut guard = match self.backend.write() {
            Ok(guard) => guard,
            Err(poisoned) => {
                tracing::warn!(
                    target: "hkask.inference.ipc",
                    "IpcBackendSlot lock poisoned — recovering via into_inner"
                );
                poisoned.into_inner()
            }
        };
        *guard = IpcBackend {
            inference,
            embedding,
        };
    }

    /// A snapshot of the current backend. Cheap: three `Arc`/`Option`
    /// clones.
    pub(crate) fn current(&self) -> IpcBackend {
        match self.backend.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => {
                tracing::warn!(
                    target: "hkask.inference.ipc",
                    "IpcBackendSlot lock poisoned — recovering via into_inner"
                );
                poisoned.into_inner().clone()
            }
        }
    }
}

/// The running server's swappable backend — populated by the first
/// [`InferenceIpcServer::start`] in the process. The model-resolved re-wire
/// reaches the running server through this slot instead of starting a second
/// server (P7h).
static IPC_BACKEND_SLOT: std::sync::Mutex<Option<Arc<IpcBackendSlot>>> =
    std::sync::Mutex::new(None);

/// Process-global local private embedding port (D100 item 3). Populated by
/// `main.rs` when `kask.private_inference.embedding_model` wires a local
/// `ollama` port so MCP child processes routing private-provenance embedding
/// calls over IPC (`ollama/<model>`) reach the local port while public calls
/// continue using the bound cloud `embedding` port. Left empty when private
/// embedding is disabled/unwired so unwired provider overrides still fail
/// closed (`ipc_embedding_provider_mismatch_is_invalid_request`).
static IPC_PRIVATE_EMBEDDING_PORT: ProcessGlobal<LanguageModelEmbeddingPort> = ProcessGlobal::new();

/// Register (or clear) the local private embedding port for IPC `Embed`
/// requests whose model names the wired private provider (`ollama`).
pub fn set_ipc_private_embedding_port(port: Option<LanguageModelEmbeddingPort>) {
    IPC_PRIVATE_EMBEDDING_PORT.set(port);
}

#[cfg(test)]
thread_local! {
    static SCOPED_IPC_PRIVATE_EMBEDDING_PORT: std::cell::RefCell<
        Option<LanguageModelEmbeddingPort>,
    > = const { std::cell::RefCell::new(None) };
}

fn active_ipc_private_embedding_port() -> Option<LanguageModelEmbeddingPort> {
    #[cfg(test)]
    {
        let scoped = SCOPED_IPC_PRIVATE_EMBEDDING_PORT.with(|slot| slot.borrow().clone());
        if scoped.is_some() {
            return scoped;
        }
    }
    IPC_PRIVATE_EMBEDDING_PORT.get()
}

/// Swap the serving ports of the running inference IPC server — the
/// model-resolved re-wire path (`wire_kask_inference_stack` in zed's
/// `main.rs`). The socket path is unchanged, so no MCP child's env changes
/// and the env-diff restart logic in `sync_kask_mcp_runtime_servers`
/// restarts nothing: the no-op→real transition is a port swap behind one
/// stable socket, not a server replacement (P7h — the per-instance socket
/// path made this transition an env CHANGE; measured 2026-10-02: 30 restart
/// events, portfolio 4× in 13 s, ~2.5 min to fleet stability).
///
/// Returns `false` when no server is running (the no-op start failed, or
/// the model was already configured at deferred-task time so no no-op
/// server was started) — the caller falls back to
/// [`InferenceIpcServer::start`].
pub fn swap_inference_ipc_ports(
    inference_port: Arc<dyn InferencePort>,
    embedding_port: Option<LanguageModelEmbeddingPort>,
) -> bool {
    let guard = match IPC_BACKEND_SLOT.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!(
                target: "hkask.inference.ipc",
                "IPC_BACKEND_SLOT mutex poisoned — recovering via into_inner"
            );
            poisoned.into_inner()
        }
    };
    match guard.as_ref() {
        Some(slot) => {
            slot.swap(inference_port, embedding_port);
            true
        }
        None => false,
    }
}

/// Generate the inference IPC socket path — STABLE for the process
/// lifetime (pid-keyed, no per-instance nonce). The no-op→real port
/// transition swaps the serving backend behind this one socket (see
/// [`IpcBackendSlot`]), so `HKASK_INFERENCE_SOCKET` never changes after the
/// first set and the env-diff restart logic in the zed-side observer sees
/// no change (P7h: the former per-instance nonce made the model-resolved
/// re-wire an env CHANGE — restart-by-design — killing and respawning every
/// MCP child that launched against the no-op server). A second editor
/// process gets a different pid, hence a different path; a stale socket
/// from a crashed process with a reused pid is removed at bind (see
/// [`InferenceIpcServer::start`]).
fn generate_socket_path() -> Result<PathBuf, std::io::Error> {
    let pid = std::process::id();
    Ok(inference_socket_dir()?.join(format!("kask-inference-{pid}.sock")))
}

/// Handle a single connection from an MCP server.
///
/// Reads newline-delimited JSON requests, dispatches them to the inference
/// port, and writes newline-delimited JSON responses.
async fn handle_connection(
    stream: tokio::net::UnixStream,
    backend_slot: Arc<IpcBackendSlot>,
    list_models_tx: Arc<
        tokio::sync::mpsc::UnboundedSender<(tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,)>,
    >,
    worktree_spawn_tx: Option<Arc<tokio::sync::mpsc::Sender<WorktreeSpawnRequest>>>,
    provider_credential_tx: Arc<tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>>,
    nostr_sign_tx: Option<Arc<tokio::sync::mpsc::Sender<NostrSignRequest>>>,
    wallet_approval_tx: Option<Arc<tokio::sync::mpsc::Sender<WalletApprovalRequest>>>,
) {
    if !peer_is_owner(&stream) {
        return;
    }

    let (reader, mut writer) = stream.into_split();
    let mut reader = CappedReader::new(reader);

    loop {
        let line = match tokio::time::timeout(IPC_REQUEST_READ_TIMEOUT, reader.read_line()).await {
            Err(_) => {
                tracing::debug!(
                    target: "reg.inference",
                    timeout_secs = IPC_REQUEST_READ_TIMEOUT.as_secs(),
                    "Inference IPC request-line read timed out — closing connection"
                );
                break;
            }
            Ok(Ok(None)) => {
                // Connection closed.
                break;
            }
            Ok(Ok(Some(line))) => line,
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::InvalidData => {
                tracing::warn!(
                    target: "reg.inference",
                    "Inference IPC line exceeded {MAX_IPC_LINE_BYTES} bytes — closing connection"
                );
                break;
            }
            Ok(Err(e)) => {
                tracing::warn!(
                    target: "reg.inference",
                    error = %e,
                    "Inference IPC read failed — closing connection"
                );
                break;
            }
        };

        let request: InferenceRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(
                    target: "reg.inference",
                    error_class = ?e.classify(),
                    line_number = e.line(),
                    column = e.column(),
                    "Inference IPC parse failed — skipping (request payload withheld)"
                );
                continue;
            }
        };

        let id = request.id;
        // Read the backend per request so a mid-connection port swap (the
        // model-resolved re-wire) applies from the next request; the
        // in-flight request completes on the backend it started with.
        let backend = backend_slot.current();
        // One in-flight request per connection. Monitor EOF while dispatch is
        // pending so dropping a client cancels queued/provider work immediately.
        let outcome = tokio::select! {
            result = dispatch(&backend.inference, backend.embedding.as_ref(),
                &list_models_tx, worktree_spawn_tx.as_ref(), &provider_credential_tx,
                nostr_sign_tx.as_ref(), wallet_approval_tx.as_ref(), request) => result,
            next = reader.read_line() => {
                match next {
                    Ok(None) => tracing::debug!(target: "reg.inference", "IPC caller disconnected; local dispatch cancelled"),
                    Ok(Some(_)) => tracing::warn!(target: "reg.inference", "Pipelined IPC requests are unsupported; closing connection"),
                    Err(error) => tracing::warn!(target: "reg.inference", %error, "IPC read failed during dispatch"),
                }
                return;
            }
        };

        let response = InferenceResponse { id, outcome };
        let response_json = match serde_json::to_string(&response) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(
                    target: "reg.inference",
                    error = %e,
                    "Inference IPC response serialize failed — skipping"
                );
                continue;
            }
        };

        // Classify peer-cancellation vs genuine write failure. The peer is a
        // child MCP server process that may close its socket at any time —
        // its own read timeout, a parent-side cancel, or process exit. EPIPE
        // / ConnectionReset on `write_all` is the *normal* way a peer cancels:
        // the request was already read and dispatched, and the server only
        // discovers the cancellation when it tries to write the response.
        // Logging this at `warn` produces a storm that blames the IPC layer
        // for what was a self-inflicted cancellation — the operator can't
        // distinguish "provider slow" from "IPC broken" from it. Peer
        // cancellation is logged at `debug` so it's available for diagnosis
        // without masquerading as a fault.
        let write_result =
            write_response_frame(&mut writer, &response_json, IPC_RESPONSE_WRITE_TIMEOUT).await;
        if let Err(e) = write_result {
            let is_peer_cancellation = matches!(
                e.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            );
            if is_peer_cancellation {
                tracing::debug!(
                    target: "reg.inference",
                    error = %e,
                    "Inference IPC peer closed before response written — \
                     client cancelled (e.g. its read deadline fired, or the \
                     child process exited). Not a server-side fault; closing \
                     this connection. If the client's deadline fired, check \
                     HKASK_INFERENCE_TIMEOUT_SECS alignment with the server's \
                     inference_timeout_secs."
                );
            } else {
                tracing::warn!(
                    target: "reg.inference",
                    error = %e,
                    "Inference IPC write failed — closing connection"
                );
            }
            break;
        }
    }
}

/// Error outcome from a code and message — the one-line form of the
/// per-branch failure construction in `dispatch` (29 former 5-6-line sites).
fn ipc_error(code: &str, message: impl Into<String>) -> InferenceOutcome {
    InferenceOutcome::Error {
        error: InferenceErrorPayload {
            code: code.to_string(),
            message: message.into(),
            status: None,
        },
    }
}

/// Classify an embedding failure into the IPC error outcome. The `Api`
/// status travels in the payload's structured `status` field so the client
/// reconstructs `EmbeddingGenerationError::Api(status, _)` instead of
/// re-parsing the message string; `EmptyResponse` and `DimensionMismatch`
/// carry no HTTP status and stay status-less `Api`-coded payloads.
fn embed_error_outcome(error: hkask_types::EmbeddingGenerationError) -> InferenceOutcome {
    let (code, message, status) = match error {
        hkask_types::EmbeddingGenerationError::InvalidRequest(m) => ("InvalidRequest", m, None),
        hkask_types::EmbeddingGenerationError::Connection(m) => ("Connection", m, None),
        hkask_types::EmbeddingGenerationError::NotConfigured(m) => ("NotConfigured", m, None),
        hkask_types::EmbeddingGenerationError::Api(status, m) => ("Api", m, Some(status)),
        hkask_types::EmbeddingGenerationError::Json(m) => ("Json", m, None),
        hkask_types::EmbeddingGenerationError::EmptyResponse => (
            "Api",
            "empty response from embedding model".to_string(),
            None,
        ),
        hkask_types::EmbeddingGenerationError::DimensionMismatch { expected, actual } => (
            "Api",
            format!("dimension mismatch: expected {expected}, got {actual}"),
            None,
        ),
    };
    InferenceOutcome::Error {
        error: InferenceErrorPayload {
            code: code.to_string(),
            message,
            status,
        },
    }
}

/// Read a provider API key from the keychain via the GPUI-side credential
/// channel — shared by IPC `Rerank` and `Decision` dispatch so the channel
/// protocol and `PermissionDenied` diagnostics stay identical.
async fn read_provider_api_key(
    provider_credential_tx: &tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>,
    descriptor: &crate::inference_providers::InferenceProviderDescriptor,
    op_label: &str,
) -> Result<String, InferenceErrorPayload> {
    let credential_url = descriptor.api_url;
    let (tx_reply, rx_reply) = oneshot::channel::<Result<String, String>>();
    if provider_credential_tx
        .send((credential_url.to_string(), tx_reply))
        .is_err()
    {
        return Err(InferenceErrorPayload {
            code: "Connection".to_string(),
            message: "GPUI-side credential task dropped — channel closed (task cancelled or app shutting down)".to_string(),
            status: None,
        });
    }
    match tokio::time::timeout(GPUI_REPLY_TIMEOUT, rx_reply).await {
        Ok(Ok(Ok(key))) => Ok(key),
        Ok(Ok(Err(e))) => Err(InferenceErrorPayload {
            code: "PermissionDenied".to_string(),
            message: format!(
                "{op_label} requires {} (keychain slot {credential_url}): {e}. Set the API key via Settings → AI → LLM Providers.",
                descriptor.env_var
            ),
            status: None,
        }),
        Ok(Err(e)) => Err(InferenceErrorPayload {
            code: "Connection".to_string(),
            message: format!("credential channel failed: {e}"),
            status: None,
        }),
        Err(_) => Err(InferenceErrorPayload {
            code: "Timeout".to_string(),
            message: format!(
                "GPUI credential lookup for {} timed out after {}s",
                descriptor.env_var,
                GPUI_REPLY_TIMEOUT.as_secs()
            ),
            status: None,
        }),
    }
}

/// Dispatch a single request to its domain handler.
///
/// One compiler-exhaustive `match request.method` routes every variant to its
/// owning domain helper — adding a new `InferenceMethod` variant fails to
/// compile here until wired, eliminating the former duplicated `if matches!`
/// + unreachable catch-all lists.
async fn dispatch(
    port: &Arc<dyn InferencePort>,
    embedding_port: Option<&LanguageModelEmbeddingPort>,
    list_models_tx: &Arc<
        tokio::sync::mpsc::UnboundedSender<(tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,)>,
    >,
    worktree_spawn_tx: Option<&Arc<tokio::sync::mpsc::Sender<WorktreeSpawnRequest>>>,
    provider_credential_tx: &Arc<tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>>,
    nostr_sign_tx: Option<&Arc<tokio::sync::mpsc::Sender<NostrSignRequest>>>,
    wallet_approval_tx: Option<&Arc<tokio::sync::mpsc::Sender<WalletApprovalRequest>>>,
    request: InferenceRequest,
) -> InferenceOutcome {
    let params = request.params;

    if let Some(admitted) = admit_nostr_sign(&request.method, &params) {
        return dispatch_nostr_sign(
            nostr_sign_tx,
            params.tool_grant,
            params.calling_actor,
            admitted,
        )
        .await;
    }

    match request.method {
        InferenceMethod::SignNostrNote
        | InferenceMethod::SignBlossomUpload
        | InferenceMethod::SignNostrZapRequest
        | InferenceMethod::SignNostrNutzap
        | InferenceMethod::SignNostrReaction
        | InferenceMethod::SignNostrReply
        | InferenceMethod::SignNostrDeletion
        | InferenceMethod::SignNostrRepost
        | InferenceMethod::SignNostrFollows
        | InferenceMethod::SignNostrArticle
        | InferenceMethod::SignNostrProfile
        | InferenceMethod::SignNostrHighlight
        | InferenceMethod::SignNostrGitNip34
        | InferenceMethod::SignNostrKanban
        | InferenceMethod::SignNostrWon
        | InferenceMethod::SignNostrList => {
            unreachable!("handled by admit_nostr_sign above")
        }

        // ── Wallet spend approval & NWC queries (D110) ───────
        InferenceMethod::WalletSpendApprove => {
            let admitted = crate::wallet_approval::admit_spend(
                params.tool_grant.as_deref(),
                params.wallet_spend_request.as_ref(),
            );
            dispatch_wallet_approval(
                wallet_approval_tx,
                params.tool_grant,
                params.calling_actor,
                admitted,
            )
            .await
        }
        InferenceMethod::WalletNwcQuery => {
            let admitted = crate::wallet_approval::admit_nwc_query(
                params.tool_grant.as_deref(),
                params.wallet_nwc_query.as_ref(),
            );
            dispatch_wallet_approval(
                wallet_approval_tx,
                params.tool_grant,
                params.calling_actor,
                admitted,
            )
            .await
        }
        InferenceMethod::WalletToolCall => {
            let tool_name = params.wallet_tool_name.clone().unwrap_or_default();
            let arguments = params
                .wallet_tool_args
                .clone()
                .unwrap_or_else(|| serde_json::json!({}));
            crate::wallet_runtime::dispatch_over_ipc(
                params.tool_grant.clone(),
                tool_name,
                arguments,
            )
            .await
        }

        // ── Embeddings, model listing, worktree spawn, rerank, decisions ─
        InferenceMethod::Embed => dispatch_embed(embedding_port, &params).await,
        InferenceMethod::ListModels => dispatch_list_models(list_models_tx).await,
        InferenceMethod::CreateWorktreeThread => {
            dispatch_create_worktree_thread(worktree_spawn_tx, &params).await
        }
        InferenceMethod::Rerank => dispatch_rerank(provider_credential_tx, &params).await,
        InferenceMethod::Decision => dispatch_decision(provider_credential_tx, &params).await,

        // ── Chat / vision generation ────────────────────────────────────
        InferenceMethod::Generate => {
            let prompt = params.prompt.as_deref().unwrap_or("");
            let tools = params.tools.as_deref();
            inference_result_outcome(port.generate(prompt, &params.parameters, tools).await)
        }
        InferenceMethod::GenerateWithModel => {
            let prompt = params.prompt.as_deref().unwrap_or("");
            let tools = params.tools.as_deref();
            inference_result_outcome(
                port.generate_with_model(
                    prompt,
                    &params.parameters,
                    params.model_override.as_deref(),
                    tools,
                )
                .await,
            )
        }
        InferenceMethod::GenerateWithMessages => {
            let messages = params.messages.as_deref().unwrap_or(&[]);
            let tools = params.tools.as_deref();
            inference_result_outcome(
                port.generate_with_messages(
                    messages,
                    &params.parameters,
                    params.model_override.as_deref(),
                    tools,
                )
                .await,
            )
        }
        InferenceMethod::GenerateVision => {
            let prompt = params.prompt.as_deref().unwrap_or("");
            let images = params.images.as_deref().unwrap_or(&[]);
            inference_result_outcome(
                port.generate_vision(
                    prompt,
                    images,
                    &params.parameters,
                    params.model_override.as_deref(),
                )
                .await,
            )
        }
    }
}

fn inference_result_outcome(result: Result<InferenceResult, InferenceError>) -> InferenceOutcome {
    match result {
        Ok(result) => InferenceOutcome::Result { result },
        Err(error) => InferenceOutcome::Error {
            error: InferenceErrorPayload::from(error),
        },
    }
}

fn admit_nostr_sign(
    method: &InferenceMethod,
    params: &hkask_ipc_wire::inference_ipc::InferenceParams,
) -> Option<Result<crate::nostr_signing::NostrSignOperation, InferenceErrorPayload>> {
    let grant = params.tool_grant.as_deref();
    Some(match method {
        InferenceMethod::SignNostrNote => crate::nostr_signing::admit_note(
            grant,
            params.nostr_content.as_deref(),
            params.nostr_created_at,
            params.nostr_relays.clone().unwrap_or_default(),
            params.nostr_imeta.clone(),
            params.nostr_quote.clone(),
            params.nostr_pow_bits,
            params.nostr_hashtags.clone(),
        ),
        InferenceMethod::SignBlossomUpload => crate::nostr_signing::admit_blossom_upload(
            grant,
            params.nostr_created_at,
            params.blossom_expiration,
            params.blossom_server_domains.clone(),
            params.nostr_relays.clone().unwrap_or_default(),
            params.blossom_blobs.clone(),
        ),
        InferenceMethod::SignNostrZapRequest => {
            crate::nostr_signing::admit_zap_request(grant, params.nostr_zap_request.as_ref())
        }
        InferenceMethod::SignNostrNutzap => {
            crate::nostr_signing::admit_nutzap(grant, params.nostr_nutzap.as_ref())
        }
        InferenceMethod::SignNostrReaction => {
            crate::nostr_signing::admit_reaction(grant, params.nostr_reaction.as_ref())
        }
        InferenceMethod::SignNostrReply => {
            crate::nostr_signing::admit_reply(grant, params.nostr_reply.as_ref())
        }
        InferenceMethod::SignNostrDeletion => {
            crate::nostr_signing::admit_deletion(grant, params.nostr_deletion.as_ref())
        }
        InferenceMethod::SignNostrRepost => {
            crate::nostr_signing::admit_repost(grant, params.nostr_repost.as_ref())
        }
        InferenceMethod::SignNostrFollows => {
            crate::nostr_signing::admit_follows(grant, params.nostr_follows.as_ref())
        }
        InferenceMethod::SignNostrArticle => {
            crate::nostr_signing::admit_article(grant, params.nostr_article.as_ref())
        }
        InferenceMethod::SignNostrProfile => {
            crate::nostr_signing::admit_profile(grant, params.nostr_profile.as_ref())
        }
        InferenceMethod::SignNostrHighlight => {
            crate::nostr_signing::admit_highlight(grant, params.nostr_highlight.as_ref())
        }
        InferenceMethod::SignNostrGitNip34 => {
            crate::nostr_signing::admit_nip34_git(grant, params.nostr_git_nip34.as_ref(), &[])
        }
        InferenceMethod::SignNostrKanban => {
            crate::nostr_signing::admit_nip100_kanban(grant, params.nostr_kanban.as_ref())
        }
        InferenceMethod::SignNostrWon => {
            crate::nostr_signing::admit_won(grant, params.nostr_won.as_ref())
        }
        InferenceMethod::SignNostrList => {
            crate::nostr_signing::admit_list(grant, params.nostr_list.as_ref())
        }
        _ => return None,
    })
}

async fn dispatch_nostr_sign(
    nostr_sign_tx: Option<&Arc<tokio::sync::mpsc::Sender<NostrSignRequest>>>,
    tool_grant: Option<String>,
    calling_actor: Option<String>,
    admitted: Result<crate::nostr_signing::NostrSignOperation, InferenceErrorPayload>,
) -> InferenceOutcome {
    let operation = match admitted {
        Ok(operation) => operation,
        Err(error) => return InferenceOutcome::Error { error },
    };
    let Some(tx) = nostr_sign_tx else {
        return ipc_error(
            "Connection",
            "Nostr sign port not configured on the zed side",
        );
    };
    let (tx_reply, rx_reply) = oneshot::channel();
    if let Err(error) = tx.try_send(NostrSignRequest {
        operation,
        grant: tool_grant.unwrap_or_default(),
        calling_actor,
        reply: tx_reply,
    }) {
        return ipc_error(
            "Unavailable",
            format!("Nostr sign request not admitted: {error}"),
        );
    }
    match rx_reply.await {
        Ok(Ok(event)) => InferenceOutcome::NostrSignedEvent { event },
        Ok(Err(error)) => InferenceOutcome::Error { error },
        Err(_) => ipc_error("Connection", "Nostr sign task dropped"),
    }
}

async fn dispatch_wallet_approval(
    wallet_approval_tx: Option<&Arc<tokio::sync::mpsc::Sender<WalletApprovalRequest>>>,
    tool_grant: Option<String>,
    calling_actor: Option<String>,
    admitted: Result<crate::wallet_approval::WalletApprovalOperation, InferenceErrorPayload>,
) -> InferenceOutcome {
    let operation = match admitted {
        Ok(operation) => operation,
        Err(error) => return InferenceOutcome::Error { error },
    };
    let Some(tx) = wallet_approval_tx else {
        return ipc_error(
            "Connection",
            "Wallet approval port not configured on the zed side",
        );
    };
    let (tx_reply, rx_reply) = oneshot::channel();
    if let Err(error) = tx.try_send(WalletApprovalRequest {
        operation,
        grant: tool_grant.unwrap_or_default(),
        calling_actor,
        reply: tx_reply,
    }) {
        return ipc_error(
            "Unavailable",
            format!("Wallet approval request not admitted: {error}"),
        );
    }
    match rx_reply.await {
        Ok(Ok(WalletApprovalResponse::SpendApproved(approval))) => {
            InferenceOutcome::WalletSpendApproved { approval }
        }
        Ok(Ok(WalletApprovalResponse::NwcResult(result))) => {
            InferenceOutcome::WalletNwcResult { result }
        }
        Ok(Err(error)) => InferenceOutcome::Error { error },
        Err(_) => ipc_error("Connection", "Wallet approval task dropped"),
    }
}

async fn dispatch_embed(
    embedding_port: Option<&LanguageModelEmbeddingPort>,
    params: &hkask_ipc_wire::inference_ipc::InferenceParams,
) -> InferenceOutcome {
    let model = params.embed_model.as_deref().unwrap_or("");
    let texts = params.embed_texts.as_deref().unwrap_or(&[]);
    let dimensions = params.embed_dimensions;
    let private_port =
        active_ipc_private_embedding_port().filter(|port| port.matches_model_provider(model));
    let selected_port = private_port.as_ref().or(embedding_port);
    let Some(emb_port) = selected_port else {
        return ipc_error(
            "Connection",
            "embedding port not configured on the zed side — the IPC server was started without an embedding port. This indicates a startup wiring bug.",
        );
    };
    match emb_port
        .embed_with_dimensions(model, texts, dimensions)
        .await
    {
        Ok(batch) => InferenceOutcome::Embeddings {
            embeddings: batch.vectors,
            requested_model: batch.requested_model,
            actual_model: batch.actual_model,
            usage: batch.usage,
        },
        Err(e) => embed_error_outcome(e),
    }
}

async fn dispatch_list_models(
    list_models_tx: &Arc<
        tokio::sync::mpsc::UnboundedSender<(tokio::sync::oneshot::Sender<Vec<ModelListEntry>>,)>,
    >,
) -> InferenceOutcome {
    let (tx_reply, rx_reply) = oneshot::channel::<Vec<ModelListEntry>>();
    if list_models_tx.send((tx_reply,)).is_err() {
        return ipc_error(
            "Connection",
            "GPUI-side list_models task dropped — channel closed (task cancelled or app shutting down)",
        );
    }
    match tokio::time::timeout(GPUI_REPLY_TIMEOUT, rx_reply).await {
        Ok(Ok(models)) => InferenceOutcome::ModelList { models },
        Ok(Err(e)) => ipc_error("Connection", format!("list_models channel failed: {e}")),
        Err(_) => ipc_error(
            "Timeout",
            format!(
                "GPUI list_models lookup timed out after {}s",
                GPUI_REPLY_TIMEOUT.as_secs()
            ),
        ),
    }
}

async fn dispatch_create_worktree_thread(
    worktree_spawn_tx: Option<&Arc<tokio::sync::mpsc::Sender<WorktreeSpawnRequest>>>,
    params: &hkask_ipc_wire::inference_ipc::InferenceParams,
) -> InferenceOutcome {
    let Some(allowed_tools) = crate::delegation_grants::worktree_tools(
        params.tool_grant.as_deref(),
        params.tool_allowlist.as_deref(),
    ) else {
        return ipc_error(
            "Auth",
            "Worktree creation requires parent-granted host/create_worktree_thread authority and an explicit tool narrowing",
        );
    };
    let Some(tx) = worktree_spawn_tx else {
        return ipc_error(
            "Connection",
            "worktree spawn port not configured on the zed side (no active workspace or SiblingThreadHost)",
        );
    };
    let prompt = params.worktree_prompt.as_deref().unwrap_or("");
    let title = params.worktree_title.as_deref().unwrap_or("Kanban Task");
    let name = params.worktree_name.clone();
    let base_ref = params.worktree_base_ref.clone();
    let (tx_reply, rx_reply) = oneshot::channel();
    if let Err(error) = tx.try_send(WorktreeSpawnRequest {
        prompt: prompt.to_string(),
        title: title.to_string(),
        worktree_name: name,
        base_ref,
        grant: params.tool_grant.clone().unwrap_or_default(),
        allowed_tools,
        reply: tx_reply,
    }) {
        return ipc_error(
            "WorktreeSpawn",
            format!("Worktree request not admitted: {error}"),
        );
    }
    match tokio::time::timeout(WORKTREE_REPLY_TIMEOUT, rx_reply).await {
        Ok(Ok(Ok(thread))) => InferenceOutcome::WorktreeThread { thread },
        Ok(Ok(Err(error))) => InferenceOutcome::Error { error },
        Ok(Err(_)) => ipc_error(
            "Connection",
            "GPUI-side worktree_spawn task dropped reply channel",
        ),
        Err(_) => ipc_error(
            "Timeout",
            format!(
                "GPUI-side worktree_spawn did not reply within {}s",
                WORKTREE_REPLY_TIMEOUT.as_secs()
            ),
        ),
    }
}

async fn dispatch_rerank(
    provider_credential_tx: &Arc<tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>>,
    params: &hkask_ipc_wire::inference_ipc::InferenceParams,
) -> InferenceOutcome {
    let model = params.rerank_model.as_deref().unwrap_or("");
    let query = params.rerank_query.as_deref().unwrap_or("");
    let documents = params.rerank_documents.as_deref().unwrap_or(&[]);

    if query.is_empty() || documents.is_empty() {
        return ipc_error(
            "InvalidArgument",
            "rerank requires rerank_query and at least one rerank_document",
        );
    }

    let Some((provider, clean_model)) = hkask_inference::rerank::detect_rerank_provider(model)
    else {
        return ipc_error(
            "InvalidArgument",
            format!(
                "rerank model '{model}' is not rerank-eligible — use an 'OpenRouter/'-prefixed rerank model (e.g. OpenRouter/qwen/qwen3-reranker-8b) or an 'ollama/'-prefixed local one (e.g. ollama/qwen3-reranker-4b:latest)"
            ),
        );
    };

    if provider == "ollama" {
        let Some(descriptor) = crate::inference_providers::provider_by_id("ollama") else {
            return ipc_error(
                "Internal",
                "rerank provider 'ollama' has no INFERENCE_PROVIDERS entry — the descriptor table diverged",
            );
        };
        let service_root = descriptor.api_url.trim_end_matches("/v1");
        return match hkask_inference::rerank::rerank_documents_local(
            service_root,
            &clean_model,
            query,
            documents,
        )
        .await
        {
            Ok((scores, usage)) => {
                tracing::info!(
                    target: "hkask.inference.rerank",
                    scored = scores.len(),
                    model = %clean_model,
                    "Local rerank completed (the ollama judge protocol)"
                );
                InferenceOutcome::RerankScores { scores, usage }
            }
            Err(e) => ipc_error("Internal", format!("rerank API failed: {e}")),
        };
    }

    let Some(openrouter_descriptor) =
        crate::inference_providers::provider_by_credential_key("openrouter")
    else {
        return ipc_error(
            "Internal",
            "rerank provider 'openrouter' has no INFERENCE_PROVIDERS entry — the descriptor table diverged",
        );
    };
    let api_key = match read_provider_api_key(
        provider_credential_tx,
        openrouter_descriptor,
        "rerank",
    )
    .await
    {
        Ok(key) => key,
        Err(error) => return InferenceOutcome::Error { error },
    };

    match hkask_inference::rerank::rerank_documents(&api_key, &clean_model, query, documents).await
    {
        Ok(scores) => {
            tracing::info!(
                target: "hkask.inference.rerank",
                scored = scores.len(),
                model = %clean_model,
                "Rerank completed"
            );
            InferenceOutcome::RerankScores {
                scores,
                usage: hkask_types::InferenceUsage::default(),
            }
        }
        Err(e) => ipc_error("Internal", format!("rerank API failed: {e}")),
    }
}

async fn dispatch_decision(
    provider_credential_tx: &Arc<tokio::sync::mpsc::UnboundedSender<BatchCredentialRequest>>,
    params: &hkask_ipc_wire::inference_ipc::InferenceParams,
) -> InferenceOutcome {
    let model = params.decision_model.as_deref().unwrap_or("");
    let state = params.decision_state.as_deref().unwrap_or("");
    let questions = params.decision_questions.as_deref().unwrap_or(&[]);

    if state.trim().is_empty() || questions.is_empty() {
        return ipc_error(
            "InvalidArgument",
            "decision requires decision_state and at least one decision_question",
        );
    }

    let Some((_provider, clean_model)) =
        hkask_inference::decisions::detect_decision_provider(model)
    else {
        return ipc_error(
            "InvalidArgument",
            format!(
                "decision model '{model}' is not decision-eligible — use an \
                 'OpenRouter/'-prefixed decision model (e.g. \
                 OpenRouter/typesafe/jev-1.14)"
            ),
        );
    };

    let Some(openrouter_descriptor) =
        crate::inference_providers::provider_by_credential_key("openrouter")
    else {
        return ipc_error(
            "Internal",
            "decision provider 'openrouter' has no INFERENCE_PROVIDERS entry — the descriptor table diverged",
        );
    };
    let api_key = match read_provider_api_key(
        provider_credential_tx,
        openrouter_descriptor,
        "decision",
    )
    .await
    {
        Ok(key) => key,
        Err(error) => return InferenceOutcome::Error { error },
    };

    match hkask_inference::decisions::decide(&api_key, &clean_model, state, questions).await {
        Ok(batch) => {
            tracing::info!(
                target: "hkask.inference.decisions",
                answered = batch.answers.len(),
                model = %clean_model,
                "Decision completed"
            );
            InferenceOutcome::DecisionAnswers {
                answers: batch.answers,
                model: batch.model,
                usage: batch.usage,
            }
        }
        Err(e) => ipc_error("Internal", format!("decisions API failed: {e}")),
    }
}

#[cfg(test)]
mod tests;
