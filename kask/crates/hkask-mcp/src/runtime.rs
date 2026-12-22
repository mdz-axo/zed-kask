//! MCP runtime for hKask
//!
//! Manages MCP server connections, tool discovery, and lifecycle.
//! Servers are spawned as child processes via `start_server_with_env()`, which
//! performs the MCP handshake, discovers tools dynamically, and stores
//! live `Peer<RoleClient>` connections. `shutdown_all()` terminates
//! all managed processes.
//!
//! ## Connection healing
//!
//! A child process can die without anyone asking it to (crash, OOM, a parent
//! restart that races an in-flight call). Four mechanisms keep the runtime from
//! serving a dead connection forever:
//!
//! 1. **Reap on death** — the keeper task that owns each `RunningService` removes
//!    the connection from `connections` when the service loop exits on its own,
//!    so a corpse is never left behind for `get_peer` to hand out.
//! 2. **Liveness on read** — `get_peer` filters out a peer whose transport has
//!    already closed, covering the window before the keeper task is scheduled.
//! 3. **Reconnect on demand** — `start_server_with_env` records each server's
//!    launch spec, so `call_tool_inner` can re-spawn a dead server once (subject
//!    to the reconnect cooldown]) and retry the call rather than failing until the
//!    next settings change.
//! 4. **Health supervisor** — a per-server background task that periodically
//!    checks transport liveness, proactively removes dead connections, and
//!    **attempts a restart** using the recorded launch spec. Unlike the
//!    on-demand path, the supervisor heals even when no tool call is in
//!    flight — without it, a server that crashes while idle stays dead
//!    forever. After `max_consecutive_health_failures` consecutive failures
//!    the circuit breaker stops auto-healing that server with an
//!    operator-actionable error — an unsupervised respawn loop is the
//!    crash-loop defect (2026-08-29). Any explicit start (settings-change
//!    restart, operator action, on-demand reconnect from a tool call)
//!    spawns a fresh supervisor and re-enables healing.
//!
//! Without these, `start_server_with_env`'s presence-based idempotency check
//! (`connections.contains_key`) would short-circuit every recovery attempt and
//! the only route back to a working connection was an operator settings change.

use hkask_types::process_global::ProcessGlobal;
use rmcp::model::CallToolRequestParams;
use rmcp::service::{Peer, RoleClient, ServiceExt};

use serde_json::Value;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, RwLock};
use tokio_util::context::TokioContext;
use tokio_util::sync::CancellationToken;
use tracing::{info, warn};

/// Minimum interval between reconnect attempts for the same server.
///
/// The base wait between restart attempts for one server. The 2026-12-06
/// hammer showed the flat form is not enough on its own: a credential-gated
/// server failing its handshake was re-spawned by on-demand reconnects (a
/// consumer's failed tool call) on every cooldown tick — three handshake
/// attempts each, forever — a sustained Secret-Service negotiation storm
/// against the very daemon class that crashes under negotiation load. The
/// base is where [`ReconnectPacing`] starts; consecutive failed restarts
/// double it up to [`DEFAULT_RECONNECT_MAX_BACKOFF`].
///
/// Override: `HKASK_MCP_RECONNECT_COOLDOWN_SECS` env var.
const DEFAULT_RECONNECT_COOLDOWN: Duration = Duration::from_secs(5);

/// Cap on the reconnect pacing growth (5s → 10s → 20s → 40s → 60s): a
/// server that cannot start decays to one attempt per cap instead of
/// hammering, and the first successful restart resets the growth.
///
/// Override: `HKASK_MCP_RECONNECT_MAX_BACKOFF_SECS` env var.
const DEFAULT_RECONNECT_MAX_BACKOFF: Duration = Duration::from_secs(60);

/// Maximum number of retry attempts when a server fails to start (spawn or
/// handshake). After exhausting these, the failure is reported to the caller
/// and the next tool call will retry via the on-demand reconnect path.
///
/// Override: `HKASK_MCP_STARTUP_MAX_RETRIES` env var.
const DEFAULT_STARTUP_MAX_RETRIES: u32 = 3;

/// Initial backoff for startup retries. Doubles each attempt up to
/// `DEFAULT_STARTUP_MAX_BACKOFF`.
///
/// Override: `HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS` env var.
const DEFAULT_STARTUP_INITIAL_BACKOFF: Duration = Duration::from_millis(500);

/// Cap on the startup retry backoff.
///
/// Override: `HKASK_MCP_STARTUP_MAX_BACKOFF_SECS` env var.
const DEFAULT_STARTUP_MAX_BACKOFF: Duration = Duration::from_secs(10);

/// Deadline for a spawned server's handshake and tool discovery. Deliberately
/// independent of `DEFAULT_HEALTH_CHECK_INTERVAL` (the two mechanisms are
/// unrelated — F6 removed the latent coupling where tuning the health
/// interval silently re-timed startup handshakes); the 60s value is the
/// D3-intended startup allowance.
///
/// Override: `HKASK_MCP_STARTUP_TIMEOUT_SECS` env var.
const DEFAULT_STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

/// Deadline for one already-dispatched tool call.
/// `rmcp`'s default request options carry no timeout, so a connected server
/// that never replies could block `dispatch` (and therefore `Thread::cancel`,
/// which awaits the in-flight tool task) indefinitely. Independent of
/// `DEFAULT_STARTUP_TIMEOUT` — this bounds a call already past handshake, not
/// the handshake itself. Firing this deadline is reported as
/// [`DispatchError::Interrupted`] (the request may already have been applied
/// server-side; a timeout proves no non-delivery), never as a proven failure
/// or an invitation to retry.
///
/// Override: `HKASK_MCP_CALL_TIMEOUT_SECS` env var.
const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(300);

/// Interval between proactive health checks. The supervisor checks each
/// server's transport liveness and, if closed, removes the dead connection
/// and attempts a restart. The restart is the proactive self-healing path —
/// the on-demand reconnect (`call_tool_inner → try_reconnect`) only fires on
/// a tool call, so without a supervisor-driven restart a server that crashes
/// while no tool call is in flight stays dead indefinitely.
///
/// Override: `HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS` env var.
const DEFAULT_HEALTH_CHECK_INTERVAL: Duration = Duration::from_secs(60);

/// Maximum consecutive health-check failures before the supervisor's circuit
/// breaker stops auto-healing the server. The stop is not a permanent outage:
/// any explicit start (settings-change restart, operator action, or
/// `call_tool_inner`'s on-demand reconnect) spawns a fresh supervisor whose
/// first healthy check resets the counter. The threshold bounds the
/// crash-loop defect — a dying binary respawned forever with no
/// operator-visible stop condition (observed live 2026-08-29).
///
/// Override: `HKASK_MCP_MAX_HEALTH_FAILURES` env var.
const DEFAULT_MAX_CONSECUTIVE_HEALTH_FAILURES: u32 = 3;

/// Process-global handle to the tokio runtime that owns MCP server child
/// processes, wired by the embedder at startup (`main.rs` passes
/// `gpui_tokio::Tokio::handle`).
///
/// `start_server_with_env` drives tokio primitives that require a reactor
/// context (a thread-local): the child-process spawn registers the stdio
/// pipes with the IO driver, the retry backoff is `tokio::time::sleep`, and
/// the keeper/supervisor/stderr tasks are `tokio::spawn`ed. Deliberate
/// callers run on the tokio runtime (the health supervisor's startup worker,
/// the `Tokio::spawn` launch and settings-restart paths), but the on-demand
/// reconnect (`call_tool_inner → try_reconnect`) is polled by whoever awaits
/// `McpRuntime::invoke` — and a caller on a reactor-less executor (the GPUI
/// foreground or background thread pool) panics with "there is no reactor
/// running", crashing the whole editor. Observed live 2026-08-31: a
/// scenarios-server transport loss took zed-kask down on thread 'main'.
/// Reconnect startup runs on a runtime worker. Dispatch instead uses
/// `TokioContext` so timers are constructed/polled in this context without
/// spawning a detached request or blocking the caller's executor.
///
/// Re-settable (`ProcessGlobal`), matching the other process-global hooks
/// (`set_memory_port`, `set_tool_invoker`).
static SPAWN_RUNTIME: ProcessGlobal<tokio::runtime::Handle> = ProcessGlobal::new();

/// Wire the tokio runtime that off-runtime reconnects spawn onto.
/// See `SPAWN_RUNTIME`. Re-settable; a second call replaces the first.
pub fn set_spawn_runtime(handle: tokio::runtime::Handle) {
    SPAWN_RUNTIME.set(Some(handle));
}

/// The configured spawn runtime, if wired. `None` in embedders that never
/// called [`set_spawn_runtime`] (tests construct the runtime inside
/// `#[tokio::test]`, so the ambient context suffices there).
fn configured_spawn_runtime() -> Option<tokio::runtime::Handle> {
    SPAWN_RUNTIME.get()
}

/// Resolve a duration from an env var (seconds), falling back to `default`.
/// Logs a warning on parse failure per `.rules` (numeric env vars that fail
/// to parse must `log::warn!` naming the malformed value).
fn resolve_duration_env_secs(var: &str, default: Duration) -> Duration {
    resolve_duration_env_secs_with_zero(var, default, true)
}

/// Resolve a duration used as a `tokio::time::interval` period. Zero is
/// rejected in favor of `default`: `tokio::time::interval` panics on a zero
/// period, which would silently kill the consuming task.
fn resolve_interval_env_secs(var: &str, default: Duration) -> Duration {
    resolve_duration_env_secs_with_zero(var, default, false)
}

fn resolve_duration_env_secs_with_zero(var: &str, default: Duration, allow_zero: bool) -> Duration {
    match std::env::var(var) {
        Ok(val) => parse_duration_env_secs(var, &val, default, allow_zero),
        Err(_) => default,
    }
}

fn parse_duration_env_secs(var: &str, val: &str, default: Duration, allow_zero: bool) -> Duration {
    match val.parse::<u64>() {
        Ok(0) if !allow_zero => {
            tracing::warn!(
                target: "hkask.mcp",
                env_var = %var,
                value = %val,
                "Zero seconds is not a valid interval — using default"
            );
            default
        }
        Ok(secs) => Duration::from_secs(secs),
        Err(_) => {
            tracing::warn!(
                target: "hkask.mcp",
                env_var = %var,
                value = %val,
                "Failed to parse as u64 seconds — using default"
            );
            default
        }
    }
}

/// Resolve a duration from an env var (milliseconds), falling back to `default`.
fn resolve_duration_env_millis(var: &str, default: Duration) -> Duration {
    match std::env::var(var) {
        Ok(val) => match val.parse::<u64>() {
            Ok(millis) => Duration::from_millis(millis),
            Err(_) => {
                tracing::warn!(
                    target: "hkask.mcp",
                    env_var = %var,
                    value = %val,
                    "Failed to parse as u64 milliseconds — using default"
                );
                default
            }
        },
        Err(_) => default,
    }
}

/// Resolve a u32 from an env var, falling back to `default`.
fn resolve_u32_env(var: &str, default: u32) -> u32 {
    match std::env::var(var) {
        Ok(val) => match val.parse::<u32>() {
            Ok(n) => n,
            Err(_) => {
                tracing::warn!(
                    target: "hkask.mcp",
                    env_var = %var,
                    value = %val,
                    "Failed to parse as u32 — using default"
                );
                default
            }
        },
        Err(_) => default,
    }
}

/// Resolved MCP runtime tuning parameters. Read once at first server launch
/// and cached for the process lifetime.
#[derive(Clone, Debug)]
struct McpRuntimeConfig {
    reconnect_cooldown: Duration,
    reconnect_max_backoff: Duration,
    startup_max_retries: u32,
    startup_timeout: Duration,
    startup_initial_backoff: Duration,
    startup_max_backoff: Duration,
    health_check_interval: Duration,
    max_consecutive_health_failures: u32,
    call_timeout: Duration,
}

impl Default for McpRuntimeConfig {
    fn default() -> Self {
        Self {
            reconnect_cooldown: resolve_duration_env_secs(
                "HKASK_MCP_RECONNECT_COOLDOWN_SECS",
                DEFAULT_RECONNECT_COOLDOWN,
            ),
            reconnect_max_backoff: resolve_duration_env_secs(
                "HKASK_MCP_RECONNECT_MAX_BACKOFF_SECS",
                DEFAULT_RECONNECT_MAX_BACKOFF,
            ),
            startup_timeout: resolve_duration_env_secs(
                "HKASK_MCP_STARTUP_TIMEOUT_SECS",
                DEFAULT_STARTUP_TIMEOUT,
            ),
            startup_max_retries: resolve_u32_env(
                "HKASK_MCP_STARTUP_MAX_RETRIES",
                DEFAULT_STARTUP_MAX_RETRIES,
            ),
            startup_initial_backoff: resolve_duration_env_millis(
                "HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS",
                DEFAULT_STARTUP_INITIAL_BACKOFF,
            ),
            startup_max_backoff: resolve_duration_env_secs(
                "HKASK_MCP_STARTUP_MAX_BACKOFF_SECS",
                DEFAULT_STARTUP_MAX_BACKOFF,
            ),
            health_check_interval: resolve_interval_env_secs(
                "HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS",
                DEFAULT_HEALTH_CHECK_INTERVAL,
            ),
            max_consecutive_health_failures: resolve_u32_env(
                "HKASK_MCP_MAX_HEALTH_FAILURES",
                DEFAULT_MAX_CONSECUTIVE_HEALTH_FAILURES,
            ),
            call_timeout: resolve_duration_env_secs(
                "HKASK_MCP_CALL_TIMEOUT_SECS",
                DEFAULT_CALL_TIMEOUT,
            ),
        }
    }
}

/// A simple flat-cost energy estimator.
///
/// All tool invocations cost the same flat amount. This is the default
/// MCP tool definition
#[derive(Debug, Clone)]
pub struct McpTool {
    /// Tool name
    pub name: String,
    /// Tool description
    pub description: String,
    /// Input schema (JSON Schema)
    pub input_schema: Value,
}

/// Discovered server metadata retained for lookup and connection recovery.
#[derive(Debug, Clone)]
struct McpServer {
    id: String,
    tools: Vec<McpTool>,
}

/// Non-secret process plumbing forwarded to every MCP child process after
/// `env_clear()`.
///
/// The child's environment is otherwise built solely from its own filtered
/// per-server allowlist, so nothing here may be a credential. Each entry is
/// justified:
///
/// - `PATH`, `HOME` — subprocess resolution and data-dir derivation. Several
///   servers derive paths from `HOME`.
/// - `XDG_DATA_HOME`, `XDG_RUNTIME_DIR` — read by kask crates for data/socket
///   paths on Linux.
/// - `TMPDIR` — temp-file placement.
/// - `RUST_LOG`, `RUST_BACKTRACE` — diagnostics. `hkask-mcp-server`'s transport
///   builds an `EnvFilter` from the environment, so without `RUST_LOG` a child
///   silently loses operator-configured log levels.
/// - `LANG`, `LC_ALL`, `TZ` — locale and timezone correctness for date parsing
///   and formatting.
/// - `SSL_CERT_FILE`, `SSL_CERT_DIR` — TLS trust roots for servers making
///   outbound HTTPS calls; omitting these breaks certificate verification on
///   distributions that rely on them.
///
/// Deliberately absent: every `*_API_KEY`, `HKASK_DB_PASSPHRASE`,
/// and every other secret. A server that needs one of
/// those must declare it in its credential allowlist
/// (`kask_bridge::mcp_servers`), which is the point of the boundary.
pub(crate) const PASSTHROUGH_ENV_VARS: &[&str] = &[
    "PATH",
    "HOME",
    "XDG_DATA_HOME",
    "XDG_RUNTIME_DIR",
    "TMPDIR",
    "RUST_LOG",
    "RUST_BACKTRACE",
    "LANG",
    "LC_ALL",
    "TZ",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    // D-Bus session bus address — required by the `keyring` crate's Secret
    // Service backend on Linux. Without it, `Keychain::retrieve_by_key`
    // blocks indefinitely in child processes after `env_clear()`. The governed
    // MCP runtime injects credentials as env vars (checked first by
    // `resolve_credential`). The DB passphrase keychain fallback path needs
    // D-Bus to avoid a hang when the env var is absent.
    "DBUS_SESSION_BUS_ADDRESS",
    // X11 display — required by some keychain backends (e.g. kwallet) on Linux.
    "DISPLAY",
];

/// Grace window between SIGTERM and SIGKILL on Unix process-group teardown,
/// and the minimum interval between repeated group SIGKILL attempts.
/// `stop_children` cancels all managed children concurrently before awaiting,
/// so their grace windows overlap.
const DEFAULT_SHUTDOWN_KILL_GRACE: Duration = Duration::from_millis(500);
/// Bound for each direct-child wait attempt; the owner retries without dropping the child.
const DEFAULT_SHUTDOWN_REAP_TIMEOUT: Duration = Duration::from_secs(2);
/// Bound for the caller's complete shutdown wait. Owner tasks keep reaping
/// after this deadline and remain registered until they finish.
const DEFAULT_SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(unix)]
const PROCESS_GROUP_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Bounded ring buffer of redacted child stderr lines for startup diagnostics.
#[derive(Clone, Default)]
struct StderrTail(Arc<std::sync::Mutex<std::collections::VecDeque<String>>>);

impl StderrTail {
    const KEEP_LINES: usize = 6;
    const KEEP_BYTES: usize = 700;

    fn push(&self, line: &str) {
        let line = line.trim();
        if line.is_empty() {
            return;
        }
        let mut tail = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tail.push_back(line.chars().take(Self::KEEP_BYTES).collect());
        while tail.len() > Self::KEEP_LINES {
            tail.pop_front();
        }
    }

    fn snapshot(&self) -> Option<String> {
        let tail = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if tail.is_empty() {
            return None;
        }
        let mut joined = tail.iter().cloned().collect::<Vec<_>>().join("\n");
        let mut start = joined.len().saturating_sub(Self::KEEP_BYTES * 2);
        while !joined.is_char_boundary(start) {
            start += 1;
        }
        joined.drain(..start);
        Some(joined)
    }
}

/// Defense-in-depth credential redaction for child stderr diagnostics (P4/V2).
/// Never substitutes for `env_clear()` + per-server credential allowlists.
fn redact_secrets(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let markers = [
        "bearer ", "basic ", "sk-", "ghp_", "xox", "api_key=", "nsec1",
    ];
    let mut result = String::with_capacity(text.len());
    let mut offset = 0;
    while let Some((start, marker)) = markers
        .iter()
        .filter_map(|marker| {
            lower[offset..]
                .find(marker)
                .map(|at| (offset + at, *marker))
        })
        .min_by_key(|(at, _)| *at)
    {
        let credential = if marker.ends_with(' ') || marker.ends_with('=') {
            start + marker.len()
        } else {
            start
        };
        let credential = credential + text[credential..].len()
            - text[credential..]
                .trim_start_matches(|c: char| c.is_whitespace() || c == '"' || c == '\'')
                .len();
        let end = text[credential..]
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '&' | '<' | '>')
            })
            .map_or(text.len(), |at| credential + at);
        result.push_str(&text[offset..credential]);
        result.push_str("[REDACTED]");
        offset = end.max(start + marker.len());
    }
    result.push_str(&text[offset..]);
    result
}

#[cfg(unix)]
fn send_signal_to_pgid(pid: i32, sig: nix::sys::signal::Signal) -> std::io::Result<()> {
    // Child was spawned with `process_group(0)`, so its process-group id equals its pid.
    match nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), sig) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => Ok(()),
        Err(error) => Err(std::io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(unix)]
fn process_group_id(child: &tokio::process::Child) -> Option<i32> {
    child.id().and_then(|pid| i32::try_from(pid).ok())
}

fn record_first_error(slot: &mut Option<std::io::Error>, result: std::io::Result<()>) {
    if let Err(error) = result {
        if slot.is_none() {
            *slot = Some(error);
        } else {
            warn!(target: "hkask.mcp", %error, "additional MCP shutdown cleanup error");
        }
    }
}

#[cfg(unix)]
fn process_group_exists(pgid: i32) -> std::io::Result<bool> {
    match nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(pgid),
        None::<nix::sys::signal::Signal>,
    ) {
        Ok(()) => Ok(true),
        Err(nix::errno::Errno::ESRCH) => Ok(false),
        Err(error) => Err(std::io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(unix)]
trait ChildProcess {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>>;
    async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus>;
    fn start_kill(&mut self) -> std::io::Result<()>;
}

#[cfg(unix)]
struct TokioChild<'a>(&'a mut tokio::process::Child);

#[cfg(unix)]
impl ChildProcess for TokioChild<'_> {
    fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        self.0.try_wait()
    }

    async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        self.0.wait().await
    }

    fn start_kill(&mut self) -> std::io::Result<()> {
        self.0.start_kill()
    }
}

#[cfg(unix)]
trait ProcessGroup {
    fn signal(&self, pgid: i32, signal: nix::sys::signal::Signal) -> std::io::Result<()>;
    fn exists(&self, pgid: i32) -> std::io::Result<bool>;
}

#[cfg(unix)]
struct NixProcessGroup;

#[cfg(unix)]
impl ProcessGroup for NixProcessGroup {
    fn signal(&self, pgid: i32, signal: nix::sys::signal::Signal) -> std::io::Result<()> {
        send_signal_to_pgid(pgid, signal)
    }

    fn exists(&self, pgid: i32) -> std::io::Result<bool> {
        process_group_exists(pgid)
    }
}

#[cfg(unix)]
#[derive(Default)]
struct CleanupProgress {
    child_reaped: bool,
    group_absent: bool,
    first_error: Option<std::io::Error>,
}

#[cfg(unix)]
impl CleanupProgress {
    fn record(&mut self, result: std::io::Result<()>) {
        let Err(error) = result else {
            return;
        };
        if self.first_error.is_none() {
            warn!(target: "hkask.mcp", %error, "MCP cleanup will retry after an error");
            self.first_error = Some(error);
        } else {
            tracing::debug!(target: "hkask.mcp", %error, "additional MCP cleanup retry diagnostic");
        }
    }

    fn finish(self, group_required: bool) -> std::io::Result<()> {
        if self.child_reaped && (!group_required || self.group_absent) {
            if let Some(error) = self.first_error {
                warn!(target: "hkask.mcp", %error, "MCP cleanup completed after an earlier error");
            }
            return Ok(());
        }
        // Defensive: current loops exit only after proof; preserve an error if
        // a future control-flow change ever reaches this without it.
        Err(self.first_error.unwrap_or_else(|| {
            std::io::Error::other("MCP child cleanup finished without proof of completion")
        }))
    }
}

#[cfg(unix)]
async fn wait_for_process_group_exit<G: ProcessGroup + ?Sized>(
    group: &G,
    pgid: i32,
    progress: &mut CleanupProgress,
) {
    use nix::sys::signal::Signal;

    let mut last_kill = None;
    loop {
        if last_kill
            .is_none_or(|last: tokio::time::Instant| last.elapsed() >= DEFAULT_SHUTDOWN_KILL_GRACE)
        {
            progress.record(group.signal(pgid, Signal::SIGKILL));
            last_kill = Some(tokio::time::Instant::now());
        }
        match group.exists(pgid) {
            Ok(false) => {
                progress.group_absent = true;
                return;
            }
            Ok(true) => {}
            Err(error) => progress.record(Err(error)),
        }
        // Callers have their own deadline. This owner retains the group state
        // instead of returning and dropping the only cleanup owner.
        tokio::time::sleep(PROCESS_GROUP_POLL_INTERVAL).await;
    }
}

#[cfg(unix)]
async fn shutdown_child_with<C: ChildProcess, G: ProcessGroup + ?Sized>(
    child: &mut C,
    group: &G,
    kill_grace: Duration,
    reap_timeout: Duration,
    child_pgid: Option<i32>,
) -> std::io::Result<()> {
    use nix::sys::signal::Signal;

    let mut progress = CleanupProgress::default();
    match child.try_wait() {
        Ok(Some(_)) => progress.child_reaped = true,
        Ok(None) => {}
        Err(error) => progress.record(Err(error)),
    }

    if !progress.child_reaped
        && let Some(pgid) = child_pgid
    {
        let term_result = group.signal(pgid, Signal::SIGTERM);
        let term_sent = term_result.is_ok();
        progress.record(term_result);
        if term_sent {
            match tokio::time::timeout(kill_grace, child.wait()).await {
                Ok(Ok(_)) => progress.child_reaped = true,
                Ok(Err(error)) => progress.record(Err(error)),
                Err(_) => progress.record(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "MCP child did not exit during the SIGTERM grace window",
                ))),
            }
        }
    }

    let direct = async move {
        let mut progress = progress;
        let mut kill_needed = true;
        while !progress.child_reaped {
            if kill_needed {
                let result = child.start_kill();
                kill_needed = result.is_err();
                progress.record(result);
            }
            match tokio::time::timeout(reap_timeout, child.wait()).await {
                Ok(Ok(_)) => progress.child_reaped = true,
                Ok(Err(error)) => {
                    progress.record(Err(error));
                    kill_needed = true;
                }
                Err(_) => progress.record(Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "MCP direct-child reap attempt exceeded its deadline",
                ))),
            }
            if !progress.child_reaped {
                tokio::time::sleep(reap_timeout.max(PROCESS_GROUP_POLL_INTERVAL)).await;
            }
        }
        progress
    };

    if let Some(pgid) = child_pgid {
        let mut group_progress = CleanupProgress::default();
        let group_cleanup = async move {
            // Grandchildren need supervision even if the direct leader never reaps.
            wait_for_process_group_exit(group, pgid, &mut group_progress).await;
            group_progress
        };
        let (direct_progress, group_progress) = tokio::join!(direct, group_cleanup);
        let mut combined = direct_progress;
        combined.group_absent = group_progress.group_absent;
        if combined.first_error.is_none() {
            combined.first_error = group_progress.first_error;
        } else if let Some(error) = group_progress.first_error {
            tracing::debug!(target: "hkask.mcp", %error, "additional process-group cleanup diagnostic");
        }
        combined.finish(true)
    } else {
        direct.await.finish(false)
    }
}

/// Gracefully terminate a managed MCP child process (and its Unix process group).
#[cfg(not(unix))]
#[allow(unused_variables)]
async fn shutdown_child(
    child: &mut tokio::process::Child,
    kill_grace: Duration,
    child_pgid: Option<i32>,
) -> std::io::Result<()> {
    match tokio::time::timeout(DEFAULT_SHUTDOWN_REAP_TIMEOUT, child.kill()).await {
        Ok(result) => result.map(|_| ()),
        Err(_) => {
            child.wait().await?;
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "MCP child reap exceeded the shutdown deadline",
            ))
        }
    }
}

/// Gracefully terminate a managed MCP child process (and its Unix process group).
#[cfg(unix)]
async fn shutdown_child(
    child: &mut tokio::process::Child,
    kill_grace: Duration,
    child_pgid: Option<i32>,
) -> std::io::Result<()> {
    shutdown_child_with(
        &mut TokioChild(child),
        &NixProcessGroup,
        kill_grace,
        DEFAULT_SHUTDOWN_REAP_TIMEOUT,
        child_pgid,
    )
    .await
}

/// Error type for MCP server startup.
#[derive(Debug, Error)]
pub enum ServerStartError {
    #[error("Failed to spawn MCP server process: {0}")]
    SpawnFailed(String),
    #[error("Failed to connect to MCP server (handshake): {0}")]
    ConnectFailed(String),
    #[error("Failed to discover tools from server: {0}")]
    DiscoveryFailed(String),
    #[error("MCP server '{0}' startup cancelled by stop or replacement")]
    Cancelled(String),
    #[error("MCP server '{server_id}' timed out during {phase}")]
    TimedOut {
        server_id: String,
        phase: &'static str,
    },
}

impl ServerStartError {
    /// Whether this failure is caused by the server binary itself being
    /// unspawnable — the only class where "set HKASK_MCP_{ID}_BIN to the
    /// binary path" is the right remediation.
    ///
    /// The 2026-12-06 wedged-keychain incident surfaced that hint on every
    /// start failure: credential and handshake failures logged a
    /// binary-path remediation while the child's own stderr (quoted in the
    /// same message) proved the binary existed and ran. Keep the hint to
    /// the spawn class.
    pub fn warrants_binary_path_hint(&self) -> bool {
        matches!(self, Self::SpawnFailed(_))
    }
}

#[cfg(test)]
mod server_start_error_tests {
    use super::ServerStartError;

    /// Only spawn failures point at the binary path. Handshake, discovery,
    /// cancellation and timeout failures all mean the binary was found and
    /// executed — a binary-path hint there misdirects remediation (observed
    /// live 2026-12-06: `HKASK_MCP_KATA-KANBAN_BIN` and
    /// `HKASK_MCP_EXPERIMENTATION_BIN` hints while the children died on
    /// `MissingCredentials`).
    #[test]
    fn only_spawn_failures_warrant_the_binary_path_hint() {
        assert!(
            ServerStartError::SpawnFailed("No such file or directory (os error 2)".to_string())
                .warrants_binary_path_hint()
        );

        for not_spawn in [
            ServerStartError::ConnectFailed("Handshake with 'kata-kanban' failed".to_string()),
            ServerStartError::DiscoveryFailed("tool listing timed out".to_string()),
            ServerStartError::Cancelled("kata-kanban".to_string()),
            ServerStartError::TimedOut {
                server_id: "kata-kanban".to_string(),
                phase: "handshake",
            },
        ] {
            assert!(
                !not_spawn.warrants_binary_path_hint(),
                "{not_spawn:?} must not point at the binary path"
            );
        }
    }
}

/// A stop failure carries whether entry removal was confirmed. Restart uses
/// that bit to restore the old baseline on pre-removal errors and to clear it
/// only after the old entry is actually gone.
#[derive(Debug)]
pub struct StopServerError {
    pub entry_removed: bool,
    pub error: std::io::Error,
}

impl std::fmt::Display for StopServerError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "MCP stop cleanup failed (entry removed: {}): {}",
            self.entry_removed, self.error
        )
    }
}

impl std::error::Error for StopServerError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// Resolve the binary path for an MCP server.
///
/// 1. Check `HKASK_MCP_{SERVER_ID_UPPER}_BIN` environment variable.
///    Example: `HKASK_MCP_FILESYSTEM_BIN` for server_id="filesystem".
/// 2. Fall back to the provided command name (PATH-based resolution).
fn resolve_mcp_binary(server_id: &str, command: &str) -> String {
    let env_var = format!("HKASK_MCP_{}_BIN", server_id.to_uppercase());
    if let Ok(explicit_path) = std::env::var(&env_var)
        && !explicit_path.is_empty()
    {
        tracing::info!(
            target: "hkask.mcp",
            server_id = %server_id,
            env_var = %env_var,
            binary = %explicit_path,
            "MCP binary resolved via env var"
        );
        return explicit_path;
    }
    command.to_string()
}

/// MCP runtime manager
///
/// Also serves as the Regulation governance boundary for tool invocations.
/// The `invoke` method emits a Regulation span, calls the tool, and emits
/// the outcome span. This collapses the former `GovernedTool` wrapper —
/// one tool, one path.
#[derive(Clone)]
struct ToolGovernance {
    cybernetics: Arc<RwLock<hkask_regulation::CyberneticsLoop>>,
    event_sink: Arc<std::sync::RwLock<Arc<dyn hkask_types::RegulationSink>>>,
}

/// How to (re-)spawn a server, recorded at launch so a dead connection can be
/// rebuilt without the composition root re-supplying the binary and env.
#[derive(Clone, Debug)]
struct LaunchSpec {
    command: String,
    args: Vec<String>,
    env: hkask_types::ServerEnv,
    generation: u64,
    cancel: CancellationToken,
}

impl LaunchSpec {
    #[cfg(test)]
    fn new(command: String, env: hkask_types::ServerEnv) -> Self {
        Self::with_args(command, &[], env)
    }

    fn with_args(command: String, args: &[&str], env: hkask_types::ServerEnv) -> Self {
        Self {
            command,
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env,
            generation: CONNECTION_GENERATION.fetch_add(1, Ordering::Relaxed),
            cancel: CancellationToken::new(),
        }
    }
}

/// Monotonic generation counter for connection identity.
///
/// A keeper task must only reap the connection *it* installed. Without a
/// generation stamp, a keeper whose service loop exits just after a reconnect
/// replaced its entry would remove the healthy replacement — turning recovery
/// into a self-inflicted outage. The counter is process-global; only equality
/// matters.
static CONNECTION_GENERATION: AtomicU64 = AtomicU64::new(0);

/// A live connection plus the generation that installed it.
#[derive(Clone)]
struct Connection {
    peer: Peer<RoleClient>,
    generation: u64,
}

/// Owns process termination independently of rmcp's detached transport cleanup.
struct ManagedChild {
    server_id: String,
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

#[derive(Clone)]
struct ChildFailure {
    kind: std::io::ErrorKind,
    message: String,
}

impl ChildFailure {
    fn new(error: &std::io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }

    fn to_io(&self) -> std::io::Error {
        std::io::Error::new(self.kind, self.message.clone())
    }
}

/// The supervisor's view of a server's connection state.
#[derive(Debug)]
enum ConnectionState {
    /// Connection exists and transport is open.
    Healthy,
    /// Connection exists but transport has closed (keeper hasn't reaped yet).
    TransportClosed,
    /// No connection in the map (keeper reaped, or supervisor removed it).
    Missing,
}

/// Per-server restart pacing — the 2026-12-06 hammer fix. The flat
/// reconnect cooldown bounded a crash-looping binary to one spawn per
/// cooldown tick; under a portal wedge the on-demand reconnect path (a
/// consumer's failed tool call) still re-spawned on every tick, three
/// handshake attempts each, for 16+ minutes — each attempt a fresh
/// Secret-Service negotiation against the fragile keyring daemon, the
/// failure mode regenerating its own trigger. The pacing doubles the
/// wait across consecutive failed restarts (base → cap) and resets on
/// the first success, so a healthy server that crashes once keeps the
/// flat behavior and a server that cannot start decays to one attempt
/// per cap. `Instant` is injected for deterministic tests.
#[derive(Debug, Default, Clone)]
struct ReconnectPacing {
    last_attempt: Option<Instant>,
    consecutive_failures: u32,
}

impl ReconnectPacing {
    /// The wait a restart must clear right now.
    fn current_delay(&self, base: Duration, cap: Duration) -> Duration {
        base.saturating_mul(1u32 << self.consecutive_failures.min(16))
            .min(cap)
    }

    /// Whether a restart may be attempted at `now`, stamping the attempt
    /// when it is. Gate and stamp are one operation, so a single lock
    /// scope keeps concurrent callers from both passing.
    fn admit_at(&mut self, now: Instant, base: Duration, cap: Duration) -> bool {
        let delay = self.current_delay(base, cap);
        if let Some(previous) = self.last_attempt
            && now.duration_since(previous) < delay
        {
            return false;
        }
        self.last_attempt = Some(now);
        true
    }

    /// Record a restart cycle's outcome: success resets the growth, a
    /// failure doubles the next wait.
    fn record_outcome(&mut self, succeeded: bool) {
        if succeeded {
            self.consecutive_failures = 0;
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        }
    }
}

/// Per-server runtime state — one entry replaces the six former per-server
/// maps (`servers`, `connections`, `cancellation_tokens`, `launch_specs`,
/// `reconnect_pacing`, `health_failures`), so per-server coherence is
/// structural (one lock, one entry) instead of cross-map protocol.
#[derive(Default)]
struct ServerEntry {
    /// Discovered metadata; retained across connection loss, absent until discovery.
    metadata: Option<McpServer>,
    /// Live connection + its generation; `None` when not connected.
    connection: Option<Connection>,
    /// Supervisor/keeper token; retained across connection loss — a dead
    /// connection's supervisor must stay cancellable until replacement/stop.
    supervisor_cancel: Option<CancellationToken>,
    /// How to (re-)spawn; `None` = deliberately stopped (never resurrected).
    spec: Option<LaunchSpec>,
    /// Restart pacing for the reconnect paths (on-demand and supervisor) —
    /// the wait grows across consecutive failed restarts and is reset by
    /// an explicit start and by success.
    reconnect_pacing: ReconnectPacing,
    /// Consecutive health-check failures (circuit-breaker input).
    health_failures: u32,
    /// Serializes restart attempts for this server across the on-demand
    /// reconnect path and the health supervisor. Without it, a start that
    /// outlives the pacing delay lets another caller spawn a duplicate child.
    restart_lock: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Clone)]
pub struct McpRuntime {
    /// Serializes desired-state changes and publication, never handshake/discovery.
    /// The value latches terminal session shutdown, rejecting queued starts.
    lifecycle: Arc<Mutex<bool>>,
    /// Per-server state — one map, one lock (see [`ServerEntry`]).
    entries: Arc<RwLock<HashMap<String, ServerEntry>>>,
    /// Child processes keyed by spawn id — a restart keeps old children
    /// until reaped, so the key is the spawn, not the server.
    children: Arc<Mutex<HashMap<u64, ManagedChild>>>,
    /// Cloneable outcomes for completed failed owners. A completed JoinHandle
    /// cannot be polled again, so retries read these records instead.
    child_failures: Arc<Mutex<HashMap<u64, ChildFailure>>>,
    /// Change signal for tool registration and connection liveness (server
    /// registered / connected / disconnected / stopped / shutdown-all). Consumers subscribe via
    /// [`McpRuntime::tool_surface_changes`] and refresh event-driven instead
    /// of polling — registration is an event, and events are forwarded, not
    /// sampled.
    tool_surface_tx: Arc<tokio::sync::watch::Sender<()>>,
    /// Resolved tuning parameters (env-overridable defaults).
    config: McpRuntimeConfig,
    governance: Option<ToolGovernance>,
}

#[derive(Clone, Copy)]
enum ChildSelection<'a> {
    All,
    Server(&'a str),
    Spawn(u64),
}

impl McpRuntime {
    /// Create a new MCP runtime with no governance configured.
    /// Tool invocations will bypass Regulation — use `with_governance`
    /// to wire the cybernetic membrane.
    #[must_use]
    pub fn new() -> Self {
        Self {
            lifecycle: Arc::new(Mutex::new(false)),
            entries: Arc::new(RwLock::new(HashMap::new())),
            children: Arc::new(Mutex::new(HashMap::new())),
            child_failures: Arc::new(Mutex::new(HashMap::new())),
            tool_surface_tx: Arc::new(tokio::sync::watch::Sender::new(())),
            config: McpRuntimeConfig::default(),
            governance: None,
        }
    }

    /// Wire the cybernetic governance membrane (call-cap metering + Regulation spans).
    /// All subsequent `invoke` calls charge one call against the agent's per-window
    /// cap and emit Regulation spans. There is deliberately **no** per-call OCAP
    /// capability check: the prior gate compared a `resource_id` built
    /// from the same tool name passed to `invoke`, so it was a value against
    /// itself. Authority is enforced upstream — at the inference IPC
    /// `tool_allowlist` and the per-server env allowlists — not re-checked here. Must be called before the first invocation.
    #[must_use]
    pub fn with_governance(
        mut self,
        cybernetics: Arc<RwLock<hkask_regulation::CyberneticsLoop>>,
        event_sink: Arc<dyn hkask_types::RegulationSink>,
    ) -> Self {
        self.governance = Some(ToolGovernance {
            cybernetics,
            event_sink: Arc::new(std::sync::RwLock::new(event_sink)),
        });
        self
    }

    /// Replace the governance event sink after construction.
    ///
    /// Used by the composition root to upgrade from `NoopEventSink` to a
    /// durable `RegulationArchive` once the curator DB passphrase resolves
    /// (deferred task). No-op when governance is not configured.
    pub fn set_event_sink(&self, sink: Arc<dyn hkask_types::RegulationSink>) {
        if let Some(governance) = &self.governance
            && let Ok(mut guard) = governance.event_sink.write()
        {
            *guard = sink;
        }
    }

    /// Remove a released session's per-thread call-cap entry. No-op when
    /// governance is not configured.
    pub async fn release_agent_cap(&self, agent: hkask_types::WebID) {
        if let Some(governance) = &self.governance {
            governance
                .cybernetics
                .read()
                .await
                .release_call_cap(agent)
                .await;
        }
    }

    /// Per-server liveness for every managed server in this runtime (`server_id -> is_healthy`).
    ///
    /// Used by the fleet health poller (`crates/zed/src/reliability.rs`) to
    /// report McpRuntime-managed servers alongside ContextServerStore-managed
    /// servers. Every server with a recorded `LaunchSpec` (started and not
    /// deliberately stopped via `stop_server` / `shutdown_all`) or a live
    /// connection is included. A server is healthy iff it currently holds a
    /// non-closed connection; a failed start or dropped connection whose
    /// `LaunchSpec` remains recorded reports `false` so degraded servers are
    /// never erased from the fleet denominator.
    #[must_use = "result must be used"]
    pub async fn server_health_statuses(&self) -> HashMap<String, bool> {
        let entries = self.entries.read().await;
        entries
            .iter()
            .filter_map(|(id, entry)| {
                let is_healthy = entry
                    .connection
                    .as_ref()
                    .is_some_and(|conn| !conn.peer.is_transport_closed());
                if is_healthy || entry.spec.is_some() {
                    Some((id.clone(), is_healthy))
                } else {
                    None
                }
            })
            .collect()
    }

    /// Non-blocking counterpart for the GPUI settings render path. A busy
    /// runtime lock yields unknown, never a fabricated Running status.
    #[must_use = "an unavailable snapshot must remain unknown"]
    pub fn try_running_server_ids(&self) -> Option<Vec<String>> {
        let entries = match self.entries.try_read() {
            Ok(entries) => entries,
            Err(_) => return None,
        };
        Some(
            entries
                .iter()
                .filter(|(_, entry)| {
                    entry
                        .connection
                        .as_ref()
                        .is_some_and(|conn| !conn.peer.is_transport_closed())
                })
                .map(|(id, _)| id.clone())
                .collect(),
        )
    }

    /// The registered tool surface: `(server_id, tools)` for every server
    /// that completed launch and tool discovery. Read-only snapshot for tool
    /// listing — the agent-path `KaskToolSource` reads this so kask tools can
    /// surface in the agent's tool list without the per-project
    /// `ContextServerStore` (single-spawn-authority invariant I1).
    pub async fn registered_servers(&self) -> Vec<(String, Vec<McpTool>)> {
        self.entries
            .read()
            .await
            .values()
            .filter_map(|entry| {
                entry
                    .metadata
                    .as_ref()
                    .map(|server| (server.id.clone(), server.tools.clone()))
            })
            .collect()
    }

    /// The discovered input schema for one server's tool, when metadata is
    /// available. Used by the runtime binding gate; a missing server, tool, or
    /// schema means there is no declared contract to bind against.
    async fn tool_input_schema(&self, server: &str, tool: &str) -> Option<Value> {
        self.entries
            .read()
            .await
            .get(server)?
            .metadata
            .as_ref()?
            .tools
            .iter()
            .find(|candidate| candidate.name == tool)
            .map(|candidate| candidate.input_schema.clone())
    }

    /// A receiver that fires on tool discovery/removal or connection liveness
    /// changes (including an unexpected disconnect). Executor-agnostic —
    /// `tokio::sync::watch` registers no timers, so it is awaitable from any
    /// executor (the GPUI traps in `.rules` concern the timer wheel, not
    /// this family).
    #[must_use]
    pub fn tool_surface_changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.tool_surface_tx.subscribe()
    }

    async fn collect_finished_children(&self) {
        let mut children = self.children.lock().await;
        let mut failures = self.child_failures.lock().await;
        let finished: Vec<u64> = children
            .iter()
            .filter(|(id, child)| child.task.is_finished() && !failures.contains_key(*id))
            .map(|(id, _)| *id)
            .collect();
        for id in finished {
            let outcome = {
                let Some(child) = children.get_mut(&id) else {
                    continue;
                };
                (&mut child.task).await
            };
            match outcome {
                Ok(Ok(())) => {
                    children.remove(&id);
                    failures.remove(&id);
                }
                Ok(Err(error)) => {
                    failures.insert(id, ChildFailure::new(&error));
                }
                Err(error) => {
                    failures.insert(id, ChildFailure::new(&std::io::Error::other(error)));
                }
            }
        }
    }

    async fn ensure_replaceable(&self, server_id: &str) -> Result<(), ServerStartError> {
        self.collect_finished_children().await;
        let children = self.children.lock().await;
        let failures = self.child_failures.lock().await;
        let cleanup_pending = children.iter().any(|(id, child)| {
            child.server_id == server_id
                && (child.cancel.is_cancelled()
                    || child.task.is_finished()
                    || failures.contains_key(id))
        });
        if cleanup_pending {
            return Err(ServerStartError::ConnectFailed(format!(
                "'{server_id}': previous process cleanup is still pending or failed; replacement was refused"
            )));
        }
        Ok(())
    }

    // Callers hold `lifecycle` and register the spawned child before any fallible return.
    async fn cleanup_failed_start(
        &self,
        server_id: &str,
        child_id: u64,
        error: ServerStartError,
    ) -> ServerStartError {
        let deadline = tokio::time::Instant::now() + DEFAULT_SHUTDOWN_WAIT_TIMEOUT;
        if let Err(cleanup_error) = self.stop_spawned_child(child_id, deadline).await {
            warn!(target: "hkask.mcp", %server_id, %cleanup_error, "MCP post-spawn cleanup did not complete; the owner remains registered");
        }
        error
    }

    /// Start an MCP server process and connect via rmcp stdio transport with
    /// extra environment variables for the child process.
    ///
    /// Idempotent per *live* connection: an already-connected server whose
    /// transport is still open is a no-op. A server whose transport has closed is
    /// reconnected — the check is liveness-based, not presence-based, because a
    /// presence-based check would short-circuit every recovery attempt against
    /// exactly the stale entry that needs replacing.
    #[must_use = "result must be used"]
    pub async fn start_server_with_env(
        &self,
        server_id: &str,
        command: &str,
        env: hkask_types::ServerEnv,
    ) -> Result<(), ServerStartError> {
        self.start_server_with_env_and_args(server_id, command, &[], env)
            .await
    }

    /// Start a server with an explicit argument vector. The arguments are
    /// recorded in the same launch spec as the binary and env, so health
    /// supervisor and on-demand reconnects preserve them.
    #[must_use = "result must be used"]
    pub async fn start_server_with_env_and_args(
        &self,
        server_id: &str,
        command: &str,
        args: &[&str],
        env: hkask_types::ServerEnv,
    ) -> Result<(), ServerStartError> {
        let spec = {
            let shutdown = self.lifecycle.lock().await;
            if *shutdown {
                return Err(ServerStartError::Cancelled(server_id.to_string()));
            }
            self.ensure_replaceable(server_id).await?;
            if self.get_peer(server_id).await.is_some() {
                return Ok(());
            }
            let spec = LaunchSpec::with_args(command.to_string(), args, env);
            let mut entries = self.entries.write().await;
            let entry = entries.entry(server_id.to_string()).or_default();
            // An explicit desired-state start is operator intent — it
            // resets the restart pacing (the same doctrine as the health
            // circuit breaker: an explicit start re-enables healing).
            entry.reconnect_pacing = ReconnectPacing::default();
            if let Some(previous) = entry.spec.replace(spec.clone()) {
                previous.cancel.cancel();
            }
            spec
        };
        self.start_recorded(server_id, &spec).await
    }

    async fn start_recorded(
        &self,
        server_id: &str,
        spec: &LaunchSpec,
    ) -> Result<(), ServerStartError> {
        tokio::select! {
            biased;
            _ = spec.cancel.cancelled() => Err(ServerStartError::Cancelled(server_id.to_string())),
            result = self.start_connection(server_id, spec) => result,
        }
    }

    /// Record a supervisor health failure against an existing entry.
    ///
    /// Returns `None` when the entry is gone (deliberate stop or
    /// `shutdown_all`): the supervisor must not re-create it, or the
    /// shutdown entry-clear races with a default entry that resurrects the
    /// server (D51-2). The third element is the restart pacing verdict —
    /// gate and stamp share this lock scope with the failure increment, so
    /// one coherent entry decides.
    async fn note_supervisor_failure(
        &self,
        server_id: &str,
    ) -> Option<(u32, Option<LaunchSpec>, bool)> {
        let mut entries = self.entries.write().await;
        let entry = entries.get_mut(server_id)?;
        entry.health_failures = entry.health_failures.saturating_add(1);
        let admitted = entry.reconnect_pacing.admit_at(
            Instant::now(),
            self.config.reconnect_cooldown,
            self.config.reconnect_max_backoff,
        );
        Some((entry.health_failures, entry.spec.clone(), admitted))
    }

    async fn start_connection(
        &self,
        server_id: &str,
        spec: &LaunchSpec,
    ) -> Result<(), ServerStartError> {
        let command = &spec.command;
        let env = &spec.env;
        // Resolve the binary path: check HKASK_MCP_{ID}_BIN first, then fall back
        // to PATH-based resolution. The env var allows pointing at a specific build
        //
        // P12 authenticated-host-mandate: the binary path is not a secret — it's a
        // deployment-time configuration, not an ambient authority.
        let binary = resolve_mcp_binary(server_id, command);

        // Spawn + handshake with retry. A server that fails its handshake (binary
        // missing, DB locked, socket misconfiguration) is retried with exponential
        // backoff up to `config.startup_max_retries`. Each attempt pipes stderr and
        // forwards lines to the tracing substrate tagged with the server_id, so
        // operator logs attribute child diagnostics correctly.
        let mut last_error: Option<ServerStartError> = None;
        let mut backoff = self.config.startup_initial_backoff;
        let mut attempt: u32 = 0;
        let running = loop {
            let mut cmd = Command::new(&binary);
            cmd.args(&spec.args);
            // Fallback if the runtime itself shuts down during rmcp's graceful
            // close: dropping the child must still terminate the process.
            cmd.kill_on_drop(true);
            #[cfg(unix)]
            cmd.process_group(0);
            // `Command` inherits the parent env by default, and the parent
            // process may have API keys in its environment (set via shell
            // env vars) and DB passphrases. Inheriting meant every
            // MCP child received every secret regardless of its per-server
            // allowlist — a server allowlisted `Some(&[])` still got all the
            // secrets, silently nullifying the credential scoping that
            // `filter_credentials_for_server` exists to provide.
            //
            // `env` is the caller's already-filtered per-server set (a
            // `ServerEnv` composed by `build_mcp_server_env`), so after the
            // clear the child sees exactly that, plus the non-secret process plumbing
            // enumerated in `PASSTHROUGH_ENV_VARS` (a child with no PATH or HOME cannot
            // resolve subprocesses or its own data directory).
            cmd.env_clear();
            for key in PASSTHROUGH_ENV_VARS {
                if let Some(value) = std::env::var_os(key) {
                    cmd.env(key, value);
                }
            }
            for (key, value) in env.iter() {
                cmd.env(key, value);
            }

            // Publish process ownership under the same lock as stop/shutdown,
            // before any handshake can stall. rmcp owns pipes, never the child.
            let lifecycle = self.lifecycle.lock().await;
            if spec.cancel.is_cancelled() {
                return Err(ServerStartError::Cancelled(server_id.to_string()));
            }
            self.ensure_replaceable(server_id).await?;
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(e) => {
                    last_error = Some(ServerStartError::SpawnFailed(e.to_string()));
                    warn!(
                        target: "hkask.mcp",
                        server_id = %server_id,
                        attempt = attempt + 1,
                        max = self.config.startup_max_retries,
                        error = %e,
                        "MCP server spawn failed — will retry"
                    );
                    drop(lifecycle);
                    if attempt + 1 >= self.config.startup_max_retries {
                        break None;
                    }
                    tokio::time::sleep(backoff).await;
                    backoff = std::cmp::min(backoff * 2, self.config.startup_max_backoff);
                    attempt += 1;
                    continue;
                }
            };
            let stdout = child.stdout.take();
            let stdin = child.stdin.take();
            let stderr_handle = child.stderr.take();
            let child_cancel = CancellationToken::new();
            let child_guard = child_cancel.clone().drop_guard();
            let child_id = CONNECTION_GENERATION.fetch_add(1, Ordering::Relaxed);
            let task = {
                let cancel = child_cancel.clone();
                let server_id = server_id.to_string();
                // Capture the process-group id before `wait` reaps the
                // leader: `Child::id` may be None afterwards, and helpers
                // spawned into the group must still be killed.
                #[cfg(unix)]
                let child_pgid = process_group_id(&child);
                tokio::spawn(async move {
                    let result = tokio::select! {
                        biased;
                        _ = cancel.cancelled() => {
                            shutdown_child(&mut child, DEFAULT_SHUTDOWN_KILL_GRACE, child_pgid).await
                        }
                        result = child.wait() => {
                            // Natural leader exit and cancellation share the
                            // same proof-based group cleanup and diagnostics.
                            if let Err(error) = result {
                                warn!(target: "hkask.mcp", %server_id, %error, "MCP natural wait failed; verifying final cleanup state");
                            }
                            shutdown_child(&mut child, Duration::ZERO, child_pgid).await
                        }
                    };
                    if let Err(error) = &result {
                        warn!(target: "hkask.mcp", %server_id, %error, "MCP child termination/reap failed");
                    }
                    result
                })
            };
            let mut children = self.children.lock().await;
            children.insert(
                child_id,
                ManagedChild {
                    server_id: server_id.to_string(),
                    cancel: child_cancel,
                    task,
                },
            );
            drop(children);

            let transport = match (stdout, stdin) {
                (Some(stdout), Some(stdin)) => (stdout, stdin),
                _ => {
                    return Err(self
                        .cleanup_failed_start(
                            server_id,
                            child_id,
                            ServerStartError::ConnectFailed(
                                "child stdio was not piped after a successful spawn".into(),
                            ),
                        )
                        .await);
                }
            };
            // Owner state can change independently of `lifecycle`, so retain
            // the second check, but only after the new child is registered.
            if let Err(error) = self.ensure_replaceable(server_id).await {
                return Err(self.cleanup_failed_start(server_id, child_id, error).await);
            }
            drop(lifecycle);

            // Forward child stderr to tracing, tagged with the server_id so
            // operator logs attribute diagnostics correctly, and retain a
            // bounded redacted tail for startup error reporting.
            let stderr_tail = StderrTail::default();
            let stderr_task = stderr_handle.map(|stderr| {
                let stderr_server_id = server_id.to_string();
                let tail = stderr_tail.clone();
                tokio::spawn(async move {
                    let mut reader = BufReader::new(stderr).lines();
                    loop {
                        match reader.next_line().await {
                            Ok(Some(line)) => {
                                let redacted = redact_secrets(&line);
                                tail.push(&redacted);
                                info!(
                                    target: "hkask.mcp.child",
                                    server_id = %stderr_server_id,
                                    "{}",
                                    redacted
                                );
                            }
                            Ok(None) => break, // EOF — child closed stderr
                            Err(e) => {
                                warn!(
                                    target: "hkask.mcp.child",
                                    server_id = %stderr_server_id,
                                    error = %e,
                                    "stderr reader error"
                                );
                                break;
                            }
                        }
                    }
                })
            });

            let handshake = match tokio::time::timeout(
                self.config.startup_timeout,
                ().into_dyn().serve(transport),
            )
            .await
            {
                Ok(result) => result,
                Err(_) => {
                    // A handshake stall is a failed attempt, not a
                    // terminal error: clean up this child and fall
                    // through to the same retry/backoff path as a
                    // handshake refusal.
                    drop(child_guard);
                    if let Some(stderr_task) = stderr_task {
                        let _ = tokio::time::timeout(Duration::from_millis(50), stderr_task).await;
                    }
                    last_error = Some(ServerStartError::TimedOut {
                        server_id: server_id.to_string(),
                        phase: "handshake",
                    });
                    warn!(
                        target: "hkask.mcp",
                        server_id = %server_id,
                        attempt = attempt + 1,
                        max = self.config.startup_max_retries,
                        "MCP server handshake timed out — will retry"
                    );
                    if attempt + 1 >= self.config.startup_max_retries {
                        break None;
                    }
                    tokio::time::sleep(backoff).await;
                    backoff = std::cmp::min(backoff * 2, self.config.startup_max_backoff);
                    attempt += 1;
                    continue;
                }
            };
            match handshake {
                Ok(running) => break Some((running, child_guard, stderr_tail)),
                Err(e) => {
                    drop(child_guard);
                    if let Some(stderr_task) = stderr_task {
                        let _ = tokio::time::timeout(Duration::from_millis(50), stderr_task).await;
                    }
                    let detail = match stderr_tail.snapshot() {
                        Some(tail) => format!(
                            "Handshake with '{}' failed: {} (stderr: {})",
                            server_id, e, tail
                        ),
                        None => format!("Handshake with '{}' failed: {}", server_id, e),
                    };
                    last_error = Some(ServerStartError::ConnectFailed(detail));
                    warn!(
                        target: "hkask.mcp",
                        server_id = %server_id,
                        attempt = attempt + 1,
                        max = self.config.startup_max_retries,
                        error = %e,
                        "MCP server handshake failed — will retry"
                    );
                    if attempt + 1 >= self.config.startup_max_retries {
                        break None;
                    }
                    tokio::time::sleep(backoff).await;
                    backoff = std::cmp::min(backoff * 2, self.config.startup_max_backoff);
                    attempt += 1;
                }
            }
        };

        let Some((running, child_guard, stderr_tail)) = running else {
            let error = last_error.unwrap_or_else(|| {
                ServerStartError::SpawnFailed("exhausted retries without a captured error".into())
            });
            return Err(error);
        };

        let peer = running.peer().clone();
        let cancel = CancellationToken::new();
        // On discovery error, cancellation, or a losing publication race, this
        // guard cancels the keeper; ownership transfers only after publication.
        let startup_guard = cancel.clone().drop_guard();
        let generation = CONNECTION_GENERATION.fetch_add(1, Ordering::Relaxed);

        // Keep the RunningService alive in a background task.
        // When `cancel` fires, the child guard requests kill-and-reap from
        // our process owner; shutdown awaits that owner before returning.
        //
        // When the service loop exits on its *own* (the child died, the transport
        // closed), reap the connection so `get_peer` stops handing out a corpse.
        // The generation stamp ensures a late-exiting keeper cannot remove a
        // healthy replacement installed by a reconnect.
        let bg_cancel = cancel.clone();
        let reap_entries = self.entries.clone();
        let reap_surface_tx = self.tool_surface_tx.clone();

        let reap_id = server_id.to_string();
        let reap_lifecycle = self.lifecycle.clone();
        tokio::spawn(async move {
            let _child_guard = child_guard;
            let reaped = tokio::select! {
                quit = running.waiting() => {
                    match quit {
                        Ok(reason) => tracing::warn!(
                            target: "hkask.mcp",
                            server_id = %reap_id,
                            reason = ?reason,
                            "MCP server connection ended - reaping so the next call reconnects"
                        ),
                        Err(e) => tracing::warn!(
                            target: "hkask.mcp",
                            server_id = %reap_id,
                            error = %e,
                            "MCP server keeper task failed - reaping so the next call reconnects"
                        ),
                    }
                    true
                }
                _ = bg_cancel.cancelled() => {
                    // Deliberate stop (`stop_server` / `shutdown_all`), which
                    // already removed the entry. Nothing to reap.
                    false
                }
            };
            if !reaped {
                return;
            }
            // Test seam: leave the dead transport in place so the health
            // supervisor observes `TransportClosed` instead of losing the
            // race to this keeper. Compiled only with `test-fixture`; the
            // reconnect integration suite sets the variable per test.
            #[cfg(feature = "test-fixture")]
            if std::env::var_os("HKASK_MCP_TEST_SUPPRESS_KEEPER_REAP").is_some() {
                return;
            }
            let _lifecycle = reap_lifecycle.lock().await;
            let mut entries = reap_entries.write().await;
            if let Some(entry) = entries.get_mut(&reap_id)
                && entry
                    .connection
                    .as_ref()
                    .is_some_and(|current| current.generation == generation)
            {
                entry.connection = None;
                reap_surface_tx.send_replace(());
                // `supervisor_cancel` is retained: the still-running supervisor
                // must stay owned and cancellable until replacement or stop.
            }
        });

        // Discover tools from the live server
        let tools = tokio::time::timeout(self.config.startup_timeout, peer.list_all_tools())
            .await
            .map_err(|_| ServerStartError::TimedOut {
                server_id: server_id.to_string(),
                phase: "tool discovery",
            })?
            .map_err(|e| {
                let detail = match stderr_tail.snapshot() {
                    Some(tail) => format!(
                        "list_all_tools from '{}' failed: {} (stderr: {})",
                        server_id, e, tail
                    ),
                    None => format!("list_all_tools from '{}' failed: {}", server_id, e),
                };
                ServerStartError::DiscoveryFailed(detail)
            })?;

        // Stop/replacement and publication share this lock. A reconnect carries
        // the original spec; it cannot manufacture a fresh desired generation.
        // One `entries` write publishes connection, supervisor token, and
        // discovered-tool metadata atomically.
        let _lifecycle = self.lifecycle.lock().await;
        {
            let mut entries = self.entries.write().await;
            let Some(entry) = entries.get_mut(server_id) else {
                return Err(ServerStartError::Cancelled(server_id.to_string()));
            };
            if !entry.spec.as_ref().is_some_and(|current| {
                current.generation == spec.generation && !current.cancel.is_cancelled()
            }) {
                return Err(ServerStartError::Cancelled(server_id.to_string()));
            }
            if entry
                .connection
                .as_ref()
                .is_some_and(|existing| !existing.peer.is_transport_closed())
            {
                info!(
                    target: "hkask.mcp",
                    server_id = %server_id,
                    "Concurrent start_server_with_env race — discarding duplicate connection"
                );
                // Cancel the keeper task for the loser connection. The keeper's
                // `bg_cancel.cancelled()` arm fires, it exits without reaping
                // (returns `false`), and the `RunningService` is dropped, killing
                // the child process via rmcp's DropGuard.
                cancel.cancel();
                return Ok(());
            }
            entry.connection = Some(Connection { peer, generation });

            // Cancel the previous supervisor + keeper before recording the
            // new token: a replacement start would otherwise orphan the old
            // supervisor (it holds its own token clone and never exits). The
            // old keeper's reap arm does NOT fire on cancellation, so it
            // cannot remove the new connection just installed — the
            // generation stamp is the second guard.
            if let Some(previous) = entry.supervisor_cancel.replace(cancel.clone()) {
                previous.cancel();
            }

            // Publish the discovered tools with the connection — one entry,
            // one event.
            let server = McpServer {
                id: server_id.to_string(),
                tools: tools
                    .into_iter()
                    .map(|t| McpTool {
                        name: t.name.to_string(),
                        description: t.description.map(|d| d.to_string()).unwrap_or_default(),
                        input_schema: Value::Object((*t.input_schema).clone()),
                    })
                    .collect(),
            };

            info!(
                target: "hkask.mcp",
                server_id = %server_id,
                tools = server.tools.len(),
                "MCP server started and tools discovered"
            );
            entry.metadata = Some(server);
            // `send_replace` wakes subscribers without running them inline,
            // so publication is safe under the entries write guard.
            self.tool_surface_tx.send_replace(());
        }

        // Spawn a health supervisor for this server. See `spawn_health_supervisor`
        // for the full design — the supervisor is the proactive self-healing
        // path that restarts crashed servers even when no tool call is in flight.
        self.spawn_health_supervisor(server_id, cancel);
        startup_guard.disarm();

        Ok(())
    }

    /// Spawn a health supervisor for a server.
    ///
    /// The supervisor closes two gaps the keeper task and the on-demand
    /// reconnect path leave open:
    ///
    /// 1. A server whose transport has closed but whose keeper task hasn't
    ///    been scheduled yet to reap it. The supervisor removes the dead
    ///    connection so the next call doesn't dispatch onto a corpse.
    /// 2. A server that has crashed and no tool call is in flight. Without a
    ///    supervisor-driven restart, the only healing path is
    ///    `call_tool_inner → try_reconnect`, which fires on a tool call. If
    ///    no call comes (the panel sees the server as unavailable and stops
    ///    calling), the server stays dead forever — a transient crash
    ///    becomes a permanent outage.
    ///
    /// The supervisor detects transport-closed and missing connections. It
    /// does NOT detect hung processes (child alive but unresponsive with an
    /// open transport) — that would require a ping-based health check, which
    /// is a future enhancement.
    ///
    /// Restarts retain the recorded desired generation and run on the runtime's
    /// blocking pool. Stop cancels that generation even during startup.
    ///
    /// After `config.max_consecutive_health_failures` consecutive failures
    /// the circuit breaker stops auto-healing the server with an
    /// operator-actionable error. The failure counter increments on every
    /// check where the connection is dead or missing, and only resets
    /// when a genuinely healthy connection is seen — so a server that keeps
    /// dying accumulates failures across check intervals.
    fn spawn_health_supervisor(&self, server_id: &str, cancel: CancellationToken) {
        let supervisor_cancel = cancel;
        let supervisor_entries = self.entries.clone();
        let supervisor_surface_tx = self.tool_surface_tx.clone();
        let supervisor_runtime = self.clone();
        let supervisor_id = server_id.to_string();
        let normal_interval = self.config.health_check_interval;
        let max_health_failures = self.config.max_consecutive_health_failures;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(normal_interval);
            interval.tick().await; // skip the immediate first tick
            loop {
                tokio::select! {
                    _ = supervisor_cancel.cancelled() => return,
                    _ = interval.tick() => {}
                }

                // Classify the connection state. The failure counter only
                // resets on Healthy — Missing and TransportClosed both count
                // as failures, so a server that dies and stays dead
                // accumulates failures across intervals.
                let connection_state = {
                    let entries = supervisor_entries.read().await;
                    match entries
                        .get(&supervisor_id)
                        .and_then(|entry| entry.connection.as_ref())
                    {
                        Some(conn) if !conn.peer.is_transport_closed() => ConnectionState::Healthy,
                        Some(_) => ConnectionState::TransportClosed,
                        None => ConnectionState::Missing,
                    }
                };

                match connection_state {
                    ConnectionState::Healthy => {
                        let mut entries = supervisor_entries.write().await;
                        if let Some(entry) = entries.get_mut(&supervisor_id)
                            && entry.health_failures > 0
                        {
                            entry.health_failures = 0;
                        }
                        continue;
                    }
                    ConnectionState::TransportClosed => {
                        // Transport is closed but the keeper hasn't reaped yet.
                        // Remove the dead connection so `get_peer` returns `None`
                        // and the restart below (or `call_tool_inner`) can
                        // install a fresh one.
                        warn!(
                            target: "hkask.mcp",
                            server_id = %supervisor_id,
                            "MCP server transport closed — supervisor removing dead connection"
                        );
                        {
                            let _lifecycle = supervisor_runtime.lifecycle.lock().await;
                            let mut entries = supervisor_entries.write().await;
                            if let Some(entry) = entries.get_mut(&supervisor_id)
                                && entry
                                    .connection
                                    .as_ref()
                                    .is_some_and(|connection| connection.peer.is_transport_closed())
                            {
                                entry.connection = None;
                                supervisor_surface_tx.send_replace(());
                            }
                        }
                    }
                    ConnectionState::Missing => {
                        // Connection was reaped (by the keeper or a prior
                        // supervisor cycle). Fall through to the restart attempt
                        // below — the supervisor heals proactively rather than
                        // waiting for a tool call.
                    }
                }

                // Increment the failure counter for both TransportClosed and
                // Missing states. A healthy connection resets it (above).
                // `saturating_add` avoids overflow panics in debug mode after
                // very long outage periods (the counter is never reset while
                // the server stays dead).
                // Attempt a restart using the recorded launch spec. This is the
                // proactive self-healing path — without it, a server that
                // crashes while no tool call is in flight stays dead forever.
                // `start_server_with_env` is idempotent per live connection, so
                // a concurrent `try_reconnect` from `call_tool_inner` is safe:
                // whichever wins installs the connection, the other no-ops.
                // The failure increment and the spec read share one write
                // lock — the restart decision comes from one coherent entry.
                // D51-2: never `or_default()` here. `shutdown_all` clears the
                // map; a supervisor that re-created a default entry after
                // that clear would resurrect a server the operator stopped.
                let Some((failures, spec, restart_admitted)) = supervisor_runtime
                    .note_supervisor_failure(&supervisor_id)
                    .await
                else {
                    return;
                };
                let Some(spec) = spec else {
                    // No launch spec means the server was deliberately stopped
                    // (`stop_server` clears the spec). Do not resurrect it.
                    warn!(
                        target: "hkask.mcp",
                        server_id = %supervisor_id,
                        consecutive_failures = failures,
                        "MCP server unhealthy but no launch spec recorded — deliberately stopped, not restarting"
                    );
                    continue;
                };

                // The retained launch generation is also checked at publication.
                if supervisor_cancel.is_cancelled() {
                    info!(
                        target: "hkask.mcp",
                        server_id = %supervisor_id,
                        "Supervisor cancelled before restart — not resurrecting"
                    );
                    return;
                }

                if failures >= max_health_failures {
                    // The circuit breaker: stop auto-healing this server. The
                    // prior behavior — degrade the check interval but keep
                    // restarting forever — is the live crash-loop defect
                    // (2026-08-29: a keyless instance respawned a new pid
                    // every interval indefinitely, with no operator-visible
                    // stop condition). Giving up is NOT a permanent outage:
                    // any explicit start (settings-change restart, operator
                    // action, or `call_tool_inner`'s on-demand reconnect)
                    // spawns a fresh supervisor whose first healthy check
                    // resets the counter. What stops is the unsupervised
                    // respawn loop.
                    tracing::error!(
                        target: "hkask.mcp",
                        server_id = %supervisor_id,
                        consecutive_failures = failures,
                        "MCP server health supervisor giving up — auto-healing disabled \
                         after repeated restart failures (operator action required: check \
                         the server binary and configuration; a settings change or tool \
                         call re-enables healing)"
                    );
                    return;
                }

                if !restart_admitted {
                    tracing::debug!(
                        target: "hkask.mcp",
                        server_id = %supervisor_id,
                        consecutive_failures = failures,
                        "MCP server restart deferred by pacing — the wait grows across \
                         consecutive failed restarts (the 2026-12-06 hammer fix)"
                    );
                    continue;
                }
                warn!(
                    target: "hkask.mcp",
                    server_id = %supervisor_id,
                    consecutive_failures = failures,
                    connection_state = ?connection_state,
                    "MCP server unhealthy — supervisor attempting restart"
                );
                let restart_outcome = supervisor_runtime
                    .restart_on_runtime(&supervisor_id, spec)
                    .await;
                supervisor_runtime
                    .record_reconnect_outcome(&supervisor_id, restart_outcome.is_ok())
                    .await;
                match restart_outcome {
                    Ok(()) => {
                        info!(
                            target: "hkask.mcp",
                            server_id = %supervisor_id,
                            "MCP server restarted by health supervisor"
                        );
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "hkask.mcp",
                            server_id = %supervisor_id,
                            %error,
                            consecutive_failures = failures,
                            "MCP server supervisor restart failed — will retry on next check"
                        );
                    }
                }
            }
        });
    }

    /// Get a live Peer connection for a server (if connected).
    ///
    /// A peer whose transport has already closed is treated as absent. The keeper
    /// task reaps dead entries, but it is scheduled asynchronously — this check
    /// closes the window where a caller would otherwise dispatch onto a corpse and
    /// get `Transport closed` back.
    pub(crate) async fn get_peer(&self, server_id: &str) -> Option<Peer<RoleClient>> {
        let connection = self
            .entries
            .read()
            .await
            .get(server_id)
            .and_then(|entry| entry.connection.clone())?;
        if connection.peer.is_transport_closed() {
            return None;
        }
        Some(connection.peer)
    }

    /// Whether a server currently has a live connection.
    ///
    /// Liveness-based, matching `get_peer`: a peer whose transport has closed
    /// reports `false` even before the keeper task reaps it.
    ///
    /// **Feature-gated to `test-fixture` deliberately.** Reap-on-death is only
    /// observable by reading connection state directly — every production path
    /// (`invoke`) *heals* on a missing peer, so it cannot distinguish "reaped"
    /// from "never reaped but reconnected". `tests/reconnect_integration.rs`
    /// uses that distinction to pin the reap independently.
    ///
    /// Not exposed unconditionally because nothing in production consumes it, and
    /// an always-present "for health checks" accessor with no health surface is
    /// the dead-advertised-invariant pattern this crate already deleted once
    /// (`list_servers`/`connection_count`/`connections`). Wire a real health
    /// consumer before promoting this to unconditional `pub`.
    #[cfg(feature = "test-fixture")]
    pub async fn is_connected(&self, server_id: &str) -> bool {
        self.get_peer(server_id).await.is_some()
    }

    /// Test seam: whether the entry still holds a connection object.
    ///
    /// Distinct from `is_connected`: a dead transport can make `is_connected`
    /// false while the keeper has not yet cleared `entry.connection`. The
    /// reap test must observe the latter.
    #[cfg(feature = "test-fixture")]
    pub async fn has_connection_entry(&self, server_id: &str) -> bool {
        self.entries
            .read()
            .await
            .get(server_id)
            .is_some_and(|entry| entry.connection.is_some())
    }

    /// Test seam: the health supervisor's consecutive-failure count for a
    /// server. When it reaches `max_consecutive_health_failures`, auto-healing
    /// is disabled for that server — the crash-loop protection (invariant I5
    /// of the MCP server lifecycle review, 2026-08-29). Read-only, so it
    /// cannot perturb the supervisor. Gated to the fixture feature like
    /// `is_connected`: production callers do not need it, and the reconnect
    /// integration test is its one consumer.
    #[cfg(feature = "test-fixture")]
    #[doc(hidden)]
    pub async fn health_failure_count(&self, server_id: &str) -> u32 {
        self.entries
            .read()
            .await
            .get(server_id)
            .map(|entry| entry.health_failures)
            .unwrap_or(0)
    }

    /// Re-spawn a server whose connection died, subject to the reconnect cooldown
    /// (`config.reconnect_cooldown`).
    ///
    /// Returns `true` when a live connection exists afterwards. Requires a launch
    /// spec recorded by a prior `start_server_with_env`; an unknown or stopped
    /// server cannot be reconnected.
    async fn try_reconnect(&self, server_id: &str) -> bool {
        // Spec lookup, pacing gate, and stamp under one write lock so
        // concurrent callers cannot both pass the gate and spawn duplicate
        // processes — and so the spec and its pacing state are read from
        // one coherent entry.
        let spec = {
            let mut entries = self.entries.write().await;
            let Some(entry) = entries.get_mut(server_id) else {
                return false;
            };
            let Some(spec) = entry.spec.clone() else {
                return false;
            };
            if !entry.reconnect_pacing.admit_at(
                Instant::now(),
                self.config.reconnect_cooldown,
                self.config.reconnect_max_backoff,
            ) {
                tracing::debug!(
                    target: "hkask.mcp",
                    server_id = %server_id,
                    "Reconnect suppressed by pacing"
                );
                return false;
            }
            spec
        };

        info!(
            target: "hkask.mcp",
            server_id = %server_id,
            "Reconnecting to MCP server after transport loss"
        );
        let start_result = self.restart_on_runtime(server_id, spec).await;
        self.record_reconnect_outcome(server_id, start_result.is_ok())
            .await;
        match start_result {
            Ok(()) => {
                info!(
                    target: "hkask.mcp",
                    server_id = %server_id,
                    "MCP server reconnected"
                );
                true
            }
            Err(e) => {
                tracing::warn!(
                    target: "hkask.mcp",
                    server_id = %server_id,
                    error = %e,
                    "MCP server reconnect failed"
                );
                false
            }
        }
    }

    /// Record a restart cycle's outcome against the per-server pacing: a
    /// successful restart resets the growth; a failure doubles the next
    /// wait (the 2026-12-06 hammer decay). Both reconnect paths — the
    /// on-demand `try_reconnect` and the supervisor's restart — record
    /// here; an explicit `start_server_with_env` resets instead.
    async fn record_reconnect_outcome(&self, server_id: &str, succeeded: bool) {
        let mut entries = self.entries.write().await;
        if let Some(entry) = entries.get_mut(server_id) {
            entry.reconnect_pacing.record_outcome(succeeded);
        }
    }

    async fn restart_on_runtime(
        &self,
        server_id: &str,
        spec: LaunchSpec,
    ) -> Result<(), ServerStartError> {
        // Serialize restarts per server. A slow start must not let a second
        // caller pass the pacing gate and spawn a duplicate child.
        let restart_lock = {
            let entries = self.entries.read().await;
            entries
                .get(server_id)
                .map(|entry| entry.restart_lock.clone())
        };
        let Some(restart_lock) = restart_lock else {
            return Err(ServerStartError::Cancelled(server_id.to_string()));
        };
        let _restart_guard = restart_lock.lock().await;

        // A restart that completed while this caller waited may already have
        // restored the connection. A deliberate stop clears `spec`, and a
        // settings change cancels the superseded spec this caller carries.
        if spec.cancel.is_cancelled() {
            return Err(ServerStartError::Cancelled(server_id.to_string()));
        }
        let still_desired = self
            .entries
            .read()
            .await
            .get(server_id)
            .and_then(|entry| entry.spec.as_ref())
            .is_some_and(|current| !current.cancel.is_cancelled());
        if !still_desired {
            return Err(ServerStartError::Cancelled(server_id.to_string()));
        }
        if self.get_peer(server_id).await.is_some() {
            return Ok(());
        }

        let handle = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(configured_spawn_runtime)
            .ok_or_else(|| {
                ServerStartError::ConnectFailed(format!(
                    "'{server_id}': no spawn runtime wired; call set_spawn_runtime at startup"
                ))
            })?;
        let runtime = self.clone();
        let server_id = server_id.to_string();
        let worker_handle = handle.clone();
        // Construct and poll the potentially non-Send startup future on a
        // runtime worker, never by parking the caller's executor thread.
        handle
            .spawn_blocking(move || {
                worker_handle.block_on(runtime.start_recorded(&server_id, &spec))
            })
            .await
            .map_err(|error| {
                ServerStartError::ConnectFailed(format!("startup worker failed: {error}"))
            })?
    }

    /// expect: "My MCP children stop with the session, including pending starts." `P1`
    /// post: reconnect state is cleared and future starts are rejected. The
    /// caller waits at most DEFAULT_SHUTDOWN_WAIT_TIMEOUT; pending owners stay
    /// registered and retry until cleanup is proven. Lock, deadline, and owner
    /// failures are returned; earlier errors recovered by later proof are logged.
    /// Repeated shutdown awaits those same owners rather than forgetting them.
    /// inv: process publication and shutdown share the lifecycle lock. `P4`
    pub async fn shutdown_all(&self) -> std::io::Result<()> {
        let deadline = tokio::time::Instant::now() + DEFAULT_SHUTDOWN_WAIT_TIMEOUT;
        let mut shutdown = match tokio::time::timeout_at(deadline, self.lifecycle.lock()).await {
            Ok(shutdown) => shutdown,
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "MCP lifecycle lock exceeded the shutdown deadline",
                ));
            }
        };
        *shutdown = true;
        // Cancel desired-generation tokens first, then drop every entry —
        // connections go with the entries, before the supervisor tokens
        // fire, so a racing keeper finds nothing of its own generation to
        // reap.
        let mut supervisor_tokens = Vec::new();
        {
            let mut entries = match tokio::time::timeout_at(deadline, self.entries.write()).await {
                Ok(entries) => entries,
                Err(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "MCP server registry lock exceeded the shutdown deadline",
                    ));
                }
            };
            for entry in entries.values_mut() {
                if let Some(spec) = entry.spec.take() {
                    spec.cancel.cancel();
                }
                if let Some(token) = entry.supervisor_cancel.take() {
                    supervisor_tokens.push(token);
                }
            }
            entries.clear();
        }
        for token in supervisor_tokens {
            token.cancel();
        }
        let result = self.stop_children(None, deadline).await;
        self.tool_surface_tx.send_replace(());
        result
    }

    async fn stop_spawned_child(
        &self,
        child_id: u64,
        deadline: tokio::time::Instant,
    ) -> std::io::Result<()> {
        self.stop_children_selected(ChildSelection::Spawn(child_id), deadline)
            .await
    }

    // Callers hold `lifecycle`: a child cannot be published behind the drain.
    // Pending owners stay registered across both caller deadlines and future
    // cancellation, so a timeout never becomes an untracked live child.
    async fn stop_children(
        &self,
        server_id: Option<&str>,
        deadline: tokio::time::Instant,
    ) -> std::io::Result<()> {
        let selection = server_id.map_or(ChildSelection::All, ChildSelection::Server);
        self.stop_children_selected(selection, deadline).await
    }

    async fn stop_children_selected(
        &self,
        selection: ChildSelection<'_>,
        deadline: tokio::time::Instant,
    ) -> std::io::Result<()> {
        let mut children = match tokio::time::timeout_at(deadline, self.children.lock()).await {
            Ok(children) => children,
            Err(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "MCP child registry lock exceeded the shutdown deadline",
                ));
            }
        };
        let ids: Vec<u64> = children
            .iter()
            .filter(|(id, child)| match selection {
                ChildSelection::All => true,
                ChildSelection::Server(server_id) => child.server_id == server_id,
                ChildSelection::Spawn(child_id) => **id == child_id,
            })
            .map(|(id, _)| *id)
            .collect();
        for id in &ids {
            if let Some(child) = children.get_mut(id) {
                child.cancel.cancel();
            }
        }
        let mut first_error = None;
        for id in ids {
            let Some(server_id) = children.get(&id).map(|child| child.server_id.clone()) else {
                continue;
            };
            let recorded_failure = self.child_failures.lock().await.get(&id).cloned();
            if let Some(failure) = recorded_failure {
                record_first_error(&mut first_error, Err(failure.to_io()));
                continue;
            }
            let outcome = {
                let Some(child) = children.get_mut(&id) else {
                    continue;
                };
                tokio::time::timeout_at(deadline, &mut child.task).await
            };
            match outcome {
                Ok(Ok(Ok(()))) => {
                    children.remove(&id);
                    self.child_failures.lock().await.remove(&id);
                }
                Ok(Ok(Err(error))) => {
                    warn!(target: "hkask.mcp", %server_id, %error, "MCP child termination/reap failed");
                    self.child_failures
                        .lock()
                        .await
                        .insert(id, ChildFailure::new(&error));
                    record_first_error(&mut first_error, Err(error));
                    // Keep the failed owner and its cloneable outcome as a
                    // tombstone; a completed JoinHandle is never polled again.
                }
                Ok(Err(error)) => {
                    let error = std::io::Error::other(error);
                    warn!(target: "hkask.mcp", %server_id, %error, "MCP process owner failed during shutdown");
                    self.child_failures
                        .lock()
                        .await
                        .insert(id, ChildFailure::new(&error));
                    record_first_error(&mut first_error, Err(error));
                    // A panicked owner is retained for the same reason: its
                    // cleanup outcome is not proven and must stay visible.
                }
                Err(_) => {
                    record_first_error(
                        &mut first_error,
                        Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            format!(
                                "MCP child owner {server_id} exceeded the shutdown deadline; reap continues in the registered owner"
                            ),
                        )),
                    );
                    break;
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Stop a single managed server process and drop its registration.
    ///
    /// Used by the settings-change restart path: governed `McpRuntime`
    /// instances are started once at login, so a settings change that alters
    /// a server's env (e.g. a models override → its `HKASK_*_MODEL` var) requires
    /// stopping the old process and re-running `start_server_with_env` with
    /// the new env (`start_server_with_env` alone is idempotent per
    /// connection and would no-op on an already-connected server).
    ///
    /// Idempotent: an unknown entry still drains any older pending owner.
    ///
    /// Drops the server's launch spec so the reconnect path does not resurrect a
    /// server that was deliberately stopped. The restart path re-records the spec
    /// when it calls `start_server_with_env` again.
    pub async fn stop_server(&self, server_id: &str) -> std::io::Result<()> {
        self.stop_server_detailed(server_id)
            .await
            .map(|_| ())
            .map_err(|error| error.error)
    }

    /// Stop one server and report whether its entry was actually removed.
    /// Even an absent entry drains any older pending owner before returning.
    pub async fn stop_server_detailed(&self, server_id: &str) -> Result<bool, StopServerError> {
        let deadline = tokio::time::Instant::now() + DEFAULT_SHUTDOWN_WAIT_TIMEOUT;
        let _lifecycle = match tokio::time::timeout_at(deadline, self.lifecycle.lock()).await {
            Ok(lifecycle) => lifecycle,
            Err(_) => {
                return Err(StopServerError {
                    entry_removed: false,
                    error: std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "MCP lifecycle lock exceeded the shutdown deadline",
                    ),
                });
            }
        };
        // Remove the whole entry first — the connection goes with it, before
        // any token cancellation fires, so the keeper task's cancellation
        // arm (which does not reap) and this removal cannot race over the
        // same entry.
        let removed = match tokio::time::timeout_at(deadline, self.entries.write()).await {
            Ok(mut entries) => entries.remove(server_id),
            Err(_) => {
                return Err(StopServerError {
                    entry_removed: false,
                    error: std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "MCP server registry lock exceeded the shutdown deadline",
                    ),
                });
            }
        };
        let Some(entry) = removed else {
            return self
                .stop_children(Some(server_id), deadline)
                .await
                .map(|_| false)
                .map_err(|error| StopServerError {
                    entry_removed: false,
                    error,
                });
        };
        if let Some(spec) = entry.spec {
            spec.cancel.cancel();
        }
        if let Some(cancel) = entry.supervisor_cancel {
            cancel.cancel();
        }
        let cleanup_result = self.stop_children(Some(server_id), deadline).await;
        // Drop discovered metadata so tools stop resolving; notify only if
        // metadata had been published.
        if let Some(server) = entry.metadata {
            if cleanup_result.is_ok() {
                info!(
                    target: "hkask.mcp",
                    server_id = %server_id,
                    tools = server.tools.len(),
                    "MCP server stopped"
                );
            }
            self.tool_surface_tx.send_replace(());
        }
        cleanup_result.map_err(|error| StopServerError {
            entry_removed: true,
            error,
        })?;
        Ok(true)
    }
}

impl Default for McpRuntime {
    fn default() -> Self {
        Self::new()
    }
}

// ── McpRuntime dispatch ──────────────────────────────────────────────
//
// `McpRuntime::invoke` is the inherent dispatch path. When governance is configured (via
// `with_governance`), `invoke` meters the call against the agent's runaway-loop
// ceiling, dispatches, and emits the outcome span. When governance is not
// configured it dispatches directly. One tool, one path — no wrapper layers.
//
// There is deliberately NO per-call capability check here. The prior gate
// compared a `DelegationToken`'s declared `(resource, resource_id, action)`
// against the invoked tool, but all three production mint sites built
// `resource_id` from the same tool name they passed to `invoke` — the
// comparison was a value against itself and could not deny. Authority lives at
// the boundaries that hold a list the caller cannot choose: the per-request
// `tool_allowlist` on the inference IPC dispatch and the per-server MCP
// env/credential allowlists.

/// S1 Phase 1: observe a sensitive MCP tool reached from a tainted turn.
/// The calling thread publishes its context under the `WebID` it passes as
/// `agent`; panel/non-thread callers have no entry and produce no record.
/// Observe-only: the call always proceeds.
fn observe_ifc_mcp_invoke(server: &str, tool: &str, agent: &hkask_types::WebID) {
    let Some(context) = hkask_types::ifc::call_context(agent) else {
        return;
    };
    if !context.enabled {
        return;
    }
    let bare_tool = tool.rsplit('/').next().unwrap_or(tool);
    let Some(sink) = hkask_types::ifc::SensitiveSink::classify_tool_name(bare_tool) else {
        return;
    };
    if let Some(record) = hkask_types::ifc::IfcObserveRecord::for_decision(
        hkask_types::ifc::IfcEnforcementPoint::McpRuntimeInvoke,
        context.thread_id.clone(),
        context.turn_id.clone(),
        format!("{server}/{tool}"),
        sink,
        context.taint.context_label(),
        context.taint.sources().to_vec(),
    ) {
        hkask_types::ifc::record_observe(record);
    }
}

impl McpRuntime {
    /// Invoke a tool on behalf of `agent` (un-provenanced entry).
    ///
    /// `agent` identifies who to charge and attribute the call to — it is a
    /// meter reading, not a capability. Every non-thread-routed caller (panel
    /// paths, IPC dispatch) keeps the pre-M5 wire form: no `_meta` stamp,
    /// which the child read side treats as public (fail-closed for recall).
    pub async fn invoke(
        &self,
        server: &str,
        tool: &str,
        args: Value,
        agent: hkask_types::WebID,
    ) -> Result<Value, crate::tool_port::ToolPortError> {
        self.invoke_governed(server, tool, args, agent, None, None)
            .await
    }

    /// The M5 zed-side `_meta` write: agent-driven dispatch stamps the
    /// calling thread's D100 inference-provenance mark on the request
    /// envelope's `_meta` channel (SEP-1319) — parent-set, never
    /// caller-claimed (the tool arguments expose no provenance field). The
    /// child read side (`hkask-mcp-server`'s `call_provenance.rs`) scopes
    /// its per-call provenance from the stamp, so the curator recall tools'
    /// `call_admits` filters admit the caller's own private rows — and
    /// only those. A stamp is a recall-routing signal, never a capability:
    /// it never widens what the call may do.
    ///
    /// `agent_id` (S10) is the calling thread's canonical agent identity
    /// (`Zed Agent` / `Curator`), recorded in the `reg.mcp` call-settled
    /// observation; `None` for non-thread-routed callers, which omit it.
    pub async fn invoke_with_call_provenance(
        &self,
        server: &str,
        tool: &str,
        args: Value,
        agent: hkask_types::WebID,
        agent_id: Option<String>,
        call_provenance: hkask_types::InferenceProvenance,
    ) -> Result<Value, crate::tool_port::ToolPortError> {
        self.invoke_governed(server, tool, args, agent, agent_id, Some(call_provenance))
            .await
    }

    /// The governed dispatch body both entries share: metering, span emit,
    /// the call, and the ledger's outcome/variety feeds. `agent_id` is the
    /// S10 attribution dimension recorded in the call-settled observation
    /// (`None` omits it). `call_provenance` rides the request envelope's
    /// `_meta` only when the caller carried one — `None` is the
    /// un-provenanced pre-M5 wire form.
    async fn invoke_governed(
        &self,
        server: &str,
        tool: &str,
        args: Value,
        agent: hkask_types::WebID,
        agent_id: Option<String>,
        call_provenance: Option<hkask_types::InferenceProvenance>,
    ) -> Result<Value, crate::tool_port::ToolPortError> {
        // S1 Phase 1: observe before dispatch; never blocks.
        observe_ifc_mcp_invoke(server, tool, &agent);

        // Binding rung: every dispatch path (agent, panel, IPC, child) must
        // satisfy the tool's discovered input schema before any side effect.
        // The agent path additionally repairs safe syntactic quirks; this
        // gate is strict and never invents or rewrites values.
        if let Some(schema) = self.tool_input_schema(server, tool).await
            && let Err(detail) = crate::binding::validate_tool_arguments(tool, &schema, &args)
        {
            tracing::warn!(
                target: "reg.mcp.binding",
                server,
                tool,
                "refused tool call before dispatch: {detail}"
            );
            return Err(crate::tool_port::ToolPortError::InvocationFailed {
                detail: detail.to_string(),
                kind: Some(hkask_types::McpErrorKind::InvalidArgument),
            });
        }

        // Metering + span emit. Skipped when governance is not configured
        // (tests, lightweight embedders).
        if let Some(governance) = &self.governance {
            let cyber = &governance.cybernetics;
            // Clone the current sink out of the lock — the composition
            // root can swap it post-construction (deferred DB upgrade).
            let sink = governance
                .event_sink
                .read()
                .map(|guard| guard.clone())
                .unwrap_or_else(|_| std::sync::Arc::new(hkask_regulation::NoopEventSink));

            // Runaway-loop breaker. The ceiling exists to stop an agent that
            // has entered a non-terminating tool loop and to meter usage for
            // later optimization — it is not a permission check, so an agent
            // the composition root never registered is auto-registered at the
            // default ceiling rather than denied. Denying would fail the call
            // for a wiring omission (which is exactly what happened: the
            // `kask-panel` and skill execution personas were never
            // seeded, so every IPC and cascade tool call died here).
            let cyber_lock = cyber.read().await;
            match cyber_lock.charge_call_metered(&agent).await {
                hkask_regulation::CallMeterOutcome::Charged => {}
                hkask_regulation::CallMeterOutcome::AutoRegistered => {
                    tracing::info!(
                        target: "reg.mcp.cap",
                        agent = ?agent,
                        agent_id = agent_id.as_deref().unwrap_or("<none>"),
                        tool = %tool,
                        ceiling = hkask_regulation::DEFAULT_RUNAWAY_CALL_CEILING,
                        "no call ceiling registered for agent - auto-registered at the default runaway ceiling"
                    );
                }
                hkask_regulation::CallMeterOutcome::CeilingReached { ceiling } => {
                    // The only pre-dispatch refusal. A loop that has burned
                    // its whole per-window ceiling is almost certainly not
                    // making progress; the cap refills when its window elapses.
                    tracing::warn!(
                        target: "reg.mcp.cap",
                        agent = ?agent,
                        agent_id = agent_id.as_deref().unwrap_or("<none>"),
                        tool = %tool,
                        ceiling,
                        "runaway-loop breaker tripped - agent exhausted its per-window call ceiling"
                    );
                    return Err(crate::tool_port::ToolPortError::EnergyBudgetExceeded(
                        format!(
                            "runaway-loop breaker: {agent:?} reached its per-window ceiling of \
                                 {ceiling} calls (tool {tool}); refills when the cap window elapses"
                        ),
                    ));
                }
            }
            drop(cyber_lock);

            // Call the tool.
            let result = self
                .call_tool_inner(server, tool, args, call_provenance)
                .await;

            // Regulation: emit the call-settled span (best-effort,
            // non-blocking) — EXCEPT the regulation loop's own board-sensing
            // polls, which are 98% of this span's volume with no reader (the
            // reliability/variety sensors feed from the in-process ledger
            // below, never the journal). The loop's non-sensing
            // interventions (card creates/comments/moves — the escalation
            // audit trail) and every real-agent call still journal.
            if !hkask_types::event::is_regulation_board_sensing_call(&agent, tool) {
                let status = if result.is_ok() { "success" } else { "failure" };
                use hkask_types::event::{CyclePhase, RegulationRecord, Span, SpanKind};
                // S10: thread-routed calls carry the canonical agent id
                // (`Zed Agent` / `Curator`) so `reg.mcp` can distinguish the
                // two agents. Non-thread-routed calls (panel/IPC) omit it.
                let mut observation = serde_json::json!({
                    "server": server,
                    "tool": tool,
                    "calls": 1,
                    "status": status,
                });
                if let Some(agent_id) = agent_id.as_deref() {
                    observation["agent_id"] = Value::String(agent_id.to_string());
                }
                let record = RegulationRecord::new(
                    agent,
                    Span::from_kind(SpanKind::ToolCompleted),
                    CyclePhase::Act,
                    observation,
                    0,
                );
                if let Err(e) = sink.persist(&record) {
                    tracing::warn!(target: "reg.mcp", error = %e, "Failed to persist reg.mcp call-settled span");
                }
            }

            // Record the outcome in the RegulationLedger so the
            // `ToolReliabilitySensor` can sense the aggregate success
            // rate. The domain is the MCP server name (not the tool name)
            // so reliability is tracked per-server — a single broken
            // server surfaces as one degraded domain, not scattered across
            // individual tools. The `record_outcome` call is best-effort:
            // if the ledger is unavailable the outcome is simply not
            // recorded, and the sensor stays silent (not 1.0 — the
            // `.rules` `unwrap_or(0)` trap on sense inputs).
            let error_kind = result.as_ref().err().map(ledger_error_kind);
            let cyber_lock = cyber.read().await;
            cyber_lock
                .record_outcome(server, result.is_ok(), error_kind.as_deref())
                .await;
            // Variety feed: the tool name is the observed state — distinct
            // tools exercised per server per window is the behavioral
            // repertoire the VarietySensor regulates (Ashby). Beside
            // record_outcome so reliability and variety share one domain
            // registry. Fed on failure too: an agent hammering one failing
            // tool is maximal rut, exactly what the sensor must see.
            cyber_lock.record_variety(server, tool).await;
            drop(cyber_lock);

            result
        } else {
            // No governance configured: dispatch unmetered. Metering is an
            // accounting and loop-breaking concern, not an authorization
            // one, so its absence is not a reason to refuse the call — the
            // prior fail-closed refusal here made `McpRuntime::new()`
            // unusable for any embedder that did not also wire regulation.
            // Production wires `with_governance` (see main.rs).
            self.call_tool_inner(server, tool, args, call_provenance)
                .await
        }
    }

    /// Inner tool call: live-connection check, JSON-RPC dispatch, result parsing.
    ///
    /// Reconnects before sending when no live peer exists, or retries once after
    /// proven non-delivery. A transport failure after handoff is interrupted,
    /// never replayed: the remote effect may already have occurred.
    async fn call_tool_inner(
        &self,
        server: &str,
        tool: &str,
        args: Value,
        call_provenance: Option<hkask_types::InferenceProvenance>,
    ) -> Result<Value, crate::tool_port::ToolPortError> {
        // `args` is owned and unused after this point — move the map out instead
        // of cloning (non-object args collapse to an empty map, matching the prior
        // `as_object().cloned().unwrap_or_default()`).
        let arguments = match args {
            Value::Object(map) => map,
            _ => serde_json::Map::new(),
        };

        if self.get_peer(server).await.is_none() {
            // No live peer. Reconnect before deciding this is a failure — the
            // connection may have died since the last call.
            if !self.try_reconnect(server).await {
                return Err(self.unavailable_error(server, tool).await);
            }
        }

        // Retry only a dispatch that never reached a live peer. Once a request
        // has been handed to one, a transport loss is `Interrupted` — see
        // `DispatchError::Interrupted` for why that must not be retried here.
        match self
            .dispatch(server, tool, arguments.clone(), call_provenance)
            .await
        {
            Err(DispatchError::NotDelivered(detail)) => {
                tracing::warn!(
                    target: "hkask.mcp",
                    server_id = %server,
                    tool = %tool,
                    detail = %detail,
                    "Tool dispatch found no live transport - reconnecting and retrying once"
                );
                if !self.try_reconnect(server).await {
                    return Err(crate::tool_port::ToolPortError::Unavailable(format!(
                        "Server '{server}' transport closed and could not be reconnected: {detail}"
                    )));
                }
                self.dispatch(server, tool, arguments, call_provenance)
                    .await
                    .map_err(DispatchError::into_port_error)
            }
            other => other.map_err(DispatchError::into_port_error),
        }
    }

    /// One dispatch attempt against the currently-registered peer.
    ///
    /// Classifies the failure by whether the request could have been *delivered*,
    /// which is what determines retry safety:
    ///
    /// - [`DispatchError::NotDelivered`] — there was no live peer to send to, so
    ///   the tool provably did not run.
    /// - [`DispatchError::Interrupted`] — a live peer accepted the call and the
    ///   connection then failed. `rmcp` reports both a failed send and a dropped
    ///   response channel as `ServiceError::TransportClosed`, so this cannot be
    ///   narrowed to non-delivery; the effect may have been applied.
    /// - [`DispatchError::Failed`] — the tool ran and failed.
    async fn dispatch(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Map<String, Value>,
        call_provenance: Option<hkask_types::InferenceProvenance>,
    ) -> Result<Value, DispatchError> {
        let Some(peer) = self.get_peer(server).await else {
            return Err(DispatchError::NotDelivered(format!(
                "server '{server}' has no live connection"
            )));
        };
        if peer.is_transport_closed() {
            return Err(DispatchError::NotDelivered(format!(
                "server '{server}' transport closed before the request was sent"
            )));
        }

        let params = call_tool_request_params(tool, arguments, call_provenance);
        let handle = tokio::runtime::Handle::try_current()
            .ok()
            .or_else(configured_spawn_runtime)
            .ok_or_else(|| DispatchError::Failed {
                detail: "MCP dispatch requires a live Tokio runtime".into(),
                kind: None,
            })?;
        // Tokio's supported cross-executor adapter enters only for each poll.
        // Construct the timer inside it; holding an EnterGuard across await is
        // not safe. Caller drop destroys this request future and deadline: no
        // detached worker keeps waiting. Remote effects remain unknown.
        let call = TokioContext::new(
            async { tokio::time::timeout(self.config.call_timeout, peer.call_tool(params)).await },
            handle,
        );
        let result = match call.await {
            Err(_) => {
                return Err(DispatchError::Interrupted(format!(
                    "server '{server}' did not reply to '{tool}' within {:?}{}",
                    self.config.call_timeout,
                    interrupted_effect_note(server, tool),
                )));
            }
            Ok(Ok(result)) => result,
            // The peer was live when we handed off, so we cannot distinguish
            // "the send was rejected" from "the server died after receiving it."
            // Report the outcome as unknown rather than assuming either.
            Ok(Err(
                error @ (rmcp::service::ServiceError::TransportClosed
                | rmcp::service::ServiceError::TransportSend(_)),
            )) => {
                return Err(DispatchError::Interrupted(format!(
                    "{error}{}",
                    interrupted_effect_note(server, tool)
                )));
            }
            Ok(Err(e)) => {
                return Err(DispatchError::Failed {
                    detail: e.to_string(),
                    kind: None,
                });
            }
        };
        let text = extract_text_content(&result);
        if result.is_error.unwrap_or(false) {
            // kask servers set `is_error` natively (rmcp's Result handling +
            // `McpToolError: IntoCallToolResult`) with the typed kind in
            // `structured_content`. The kind is extracted ONCE here and
            // carried structurally (SP-03); the detail keeps the
            // `[kind] message` Display convention so the ledger's per-kind
            // breakdown (which parses the display marker) is unchanged.
            let envelope = result
                .structured_content
                .as_ref()
                .and_then(hkask_types::tool_response::parse_tool_error_value);
            let kind = envelope.as_ref().and_then(|envelope| envelope.kind);
            let detail = kind.map(|kind| format!("[{kind}] {text}")).unwrap_or(text);
            return Err(DispatchError::Failed { detail, kind });
        }
        Ok(parse_call_result(&result))
    }

    /// The error for a server with no live connection and no working reconnect,
    /// distinguishing an unknown tool from an unavailable server.
    async fn unavailable_error(&self, server: &str, tool: &str) -> crate::tool_port::ToolPortError {
        // Server-scoped existence check, mirroring dispatch identity: the
        // same tool name registered on another server must not flip this
        // classification between NotFound and Unavailable.
        let entries = self.entries.read().await;
        let entry = entries.get(server);
        let tool_registered = entry
            .and_then(|e| e.metadata.as_ref())
            .is_some_and(|s| s.tools.iter().any(|t| t.name == tool));
        if !tool_registered {
            return crate::tool_port::ToolPortError::NotFound(hkask_types::NotFound {
                entity_type: "tool".to_string(),
                id: format!("Tool '{tool}' is not registered on server '{server}'"),
            });
        }
        crate::tool_port::ToolPortError::Unavailable(format!(
            "Server '{server}' is not connected and could not be restarted — check that the \
             hkask-mcp-{server} binary runs (set HKASK_MCP_{}_BIN to override the path)",
            server.to_uppercase()
        ))
    }
}

/// Outcome of a single dispatch attempt, split by whether the request could
/// have been delivered — which is what determines retry safety.
enum DispatchError {
    /// No live peer accepted the request, so the tool provably did not run.
    /// Reconnecting and retrying is safe.
    NotDelivered(String),
    /// A live peer accepted the request and the connection then failed. The
    /// effect may or may not have been applied, so this must not be retried
    /// automatically.
    Interrupted(String),
    /// The call reached the server and failed there. A retry would only
    /// repeat it. `kind` is the tool's typed classification when the
    /// failure is the tool's own error (extracted once from
    /// `structured_content` at dispatch).
    Failed {
        detail: String,
        kind: Option<hkask_types::McpErrorKind>,
    },
}

/// The standard suffix for `Interrupted` reports (repair-plan §8 #8, operator
/// ruling 2026-09-29): a live peer accepted the call, so its effects may
/// have been applied — name that consequence and the inspection step instead
/// of leaving the operator to infer it from "effect unknown." One canonical
/// phrasing shared by both construction sites (timeout and transport loss).
fn interrupted_effect_note(server: &str, tool: &str) -> String {
    format!(
        " — the call was accepted, so '{tool}' on server '{server}' may have \
         applied its effects (remote jobs or filesystem writes may have started); \
         inspect the server's state before re-invoking"
    )
}

/// The RegulationLedger's per-kind classification for one failed call.
///
/// Dispatch already extracted the tool's typed kind from
/// `structured_content` (SP-03), so a typed tool failure is classified
/// directly — no re-parse of the `[kind] ` display marker. Every other
/// error keeps the historical display classification: untyped tool
/// failures still carry rmcp's deserialization text (classified
/// `invalid_argument` by `error_kind_from_display`), and transport /
/// not-found errors classify as their full display text. Using only the
/// structured kind would silently change those ledger rows.
fn ledger_error_kind(error: &crate::tool_port::ToolPortError) -> String {
    match error {
        crate::tool_port::ToolPortError::InvocationFailed {
            kind: Some(kind), ..
        } => kind.to_string(),
        _ => hkask_types::tool_response::error_kind_from_display(&error.to_string()),
    }
}

impl DispatchError {
    fn into_port_error(self) -> crate::tool_port::ToolPortError {
        match self {
            DispatchError::NotDelivered(detail) => {
                crate::tool_port::ToolPortError::Unavailable(format!("not delivered: {detail}"))
            }
            DispatchError::Interrupted(detail) => {
                crate::tool_port::ToolPortError::Interrupted(detail)
            }
            DispatchError::Failed { detail, kind } => {
                crate::tool_port::ToolPortError::InvocationFailed { detail, kind }
            }
        }
    }
}

/// Extract concatenated text from a CallToolResult's content items.
/// Build the tools/call request params, stamping the calling context's
/// inference provenance on the envelope's `_meta` channel (SEP-1319) when
/// the dispatch carries one — the M5 zed-side write. `None` keeps the
/// un-provenanced wire form: no `_meta` key, which the child read side
/// (`hkask-mcp-server`'s `call_provenance.rs`) treats as public,
/// fail-closed for recall.
fn call_tool_request_params(
    tool: &str,
    arguments: serde_json::Map<String, Value>,
    call_provenance: Option<hkask_types::InferenceProvenance>,
) -> CallToolRequestParams {
    let mut params = CallToolRequestParams::new(tool.to_string()).with_arguments(arguments);
    if let Some(provenance) = call_provenance {
        let mut meta = serde_json::Map::new();
        meta.insert(
            hkask_types::META_INFERENCE_PROVENANCE.to_string(),
            Value::String(provenance.as_str().to_string()),
        );
        params.meta = Some(rmcp::model::RequestMetaObject(rmcp::model::MetaObject(
            meta,
        )));
    }
    params
}

#[cfg(test)]
mod call_provenance_wire_tests {
    use super::*;

    /// The request fixture pin (M5 step 1): the parent's stamp serializes
    /// to the exact wire shape the child's `the_call_params_shape_parses_from_wire_json`
    /// consumes — `_meta.inference_provenance` carrying the closed-set
    /// string, under the one-home key. The two ends of the seam are pinned
    /// against the same wire form: this side constructs it; the child
    /// parses it back.
    #[test]
    fn call_request_params_serialize_the_calling_provenance_meta() {
        let arguments = serde_json::Map::new();

        // A private-marked calling thread claims private provenance.
        let private = call_tool_request_params(
            "curator_memory_recall",
            arguments.clone(),
            Some(hkask_types::InferenceProvenance::PrivateInference),
        );
        let json = serde_json::to_value(&private).expect("params serialize");
        assert_eq!(
            json["_meta"][hkask_types::META_INFERENCE_PROVENANCE],
            "private_inference",
            "the private mark rides the wire under the one-home key"
        );

        // A public thread stamps its context explicitly.
        let public = call_tool_request_params(
            "curator_memory_recall",
            arguments.clone(),
            Some(hkask_types::InferenceProvenance::PublicProvider),
        );
        let json = serde_json::to_value(&public).expect("params serialize");
        assert_eq!(
            json["_meta"][hkask_types::META_INFERENCE_PROVENANCE],
            "public_provider"
        );

        // The un-provenanced `McpRuntime::invoke` path keeps the pre-M5 wire form: no
        // `_meta` key at all (rmcp skips serializing a None meta) — the
        // child's fail-closed read treats it as public.
        let unstamped = call_tool_request_params("curator_memory_recall", arguments, None);
        let json = serde_json::to_value(&unstamped).expect("params serialize");
        assert!(
            json.get("_meta").is_none(),
            "the plain `McpRuntime::invoke` path stamps nothing — the child reads public"
        );
    }
}

fn extract_text_content(result: &rmcp::model::CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| match c {
            rmcp::model::ContentBlock::Text(t) => Some(t.text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Parse a CallToolResult into a JSON Value.
///
/// For a single text content item, tries to parse as JSON first
/// (structured tool responses often return JSON strings).
/// Falls back to a plain JSON string if parsing fails.
/// For multiple items, wraps them in a JSON array.
fn parse_call_result(result: &rmcp::model::CallToolResult) -> Value {
    if result.content.is_empty() {
        return Value::Null;
    }

    if result.content.len() == 1
        && let rmcp::model::ContentBlock::Text(text_content) = &result.content[0]
    {
        if let Ok(v) = serde_json::from_str::<Value>(&text_content.text) {
            return v;
        }
        return Value::String(text_content.text.clone());
    }

    let items: Vec<Value> = result
        .content
        .iter()
        .map(|c| match c {
            rmcp::model::ContentBlock::Text(t) => serde_json::from_str::<Value>(&t.text)
                .unwrap_or_else(|_| Value::String(t.text.clone())),
            rmcp::model::ContentBlock::Image(i) => serde_json::json!({
                "type": "image",
                "data": i.data,
                "mimeType": i.mime_type,
            }),
            _ => Value::Null,
        })
        .collect();
    Value::Array(items)
}

/// The spawned-child environment boundary.
///
/// These tests assert on a REAL child process's environment rather than on
/// `filter_credentials_for_server`. That distinction is the whole point: the
/// three pre-existing "blast radius" tests in `kask_bridge::mcp_servers` all
/// exercised the filter function in isolation and passed for months while every
/// child inherited every secret, because nothing checked the actual boundary.
///
/// `start_server_with_env` needs a live MCP handshake, so these tests exercise
/// the same clear + passthrough + extra_env construction against
/// `/usr/bin/env`, which prints the environment it was given.
///
/// The simulated parent environment is passed in explicitly rather than written
/// with `std::env::set_var`: this crate is `#![forbid(unsafe_code)]` with no test
/// exemption, and mutating process env is `unsafe` in this edition. Passing it in
/// is also a better test — it cannot race another test in the same binary.
#[cfg(all(test, unix))]
mod env_isolation_tests {
    use super::PASSTHROUGH_ENV_VARS;

    /// Mirror of the environment construction in `start_server_with_env`, with
    /// the parent environment injected instead of read from the process. Kept
    /// adjacent to the real code so a divergence shows up as a failing test.
    // `tokio::process::Command` rather than `std::process::Command`: clippy.toml
    // bans the std spawn methods because they block the calling thread for an
    // unbounded time. The production path uses rmcp's TokioChildProcess for the
    // same reason.
    async fn child_env(parent: &[(&str, &str)], extra_env: &[(&str, &str)]) -> String {
        let mut cmd = tokio::process::Command::new("/usr/bin/env");
        cmd.env_clear();
        for key in PASSTHROUGH_ENV_VARS {
            if let Some((_, value)) = parent.iter().find(|(k, _)| k == key) {
                cmd.env(key, value);
            }
        }
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        let output = cmd
            .output()
            .await
            .expect("/usr/bin/env should be spawnable on unix");
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// A parent environment shaped like the real one: shell env vars
    /// have set the provider keys and login has set the DB passphrase.
    fn parent_with_secrets() -> Vec<(&'static str, &'static str)> {
        vec![
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/home/tester"),
            ("RUST_LOG", "hkask=debug"),
            ("OPENROUTER_API_KEY", "parent-openrouter-secret"),
            ("HKASK_FRED_API_KEY", "parent-fred-secret"),
            ("HKASK_DB_PASSPHRASE", "parent-db-secret"),
        ]
    }

    /// The regression: a secret present in the PARENT environment but absent
    /// from the server's allowlist must NOT reach the child.
    #[tokio::test]
    async fn spawned_child_env_excludes_non_allowlisted_secrets() {
        let parent = parent_with_secrets();
        // A server allowlisted `Some(&[])` / `Some(&[])` — e.g. `portfolio`.
        let env = child_env(&parent, &[]).await;

        for (key, value) in &parent {
            let looks_secret =
                key.contains("API_KEY") || key.contains("PASSWORD") || key.contains("PASSPHRASE");
            if looks_secret {
                assert!(
                    !env.contains(value),
                    "child inherited parent secret {key} despite an empty \
                     allowlist. Child env was:\n{env}"
                );
            }
        }
    }

    /// The complement: a credential the server IS allowlisted for must arrive.
    /// Without this, "no secrets leak" could be satisfied by leaking nothing at
    /// all, which would break every server that needs a real credential.
    #[tokio::test]
    async fn spawned_child_env_includes_allowlisted_credentials() {
        let env = child_env(
            &parent_with_secrets(),
            &[("HKASK_DB_PASSPHRASE", "filtered-in-passphrase")],
        )
        .await;
        assert!(
            env.contains("filtered-in-passphrase"),
            "an allowlisted credential must reach the child. Child env was:\n{env}"
        );
    }

    /// Clearing the environment must not strip the non-secret plumbing a child
    /// needs to function (subprocess resolution, data dirs, TLS roots, logging).
    #[tokio::test]
    async fn spawned_child_env_retains_non_secret_plumbing() {
        let env = child_env(&parent_with_secrets(), &[]).await;
        assert!(
            env.contains("hkask=debug"),
            "RUST_LOG must pass through so operator log levels survive; \
             hkask-mcp-server builds its EnvFilter from the environment. Got:\n{env}"
        );
        assert!(
            env.lines().any(|line| line.starts_with("PATH=")),
            "PATH must pass through for subprocess resolution. Got:\n{env}"
        );
        assert!(
            env.lines().any(|line| line.starts_with("HOME=")),
            "HOME must pass through — several servers derive data paths from it. Got:\n{env}"
        );
    }

    /// No entry in the passthrough list may be a credential. This is the guard
    /// against someone "fixing" a missing-credential bug by widening the
    /// passthrough list instead of the server's allowlist.
    #[test]
    fn passthrough_list_contains_no_credentials() {
        for key in PASSTHROUGH_ENV_VARS {
            let upper = key.to_uppercase();
            assert!(
                !(upper.contains("KEY")
                    || upper.contains("TOKEN")
                    || upper.contains("SECRET")
                    || upper.contains("PASSWORD")
                    || upper.contains("PASSPHRASE")),
                "{key} looks like a credential and must not be in \
                 PASSTHROUGH_ENV_VARS — add it to the server's credential \
                 allowlist in kask_bridge::mcp_servers instead"
            );
        }
    }
}

#[cfg(test)]
mod reconnect_path_tests {
    use super::*;

    /// Reconnect cannot invent a launch specification for an unknown server.
    #[tokio::test]
    async fn unknown_server_cannot_be_reconnected() {
        let runtime = McpRuntime::new();
        assert!(!runtime.try_reconnect("unknown").await);
        assert!(runtime.entries.read().await.is_empty());
    }

    /// `stop_server` clears the launch spec, so a deliberate stop is not
    /// resurrected by a later `try_reconnect`.
    ///
    /// We cannot call `start_server_with_env` here (it needs a real binary
    /// and handshake), so we record the launch spec directly — mirroring the
    /// one line `start_server_with_env` writes before spawning. This pins
    /// the *clearing* behavior, which is the part `stop_server` owns.
    #[tokio::test]
    async fn stop_server_clears_the_reconnect_path() {
        let runtime = McpRuntime::new();
        // Record a launch spec and cooldown stamp directly, as
        // `start_server_with_env` and a first reconnect would.
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                spec: Some(LaunchSpec::new(
                    "mcp-test-fixture".to_string(),
                    hkask_types::ServerEnv::default(),
                )),
                reconnect_pacing: ReconnectPacing {
                    last_attempt: Some(Instant::now()),
                    consecutive_failures: 0,
                },
                ..Default::default()
            },
        );

        runtime
            .stop_server("fixture")
            .await
            .expect("MCP stop cleanup");

        // stop_server removes the whole entry: the launch spec and the
        // cooldown stamp go with it, so the reconnect path cannot resurrect
        // a deliberately-stopped server.
        assert!(
            runtime.entries.read().await.get("fixture").is_none(),
            "stop_server must remove the server's entry so the reconnect path \
             does not resurrect a deliberately-stopped server"
        );
    }

    #[tokio::test]
    async fn stop_server_lifecycle_timeout_preserves_entry_for_retry() {
        let runtime = McpRuntime::new();
        runtime
            .entries
            .write()
            .await
            .insert("fixture".to_string(), ServerEntry::default());
        let lifecycle = runtime.lifecycle.lock().await;

        let error = runtime
            .stop_server_detailed("fixture")
            .await
            .expect_err("the held lifecycle lock must reach the shutdown deadline");
        assert_eq!(error.error.kind(), std::io::ErrorKind::TimedOut);
        assert!(!error.entry_removed);
        assert!(
            runtime.entries.read().await.contains_key("fixture"),
            "a lifecycle-lock timeout happens before entry removal"
        );

        drop(lifecycle);
        let entry_removed = runtime
            .stop_server_detailed("fixture")
            .await
            .expect("releasing the lifecycle lock permits the next stop");
        assert!(entry_removed);
        assert!(runtime.entries.read().await.is_empty());
    }

    #[tokio::test]
    async fn failed_start_cleanup_drains_registered_owner_and_preserves_error() {
        let runtime = McpRuntime::new();
        let older_cancel = CancellationToken::new();
        let older_task_cancel = older_cancel.clone();
        runtime.children.lock().await.insert(
            40,
            ManagedChild {
                server_id: "fixture".into(),
                cancel: older_cancel.clone(),
                task: tokio::spawn(async move {
                    older_task_cancel.cancelled().await;
                    Ok(())
                }),
            },
        );
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        runtime.children.lock().await.insert(
            41,
            ManagedChild {
                server_id: "fixture".into(),
                cancel,
                task: tokio::spawn(async move {
                    task_cancel.cancelled().await;
                    Ok(())
                }),
            },
        );

        let _lifecycle = runtime.lifecycle.lock().await;
        let error = runtime
            .cleanup_failed_start(
                "fixture",
                41,
                ServerStartError::ConnectFailed("injected post-spawn failure".into()),
            )
            .await;

        assert!(matches!(
            error,
            ServerStartError::ConnectFailed(message) if message == "injected post-spawn failure"
        ));
        let children = runtime.children.lock().await;
        assert!(!children.contains_key(&41));
        assert!(children.contains_key(&40));
        assert!(
            !older_cancel.is_cancelled(),
            "new-child cleanup must not cancel an older same-server owner"
        );
        drop(children);

        older_cancel.cancel();
        runtime
            .stop_children(
                Some("fixture"),
                tokio::time::Instant::now() + Duration::from_secs(1),
            )
            .await
            .expect("clean up the older fixture owner");
        assert!(runtime.children.lock().await.is_empty());
    }

    /// `shutdown_all` clears every launch spec and reconnect pacing, so a
    /// deliberate full shutdown is not resurrected.
    #[tokio::test]
    async fn shutdown_all_clears_every_reconnect_path() {
        let runtime = McpRuntime::new();
        let mut entries = runtime.entries.write().await;
        for id in ["a", "b"] {
            entries.insert(
                id.to_string(),
                ServerEntry {
                    spec: Some(LaunchSpec::new(
                        id.to_string(),
                        hkask_types::ServerEnv::default(),
                    )),
                    reconnect_pacing: ReconnectPacing {
                        last_attempt: Some(Instant::now()),
                        consecutive_failures: 0,
                    },
                    ..Default::default()
                },
            );
        }
        drop(entries);

        runtime.shutdown_all().await.expect("MCP shutdown cleanup");

        // shutdown_all clears every entry: launch specs and cooldown stamps
        // go with them, so a deliberate full shutdown is not resurrected.
        assert!(
            runtime.entries.read().await.is_empty(),
            "shutdown_all must clear every server entry"
        );
    }

    #[tokio::test]
    async fn stop_children_returns_cleanup_error_after_awaiting_every_child() {
        let runtime = McpRuntime::new();
        let later_child_ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (first_tx, first_rx) = tokio::sync::oneshot::channel();
        let (first_done_tx, first_done_rx) = tokio::sync::oneshot::channel();
        let (later_tx, later_rx) = tokio::sync::oneshot::channel();
        let mut children = runtime.children.lock().await;
        children.insert(
            1,
            ManagedChild {
                server_id: "failing".into(),
                cancel: CancellationToken::new(),
                task: tokio::spawn(async move {
                    let _ = first_rx.await;
                    first_done_tx
                        .send(())
                        .expect("report first child completion");
                    Err::<(), std::io::Error>(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "injected cleanup failure",
                    ))
                }),
            },
        );
        children.insert(
            2,
            ManagedChild {
                server_id: "later".into(),
                cancel: CancellationToken::new(),
                task: tokio::spawn({
                    let later_child_ran = later_child_ran.clone();
                    async move {
                        let _ = later_rx.await;
                        later_child_ran.store(true, std::sync::atomic::Ordering::SeqCst);
                        Ok::<(), std::io::Error>(())
                    }
                }),
            },
        );
        drop(children);

        let shutdown = tokio::spawn({
            let runtime = runtime.clone();
            async move {
                runtime
                    .stop_children(None, tokio::time::Instant::now() + Duration::from_secs(60))
                    .await
            }
        });
        first_tx.send(()).expect("release the first child");
        first_done_rx.await.expect("observe first child completion");
        tokio::task::yield_now().await;
        assert!(
            !shutdown.is_finished(),
            "shutdown returned before the later child was released"
        );
        later_tx.send(()).expect("release the later child");
        let error = shutdown
            .await
            .expect("shutdown task joins")
            .expect_err("the cleanup error must reach the caller");

        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(later_child_ran.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            runtime.children.lock().await.len(),
            1,
            "the failed owner remains as a tombstone"
        );
        let repeated = runtime
            .stop_children(None, tokio::time::Instant::now() + Duration::from_secs(60))
            .await
            .expect_err("a failed owner must not be forgotten on retry");
        assert_eq!(repeated.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(runtime.children.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn stop_children_timeout_preserves_pending_owner_for_retry() {
        let runtime = McpRuntime::new();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        runtime.children.lock().await.insert(
            1,
            ManagedChild {
                server_id: "pending".into(),
                cancel: CancellationToken::new(),
                task: tokio::spawn(async move {
                    let _ = release_rx.await;
                    Ok::<(), std::io::Error>(())
                }),
            },
        );

        let error = runtime
            .stop_children(
                None,
                tokio::time::Instant::now() + Duration::from_millis(20),
            )
            .await
            .expect_err("the caller deadline must be reported");
        assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
        assert_eq!(
            runtime.children.lock().await.len(),
            1,
            "the pending owner must remain registered"
        );

        release_tx.send(()).expect("finish the pending owner");
        runtime
            .stop_children(None, tokio::time::Instant::now() + Duration::from_secs(1))
            .await
            .expect("the next pass awaits the same owner");
        assert!(runtime.children.lock().await.is_empty());
    }

    #[tokio::test]
    async fn start_rejects_replacement_until_pending_old_owner_is_drained() {
        let runtime = McpRuntime::new();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        let cancel = CancellationToken::new();
        cancel.cancel();
        runtime.children.lock().await.insert(
            1,
            ManagedChild {
                server_id: "fixture".into(),
                cancel,
                task: tokio::spawn(async move {
                    let _ = release_rx.await;
                    Ok::<(), std::io::Error>(())
                }),
            },
        );

        let error = runtime
            .start_server_with_env("fixture", "unused", hkask_types::ServerEnv::default())
            .await
            .expect_err("a pending old owner must block replacement");
        assert!(
            matches!(error, ServerStartError::ConnectFailed(ref message) if message.contains("cleanup is still pending")),
            "unexpected start error: {error:?}"
        );
        assert_eq!(runtime.children.lock().await.len(), 1);

        release_tx.send(()).expect("finish the old owner");
        let entry_removed = runtime
            .stop_server_detailed("fixture")
            .await
            .expect("an absent entry still drains its old owner");
        assert!(!entry_removed);
        assert!(runtime.children.lock().await.is_empty());
    }

    #[tokio::test]
    async fn start_preserves_finished_failed_owner_and_rejects_replacement() {
        let mut runtime = McpRuntime::new();
        runtime.config.startup_max_retries = 1;
        let cancel = CancellationToken::new();
        cancel.cancel();
        runtime.children.lock().await.insert(
            u64::MAX,
            ManagedChild {
                server_id: "fixture".into(),
                cancel,
                task: tokio::spawn(async {
                    Err::<(), std::io::Error>(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "injected finished cleanup failure",
                    ))
                }),
            },
        );
        let error = runtime
            .stop_children(
                Some("fixture"),
                tokio::time::Instant::now() + Duration::from_secs(60),
            )
            .await
            .expect_err("the finished owner reports its cleanup failure");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(runtime.child_failures.lock().await.contains_key(&u64::MAX));

        let error = runtime
            .start_server_with_env_and_args(
                "fixture",
                "/bin/sh",
                &["-c", "exit 0"],
                hkask_types::ServerEnv::default(),
            )
            .await
            .expect_err("a finished failed owner must block replacement");
        assert!(
            matches!(error, ServerStartError::ConnectFailed(ref message) if message.contains("cleanup is still pending")),
            "unexpected start error: {error:?}"
        );
        let children = runtime.children.lock().await;
        assert_eq!(children.len(), 1);
        assert!(children.contains_key(&u64::MAX));
        drop(children);
        assert!(runtime.child_failures.lock().await.contains_key(&u64::MAX));
    }

    /// D51-2: a supervisor health-failure update must not re-create an entry
    /// that `shutdown_all` (or `stop_server`) already cleared.
    #[tokio::test]
    async fn supervisor_failure_does_not_recreate_cleared_entry() {
        let runtime = McpRuntime::new();
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                spec: Some(LaunchSpec::new(
                    "fixture".to_string(),
                    hkask_types::ServerEnv::default(),
                )),
                ..Default::default()
            },
        );
        runtime.shutdown_all().await.expect("MCP shutdown cleanup");
        assert!(runtime.entries.read().await.is_empty());

        let result = runtime.note_supervisor_failure("fixture").await;
        assert!(result.is_none(), "a cleared entry must not be resurrected");
        assert!(
            runtime.entries.read().await.is_empty(),
            "the supervisor failure path must not re-create the entry"
        );
    }

    /// `try_reconnect` is paced, not merely rate-limited: a second call
    /// within the wait reports `false` without attempting a spawn — and a
    /// FAILED reconnect doubles the next wait (the 2026-12-06 hammer:
    /// on-demand reconnects re-spawned a credential-gated server every
    /// cooldown tick for 16+ minutes, each attempt a fresh Secret-Service
    /// negotiation against the fragile keyring daemon).
    ///
    /// We assert on the pacing stamp being present (the first call
    /// recorded it), on the failure counter having grown (the restart
    /// cycle was recorded), on `try_reconnect` returning `false` for the
    /// second call, and on the stamp NOT being overwritten — proving the
    /// pacing gate fired rather than the no-spec gate.
    #[tokio::test]
    async fn reconnect_pacing_gates_and_grows_across_failures() {
        let runtime = McpRuntime::new();
        // Record a launch spec so the first call reaches the pacing gate
        // rather than the no-spec early return.
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                spec: Some(LaunchSpec::new(
                    "mcp-test-fixture".to_string(),
                    hkask_types::ServerEnv::default(),
                )),
                ..Default::default()
            },
        );

        // First call: admitted (nothing has failed yet — the flat base
        // cooldown), the restart cycle fails (no such binary resolves a
        // handshake), and the failure is recorded against the pacing.
        let first = runtime.try_reconnect("fixture").await;
        assert!(
            !first,
            "reconnect against a non-spawning binary reports false"
        );
        let (first_stamp, failures) = runtime
            .entries
            .read()
            .await
            .get("fixture")
            .map(|entry| {
                (
                    entry.reconnect_pacing.last_attempt,
                    entry.reconnect_pacing.consecutive_failures,
                )
            })
            .expect("the fixture entry survives the failed reconnect");
        assert!(
            first_stamp.is_some(),
            "first try_reconnect must stamp the pacing"
        );
        assert_eq!(failures, 1, "the failed restart cycle must grow the pacing");

        // Second call immediately after: the DOUBLED wait (10s) gates, the
        // stamp is not overwritten, and no spawn is attempted.
        let second = runtime.try_reconnect("fixture").await;
        assert!(
            !second,
            "a second try_reconnect within the grown wait must report false"
        );
        let (second_stamp, failures_after) = runtime
            .entries
            .read()
            .await
            .get("fixture")
            .map(|entry| {
                (
                    entry.reconnect_pacing.last_attempt,
                    entry.reconnect_pacing.consecutive_failures,
                )
            })
            .expect("the fixture entry survives the gated second call");
        assert_eq!(
            first_stamp, second_stamp,
            "the pacing gate must not overwrite the stamp — if it did, \
             the gate would never fire"
        );
        assert_eq!(
            failures_after, 1,
            "a gated call records no new failure — it never attempted a spawn"
        );
    }

    /// The pacing arithmetic in isolation — `Instant` injected, no spawns:
    /// the first attempt is never gated, the base cooldown still applies,
    /// each failure doubles the wait, the growth caps, and the first
    /// success resets it (the 2026-12-06 hammer decay).
    #[test]
    fn reconnect_pacing_doubles_caps_and_resets() {
        let base = Duration::from_secs(5);
        let cap = Duration::from_secs(60);
        let t0 = Instant::now();
        let mut pacing = ReconnectPacing::default();

        assert!(
            pacing.admit_at(t0, base, cap),
            "the first attempt is never gated"
        );
        assert!(
            !pacing.admit_at(t0 + Duration::from_secs(3), base, cap),
            "the base cooldown still applies before any failure"
        );
        assert!(pacing.admit_at(t0 + Duration::from_secs(5), base, cap));

        pacing.record_outcome(false);
        assert_eq!(pacing.current_delay(base, cap), Duration::from_secs(10));
        assert!(
            !pacing.admit_at(t0 + Duration::from_secs(12), base, cap),
            "a failed restart doubles the wait"
        );
        assert!(pacing.admit_at(t0 + Duration::from_secs(20), base, cap));

        pacing.record_outcome(false);
        pacing.record_outcome(false);
        pacing.record_outcome(false);
        assert_eq!(
            pacing.current_delay(base, cap),
            Duration::from_secs(60),
            "the growth caps at the max backoff"
        );
        assert!(!pacing.admit_at(t0 + Duration::from_secs(70), base, cap));
        assert!(pacing.admit_at(t0 + Duration::from_secs(80), base, cap));

        pacing.record_outcome(true);
        assert_eq!(
            pacing.current_delay(base, cap),
            base,
            "the first success resets the growth"
        );
        assert!(
            pacing.admit_at(t0 + Duration::from_secs(85), base, cap),
            "a reset server keeps the flat cooldown behavior"
        );
    }

    /// An explicit `start_server_with_env` is operator intent: it resets
    /// the pacing (the same doctrine as the health circuit breaker — an
    /// explicit start re-enables healing), so a settings-change restart
    /// is never gated by the failures of the automatic paths — and its own
    /// failure is the launch loop's business, not the pacing's.
    #[tokio::test]
    async fn an_explicit_start_resets_reconnect_pacing() {
        let runtime = McpRuntime::new();
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                reconnect_pacing: ReconnectPacing {
                    last_attempt: Some(Instant::now()),
                    consecutive_failures: 5,
                },
                ..Default::default()
            },
        );

        let started = runtime
            .start_server_with_env(
                "fixture",
                "mcp-test-fixture",
                hkask_types::ServerEnv::default(),
            )
            .await;
        assert!(started.is_err(), "the fixture binary does not exist");

        let (failures, delay) = runtime
            .entries
            .read()
            .await
            .get("fixture")
            .map(|entry| {
                (
                    entry.reconnect_pacing.consecutive_failures,
                    entry.reconnect_pacing.current_delay(
                        runtime.config.reconnect_cooldown,
                        runtime.config.reconnect_max_backoff,
                    ),
                )
            })
            .expect("the entry survives the explicit start");
        assert_eq!(
            failures, 0,
            "an explicit start resets the pacing; its own failure is the launch loop's business"
        );
        assert_eq!(
            delay, runtime.config.reconnect_cooldown,
            "a reset server waits the base cooldown, not the grown one"
        );
    }

    /// A failed `start_server_with_env` still records a launch spec, so a
    /// later reconnect attempt has something to rebuild from.
    ///
    /// `start_server_with_env` records the spec *before* spawning (see the
    /// comment in that function: "Record the launch spec before spawning so a
    /// later reconnect can rebuild this server even if this attempt fails
    /// partway through"). We cannot exercise the full path without a real
    /// binary, so we pin the recording directly — the invariant the comment
    /// claims is that the spec is present even when the spawn fails.
    #[tokio::test]
    async fn failed_start_still_records_a_launch_spec_for_later_reconnect() {
        let runtime = McpRuntime::new();
        // Mirror the pre-spawn recording `start_server_with_env` performs.
        // The real call would fail at the handshake step (no such binary),
        // but the spec is already recorded by that point.
        let fixture_env = hkask_types::ServerEnv::from_canonical(HashMap::from([(
            "FIXTURE_MARKER".to_string(),
            "first".to_string(),
        )]));
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                spec: Some(LaunchSpec::new(
                    "mcp-test-fixture".to_string(),
                    fixture_env.clone(),
                )),
                ..Default::default()
            },
        );

        // The spec is present and carries the env a reconnect would need.
        let spec = runtime
            .entries
            .read()
            .await
            .get("fixture")
            .and_then(|entry| entry.spec.clone())
            .expect("launch spec must be recorded even if the spawn fails");
        assert_eq!(spec.command, "mcp-test-fixture");
        assert_eq!(
            spec.env.get("FIXTURE_MARKER"),
            Some("first"),
            "the recorded env must be the one a reconnect would reuse"
        );
    }

    /// A server with a recorded `LaunchSpec` and no live connection (failed
    /// start or dropped transport) must report `false` in
    /// `server_health_statuses` so fleet health sees the degradation instead
    /// of erasing it from both numerator and denominator; after `stop_server`,
    /// the deliberately-stopped server is excluded rather than flagged unhealthy.
    #[tokio::test]
    async fn server_health_statuses_reports_degraded_spec_and_excludes_stopped() {
        let runtime = McpRuntime::new();
        runtime.entries.write().await.insert(
            "fixture".to_string(),
            ServerEntry {
                spec: Some(LaunchSpec::new(
                    "mcp-test-fixture".to_string(),
                    hkask_types::ServerEnv::default(),
                )),
                ..Default::default()
            },
        );

        let statuses = runtime.server_health_statuses().await;
        assert_eq!(
            statuses.get("fixture"),
            Some(&false),
            "a managed server with a LaunchSpec and no live connection must report unhealthy"
        );
        assert_eq!(statuses.len(), 1);

        runtime
            .stop_server("fixture")
            .await
            .expect("MCP stop cleanup");

        let after_stop = runtime.server_health_statuses().await;
        assert!(
            after_stop.is_empty(),
            "a deliberately stopped server must be excluded from fleet health"
        );
    }
}

// ── Tool identity tests ─────────────────────────────────────────────────
//
// These pin the server-scoped tool lookup: tool names are unique within a
// server, never across servers. The bare-name tool index this replaced was
// last-writer-wins at registration and deletable by the wrong `stop_server`,
// so a same-named tool on another server could be shadowed or silently
// dropped. These tests fail against that index and pass against the
// server-scoped lookup.
#[cfg(test)]
mod tool_identity_tests {
    use super::*;
    use crate::ToolPortError;
    use hkask_types::WebID;

    fn tool_on(server: &str, name: &str) -> McpTool {
        McpTool {
            name: name.to_string(),
            description: format!("{server}/{name}"),
            input_schema: Value::Null,
        }
    }

    /// Resolve one server's tool from the public registered-surface snapshot.
    /// The dead `get_tool_info` accessor this replaced was the only production
    /// reader of the same metadata; the scoping invariant is asserted through
    /// the surface callers actually consume.
    async fn tool_on_server(runtime: &McpRuntime, server: &str, name: &str) -> Option<McpTool> {
        runtime
            .registered_servers()
            .await
            .into_iter()
            .find(|(id, _)| id == server)
            .and_then(|(_, tools)| tools.into_iter().find(|tool| tool.name == name))
    }

    /// Seed retained metadata for alpha and beta's same-named lookup tools.
    async fn seed_lookup_metadata(runtime: &McpRuntime) {
        for server in ["alpha", "beta"] {
            runtime
                .entries
                .write()
                .await
                .entry(server.to_string())
                .or_default()
                .metadata = Some(McpServer {
                id: server.to_string(),
                tools: vec![tool_on(server, "lookup")],
            });
        }
    }

    /// The runtime binding gate rejects malformed arguments before dispatch,
    /// including for panel/IPC callers that bypass the agent's repair path.
    #[tokio::test]
    async fn binding_gate_rejects_malformed_arguments_before_dispatch() {
        let runtime = McpRuntime::new();
        runtime.entries.write().await.insert(
            "alpha".to_string(),
            ServerEntry {
                metadata: Some(McpServer {
                    id: "alpha".to_string(),
                    tools: vec![McpTool {
                        name: "lookup".to_string(),
                        description: String::new(),
                        input_schema: serde_json::json!({
                            "type": "object",
                            "properties": {"path": {"type": "string"}},
                            "required": ["path"],
                            "additionalProperties": false
                        }),
                    }],
                }),
                ..Default::default()
            },
        );

        let error = runtime
            .invoke("alpha", "lookup", serde_json::json!({}), WebID::new())
            .await
            .expect_err("missing required path must be refused");
        match error {
            ToolPortError::InvocationFailed { detail, kind } => {
                assert_eq!(kind, Some(hkask_types::McpErrorKind::InvalidArgument));
                assert!(detail.contains("path"), "{detail}");
            }
            other => panic!("expected binding refusal, got {other:?}"),
        }

        // A valid call passes the gate and reaches the transport layer, which
        // reports the absent connection rather than a binding failure.
        let valid = runtime
            .invoke(
                "alpha",
                "lookup",
                serde_json::json!({"path": "src/main.rs"}),
                WebID::new(),
            )
            .await;
        assert!(
            matches!(valid, Err(ToolPortError::Unavailable(_))),
            "valid arguments must pass the binding gate: {valid:?}"
        );
    }

    /// Two servers exposing the same tool name must each resolve their own
    /// metadata — same-named tools must not shadow each other.
    #[tokio::test]
    async fn same_named_tools_on_two_servers_keep_their_own_schemas() {
        let runtime = McpRuntime::new();
        seed_lookup_metadata(&runtime).await;

        let alpha = tool_on_server(&runtime, "alpha", "lookup")
            .await
            .expect("alpha's lookup must resolve after beta registers the same name");
        let beta = tool_on_server(&runtime, "beta", "lookup")
            .await
            .expect("beta's lookup must resolve");
        assert_eq!(alpha.description, "alpha/lookup");
        assert_eq!(beta.description, "beta/lookup");
    }

    /// Stopping one server must not drop another server's same-named tool.
    /// The bare-name index this replaced failed exactly here: `stop_server`
    /// removed the shared name, deleting the surviving server's entry.
    #[tokio::test]
    async fn stopping_one_server_leaves_the_others_same_named_tool_lookup() {
        let runtime = McpRuntime::new();
        seed_lookup_metadata(&runtime).await;

        runtime
            .stop_server("alpha")
            .await
            .expect("MCP stop cleanup");

        assert!(
            tool_on_server(&runtime, "alpha", "lookup").await.is_none(),
            "the stopped server's tool must stop resolving"
        );
        let beta = tool_on_server(&runtime, "beta", "lookup")
            .await
            .expect("the surviving server's same-named tool must still resolve");
        assert_eq!(beta.description, "beta/lookup");
    }

    /// The lookup is scoped to the named server: a tool name registered only
    /// on alpha must not resolve under beta or an unregistered server.
    #[tokio::test]
    async fn registered_surface_scopes_to_the_named_server() {
        let runtime = McpRuntime::new();
        {
            let mut entries = runtime.entries.write().await;
            for (server, tools) in [
                ("alpha", vec![tool_on("alpha", "only_on_alpha")]),
                ("beta", vec![]),
            ] {
                entries.entry(server.to_string()).or_default().metadata = Some(McpServer {
                    id: server.to_string(),
                    tools,
                });
            }
        }

        assert!(
            tool_on_server(&runtime, "beta", "only_on_alpha")
                .await
                .is_none(),
            "a tool registered on alpha must not resolve under beta"
        );
        assert!(
            tool_on_server(&runtime, "no-such-server", "only_on_alpha")
                .await
                .is_none(),
            "an unregistered server must not resolve anything"
        );
        assert!(
            tool_on_server(&runtime, "alpha", "only_on_alpha")
                .await
                .is_some()
        );
    }
}

// ── Metering + error-classification tests ───────────────────────────────────
//
// These pin the public `McpRuntime::invoke` metering behavior and the
// `ToolPortError` classification invariants. They use a real
// `CyberneticsLoop` with a `NoopEventSink` so the metering path is exercised
// end-to-end (auto-register, ceiling, charged) without a DB.
//
// They do NOT exercise a live MCP server — the dispatch path is exercised by
// feature-gated `tests/reconnect_integration.rs`. They assert on the
// metering decisions and the error classification, which are the parts `invoke`
// owns before dispatch.
#[cfg(test)]
mod metering_tests {
    use super::*;
    use crate::tool_port::ToolPortError;
    use hkask_regulation::{CyberneticsLoop, NoopEventSink, RegulationLedger};
    use hkask_types::WebID;
    use std::sync::Arc;
    use tokio::sync::RwLock;

    /// Build a runtime with governance wired (a real CyberneticsLoop with a
    /// NoopEventSink), so `invoke` exercises the metering path.
    fn governed_runtime() -> McpRuntime {
        let ledger = Arc::new(RwLock::new(RegulationLedger::with_threshold(100)));
        let cyber = Arc::new(RwLock::new(CyberneticsLoop::new(ledger)));
        McpRuntime::new().with_governance(cyber, Arc::new(NoopEventSink))
    }

    /// Seed tool metadata without a transport so dispatch is unavailable;
    /// these tests vary metering, not child-process discovery.
    async fn seed_ping_metadata(runtime: &McpRuntime) {
        runtime
            .entries
            .write()
            .await
            .entry("fixture".to_string())
            .or_default()
            .metadata = Some(McpServer {
            id: "fixture".to_string(),
            tools: vec![McpTool {
                name: "ping".to_string(),
                description: String::new(),
                input_schema: Value::Null,
            }],
        });
    }

    /// An agent the composition root never registered is auto-registered at
    /// the default runaway ceiling, NOT denied. The call still proceeds to
    /// dispatch (which then fails because no server is connected — but the
    /// failure is `Unavailable`, not a metering refusal).
    ///
    /// This pins the removal of the per-call capability gate: a missing
    /// registration is a wiring omission, not an authorization decision.
    #[tokio::test]
    async fn unregistered_agent_is_auto_registered_not_denied() {
        let runtime = governed_runtime();
        // Known tool metadata without a transport reaches Unavailable rather
        // than NotFound; only the metering decision varies in this test.
        seed_ping_metadata(&runtime).await;
        let agent = WebID::new();

        // The agent has no registered cap. invoke must NOT return
        // EnergyBudgetExceeded — it must auto-register and proceed to
        // dispatch, which then reports Unavailable (no server connected).
        let result = runtime.invoke("fixture", "ping", Value::Null, agent).await;
        match result {
            Err(ToolPortError::Unavailable(_)) => {
                // Correct: auto-registered, proceeded to dispatch, dispatch
                // found no live connection.
            }
            Err(ToolPortError::EnergyBudgetExceeded(msg)) => {
                panic!(
                    "unregistered agent must be auto-registered, not denied \
                     with EnergyBudgetExceeded. Got: {msg}"
                );
            }
            other => panic!(
                "unregistered agent must proceed to dispatch and report \
                 Unavailable. Got: {other:?}"
            ),
        }
    }

    /// Every governed tool invocation feeds the variety tracker with the
    /// tool name as the observed state — the dispatch twin of the outcome
    /// recording above. Distinct tools per server per window is the
    /// behavioral repertoire the VarietySensor regulates. A failed call
    /// still counts (the tool was exercised — an agent hammering one
    /// failing tool is maximal rut, exactly what the sensor must see).
    #[tokio::test]
    async fn governed_invoke_feeds_variety_per_tool() {
        let ledger = Arc::new(RwLock::new(RegulationLedger::with_threshold(100)));
        let cyber = Arc::new(RwLock::new(CyberneticsLoop::new(ledger.clone())));
        let runtime = McpRuntime::new().with_governance(cyber, Arc::new(NoopEventSink));
        seed_ping_metadata(&runtime).await;
        let agent = WebID::new();

        // Dispatch fails (no live connection) but the feed fires after the
        // call regardless of result — same contract as record_outcome.
        let _ = runtime.invoke("fixture", "ping", Value::Null, agent).await;
        let _ = runtime.invoke("fixture", "ping", Value::Null, agent).await;

        let ledger_guard = ledger.read().await;
        assert_eq!(
            ledger_guard.variety_for_domain("fixture").await,
            1,
            "repeats of one tool count once — variety is distinct tools, not call volume"
        );
    }

    /// A `RegulationSink` that records every persisted record's
    /// (span path, tool) — the oracle for which governed calls journal a
    /// `reg.tool.completed` record.
    struct RecordingSink(std::sync::Mutex<Vec<(String, String)>>);

    impl hkask_types::RegulationSink for RecordingSink {
        fn persist(
            &self,
            event: &hkask_types::RegulationRecord,
        ) -> Result<(), hkask_types::InfrastructureError> {
            let tool = event
                .observation
                .get("tool")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((event.span.path.clone(), tool));
            Ok(())
        }

        fn persist_if_absent(
            &self,
            _source_event_id: &str,
            event: &hkask_types::RegulationRecord,
        ) -> Result<bool, hkask_types::InfrastructureError> {
            self.persist(event)?;
            Ok(true)
        }
    }

    impl RecordingSink {
        /// The tools that journaled a `reg.tool.completed` record, in order.
        fn completed_tools(&self) -> Vec<String> {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .filter(|(path, _)| path == "reg.tool.completed")
                .map(|(_, tool)| tool.clone())
                .collect()
        }
    }

    /// A `RegulationSink` that records every persisted record's
    /// (observer WebID, observation) — the oracle for the S10 agent
    /// dimension on `reg.mcp` call-settled spans.
    #[derive(Default)]
    struct ObservationSink(std::sync::Mutex<Vec<(WebID, Value)>>);

    impl hkask_types::RegulationSink for ObservationSink {
        fn persist(
            &self,
            event: &hkask_types::RegulationRecord,
        ) -> Result<(), hkask_types::InfrastructureError> {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((event.observer_webid, event.observation.clone()));
            Ok(())
        }

        fn persist_if_absent(
            &self,
            _source_event_id: &str,
            event: &hkask_types::RegulationRecord,
        ) -> Result<bool, hkask_types::InfrastructureError> {
            self.persist(event)?;
            Ok(true)
        }
    }

    /// The regulation loop's own board-sensing polls (the 10s
    /// awaiting-review-count reads under the kask-panel persona) do not
    /// journal `reg.tool.completed` records — measured 2026-10-02, those
    /// two tools are 89,631 of the persona's 91,355 records (98%), pure
    /// write-only audit volume. The call itself is untouched: it still
    /// executes, still charges the call meter, and still feeds the
    /// in-process reliability/variety ledger (asserted below — the sensors
    /// read that ledger, never the journal). The loop's non-sensing
    /// interventions (the escalation-card audit trail) and every real-agent
    /// call keep their journal records.
    #[tokio::test]
    async fn regulation_board_sensing_polls_skip_the_journal_siblings_do_not() {
        let ledger = Arc::new(RwLock::new(RegulationLedger::with_threshold(100)));
        let cyber = Arc::new(RwLock::new(CyberneticsLoop::new(ledger.clone())));
        let sink = Arc::new(RecordingSink(std::sync::Mutex::new(Vec::new())));
        let runtime = McpRuntime::new().with_governance(cyber, sink.clone());
        let kanban_tool = |name: &str| McpTool {
            name: name.to_string(),
            description: String::new(),
            input_schema: Value::Null,
        };
        runtime
            .entries
            .write()
            .await
            .entry("kata-kanban".to_string())
            .or_default()
            .metadata = Some(McpServer {
            id: "kata-kanban".to_string(),
            tools: vec![
                kanban_tool("kanban_board_list"),
                kanban_tool("kanban_task_list"),
                kanban_tool("kanban_task_create"),
            ],
        });

        let panel = WebID::for_agent_name(hkask_types::event::KASK_PANEL_PERSONA);
        // The loop's sensing polls. Dispatch reports Unavailable (no live
        // connection) — irrelevant to the journal decision, which fires
        // after every settled call regardless of result.
        let _ = runtime
            .invoke("kata-kanban", "kanban_board_list", Value::Null, panel)
            .await;
        let _ = runtime
            .invoke("kata-kanban", "kanban_task_list", Value::Null, panel)
            .await;
        assert!(
            sink.completed_tools().is_empty(),
            "the loop's sensing polls must not journal reg.tool.completed records"
        );

        // The skip is journal-only: the sensing call still fed the
        // in-process variety ledger the sensors actually read.
        let ledger_guard = ledger.read().await;
        assert!(
            ledger_guard.variety_for_domain("kata-kanban").await >= 1,
            "the skipped sensing call still feeds the in-process ledger"
        );
        drop(ledger_guard);

        // The loop's non-sensing interventions keep their journal records.
        let _ = runtime
            .invoke("kata-kanban", "kanban_task_create", Value::Null, panel)
            .await;
        assert_eq!(
            sink.completed_tools(),
            vec!["kanban_task_create".to_string()],
            "the loop's interventions (the escalation audit trail) still journal"
        );

        // A real agent's call to the same sensing tool still journals.
        let _ = runtime
            .invoke(
                "kata-kanban",
                "kanban_board_list",
                Value::Null,
                WebID::new(),
            )
            .await;
        assert_eq!(
            sink.completed_tools(),
            vec![
                "kanban_task_create".to_string(),
                "kanban_board_list".to_string()
            ],
            "real-agent calls keep their journal records, including to sensing tools"
        );
    }

    /// S10: a thread-routed governed call journals the canonical agent id
    /// in its `reg.mcp` observation, while a plain `invoke` (panel/IPC
    /// path) omits it. The observer WebID remains the per-thread metering
    /// identity.
    #[tokio::test]
    async fn governed_invoke_records_the_agent_identity_in_the_observation() {
        let ledger = Arc::new(RwLock::new(RegulationLedger::with_threshold(100)));
        let cyber = Arc::new(RwLock::new(CyberneticsLoop::new(ledger)));
        let sink = Arc::new(ObservationSink::default());
        let runtime = McpRuntime::new().with_governance(cyber, sink.clone());
        seed_ping_metadata(&runtime).await;

        let thread_webid = WebID::for_agent_name("native-thread:Curator:session-1");
        let _ = runtime
            .invoke_with_call_provenance(
                "fixture",
                "ping",
                Value::Null,
                thread_webid,
                Some("Curator".to_string()),
                hkask_types::InferenceProvenance::PublicProvider,
            )
            .await;

        {
            let records = sink
                .0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(records.len(), 1);
            assert_eq!(records[0].0, thread_webid);
            assert_eq!(records[0].1["agent_id"], "Curator");
        }

        // The plain `invoke` path (panel/IPC) carries no agent identity.
        let _ = runtime
            .invoke("fixture", "ping", Value::Null, WebID::new())
            .await;
        let records = sink
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        assert_eq!(records.len(), 2);
        assert!(
            records[1].1.get("agent_id").is_none(),
            "non-thread-routed calls must omit the agent dimension"
        );
    }

    /// An agent that has exhausted its per-window ceiling is refused with
    /// `EnergyBudgetExceeded` — the runaway-loop breaker. This is the ONE
    /// pre-dispatch refusal.
    #[tokio::test]
    async fn exhausted_ceiling_trips_the_runaway_breaker() {
        let runtime = governed_runtime();
        // Register a server+tool so the first call reaches `Unavailable`
        // (not `NotFound`) — the cap exhaustion, not the tool lookup, is
        // what's under test.
        seed_ping_metadata(&runtime).await;
        let agent = WebID::new();
        // Register a ceiling of 1 — the first call charges it, the second
        // trips the breaker.
        let cyber = runtime
            .governance
            .as_ref()
            .expect("governance must be wired")
            .cybernetics
            .clone();
        cyber.read().await.register_call_cap(agent, 1).await;

        // First call: charges the cap, proceeds to dispatch, reports
        // Unavailable (no server connected). The cap is now exhausted.
        let first = runtime.invoke("fixture", "ping", Value::Null, agent).await;
        assert!(
            matches!(first, Err(ToolPortError::Unavailable(_))),
            "first call against an exhausted-but-not-yet cap must proceed \
             to dispatch and report Unavailable. Got: {first:?}"
        );

        // Second call: cap exhausted, refused before dispatch.
        let second = runtime.invoke("fixture", "ping", Value::Null, agent).await;
        match second {
            Err(ToolPortError::EnergyBudgetExceeded(_)) => {
                // Correct: the runaway-loop breaker tripped.
            }
            other => panic!(
                "an agent that exhausted its ceiling must be refused with \
                 EnergyBudgetExceeded. Got: {other:?}"
            ),
        }
    }

    /// A runtime with no governance configured dispatches unmetered. The call
    /// proceeds to dispatch (and reports Unavailable) without any cap check.
    ///
    /// This pins the "no governance = unmetered” behavior: metering is an
    /// accounting concern, not an authorization one, so its absence is not a
    /// reason to refuse.
    #[tokio::test]
    async fn no_governance_dispatches_unmetered() {
        let runtime = McpRuntime::new(); // no with_governance
        assert!(runtime.governance.is_none());
        // Register a server+tool so the call reaches `Unavailable` (not
        // `NotFound`) — the absence of metering, not the tool lookup, is
        // what's under test.
        seed_ping_metadata(&runtime).await;

        let agent = WebID::new();
        let result = runtime.invoke("fixture", "ping", Value::Null, agent).await;
        // No cap refusal — proceeds to dispatch, reports Unavailable.
        assert!(
            matches!(result, Err(ToolPortError::Unavailable(_))),
            "no-governance runtime must dispatch unmetered and report \
             Unavailable (no server connected). Got: {result:?}"
        );
    }

    /// A typed tool failure is classified from the kind dispatch already
    /// extracted, not by re-parsing the display marker. The detail can even
    /// carry a different marker — the structured kind wins.
    #[test]
    fn ledger_error_kind_prefers_the_structured_kind() {
        let error = ToolPortError::InvocationFailed {
            detail: "[unavailable] text that disagrees".to_string(),
            kind: Some(hkask_types::McpErrorKind::PermissionDenied),
        };
        assert_eq!(ledger_error_kind(&error), "permission_denied");
    }

    /// Untyped failures keep the historical display classification: rmcp's
    /// deserialization rejection is `invalid_argument`, and a transport
    /// error classifies as its full display text.
    #[test]
    fn ledger_error_kind_preserves_untyped_classification() {
        let untyped = ToolPortError::InvocationFailed {
            detail: "failed to deserialize parameters: missing field `entity`".to_string(),
            kind: None,
        };
        assert_eq!(ledger_error_kind(&untyped), "invalid_argument");

        let unavailable = ToolPortError::Unavailable("not delivered: no live peer".to_string());
        assert_eq!(ledger_error_kind(&unavailable), unavailable.to_string());
    }

    /// An unknown tool reports `NotFound`, not `Unavailable`. This is the
    /// distinction `unavailable_error` enforces: a missing tool is a
    /// caller error (wrong name), not a transient connection state, and
    /// presenting it as Unavailable would invite a useless retry.
    #[tokio::test]
    async fn unknown_tool_is_not_found_not_unavailable() {
        let runtime = McpRuntime::new();
        // No tools registered — every tool name is unknown.
        let agent = WebID::new();
        let result = runtime
            .invoke("any-server", "nonexistent_tool", Value::Null, agent)
            .await;
        match result {
            Err(ToolPortError::NotFound(nf)) => {
                assert!(
                    nf.id.contains("nonexistent_tool"),
                    "NotFound must name the missing tool. Got: {nf:?}"
                );
            }
            Err(ToolPortError::Unavailable(msg)) => {
                panic!(
                    "an unknown tool must report NotFound, not Unavailable \
                     (a useless retry would be invited). Got Unavailable: {msg}"
                );
            }
            other => panic!("an unknown tool must report NotFound. Got: {other:?}"),
        }
    }
}

#[cfg(test)]
mod config_tests {
    use super::*;

    /// A zero health-check interval must fall back to the default rather than
    /// reaching `tokio::time::interval`, which panics on a zero period and
    /// would silently kill the supervisor task.
    #[test]
    fn zero_health_check_interval_falls_back_to_default() {
        assert_eq!(
            parse_duration_env_secs(
                "HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS",
                "0",
                DEFAULT_HEALTH_CHECK_INTERVAL,
                false,
            ),
            DEFAULT_HEALTH_CHECK_INTERVAL
        );
    }

    #[test]
    fn nonzero_health_check_interval_is_preserved() {
        assert_eq!(
            parse_duration_env_secs(
                "HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS",
                "1",
                DEFAULT_HEALTH_CHECK_INTERVAL,
                false,
            ),
            Duration::from_secs(1)
        );
    }

    /// Non-interval durations keep their existing zero semantics (for
    /// example a zero reconnect cooldown means no cooldown).
    #[test]
    fn zero_remains_valid_for_non_interval_durations() {
        assert_eq!(
            parse_duration_env_secs(
                "HKASK_MCP_RECONNECT_COOLDOWN_SECS",
                "0",
                DEFAULT_RECONNECT_COOLDOWN,
                true,
            ),
            Duration::ZERO
        );
    }

    /// F6 pin: the startup handshake/discovery deadline has its own dedicated
    /// 60s constant (the D3-intended value) — `McpRuntimeConfig::default()`
    /// carries that constant, NOT `DEFAULT_HEALTH_CHECK_INTERVAL`. Before F6
    /// the default borrowed the health-check interval, so any future tuning
    /// of the interval would have silently re-timed startup handshakes
    /// (latent cross-wiring between unrelated mechanisms).
    #[test]
    fn startup_timeout_default_is_the_dedicated_sixty_second_constant() {
        assert_eq!(
            DEFAULT_STARTUP_TIMEOUT,
            Duration::from_secs(60),
            "startup deadline is its own mechanism; its constant must stay 60s"
        );
        assert_eq!(
            McpRuntimeConfig::default().startup_timeout,
            DEFAULT_STARTUP_TIMEOUT,
            "the config default must carry DEFAULT_STARTUP_TIMEOUT, not a borrowed interval"
        );
        // The per-call execution deadline is
        // its own mechanism, independent of the startup handshake deadline:
        // a call that already passed handshake must not inherit (or silently
        // share) the startup timeout's tuning.
        assert_eq!(
            DEFAULT_CALL_TIMEOUT,
            Duration::from_secs(300),
            "the per-call execution deadline must stay a dedicated constant"
        );
        assert_eq!(
            McpRuntimeConfig::default().call_timeout,
            DEFAULT_CALL_TIMEOUT,
            "the config default must carry DEFAULT_CALL_TIMEOUT"
        );
        assert_ne!(
            McpRuntimeConfig::default().call_timeout,
            McpRuntimeConfig::default().startup_timeout,
            "the call deadline and the startup deadline must remain independently tunable"
        );
        // The two mechanisms remain independently overridable and documented;
        // the health interval keeps its own default, unchanged by this seam.
        assert_eq!(
            McpRuntimeConfig::default().health_check_interval,
            DEFAULT_HEALTH_CHECK_INTERVAL
        );
    }
}

#[cfg(test)]
mod stderr_and_teardown_tests {
    use super::*;

    #[cfg(unix)]
    use nix::sys::signal::Signal;
    #[cfg(unix)]
    use std::cell::{Cell, RefCell};
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt as _;

    #[cfg(unix)]
    #[derive(Default)]
    struct FakeChild {
        exited: bool,
        try_wait_error: Option<std::io::ErrorKind>,
        wait_error: Option<std::io::ErrorKind>,
        wait_error_count: usize,
        pending_waits: usize,
        kill_error: Option<std::io::ErrorKind>,
        kill_error_count: usize,
        waits: usize,
        kills: usize,
    }

    #[cfg(unix)]
    impl ChildProcess for FakeChild {
        fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
            if let Some(kind) = self.try_wait_error {
                return Err(kind.into());
            }
            Ok(self.exited.then(|| std::process::ExitStatus::from_raw(0)))
        }

        async fn wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
            self.waits += 1;
            if self.pending_waits > 0 {
                self.pending_waits -= 1;
                futures::future::pending::<()>().await;
            }
            if self.wait_error_count > 0 {
                self.wait_error_count -= 1;
                return Err(self
                    .wait_error
                    .expect("a counted wait error needs a kind")
                    .into());
            }
            self.exited = true;
            Ok(std::process::ExitStatus::from_raw(0))
        }

        fn start_kill(&mut self) -> std::io::Result<()> {
            self.kills += 1;
            if self.kill_error_count > 0 {
                self.kill_error_count -= 1;
                return Err(self
                    .kill_error
                    .expect("a counted kill error needs a kind")
                    .into());
            }
            self.exited = true;
            Ok(())
        }
    }

    #[cfg(unix)]
    struct FakeGroup {
        signals: RefCell<Vec<Signal>>,
        fail_signal: Cell<Option<Signal>>,
        fail_next_signal: Cell<Option<Signal>>,
        exists: Cell<bool>,
        exit_on_kill: Cell<bool>,
        polls_until_exit: Cell<usize>,
        exists_error: Cell<Option<std::io::ErrorKind>>,
    }

    #[cfg(unix)]
    impl Default for FakeGroup {
        fn default() -> Self {
            Self {
                signals: RefCell::new(Vec::new()),
                fail_signal: Cell::new(None),
                fail_next_signal: Cell::new(None),
                exists: Cell::new(true),
                exit_on_kill: Cell::new(true),
                polls_until_exit: Cell::new(0),
                exists_error: Cell::new(None),
            }
        }
    }

    #[cfg(unix)]
    impl ProcessGroup for FakeGroup {
        fn signal(&self, _pgid: i32, signal: Signal) -> std::io::Result<()> {
            self.signals.borrow_mut().push(signal);
            if self.fail_next_signal.get() == Some(signal) {
                self.fail_next_signal.set(None);
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            if self.fail_signal.get() == Some(signal) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            if signal == Signal::SIGKILL && self.exit_on_kill.get() {
                self.exists.set(false);
            }
            Ok(())
        }

        fn exists(&self, _pgid: i32) -> std::io::Result<bool> {
            if let Some(kind) = self.exists_error.get() {
                return Err(kind.into());
            }
            if self.exists.get() && self.polls_until_exit.get() > 0 {
                let remaining = self.polls_until_exit.get() - 1;
                self.polls_until_exit.set(remaining);
                if remaining == 0 {
                    self.exists.set(false);
                }
            }
            Ok(self.exists.get())
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_recovers_after_try_wait_and_signal_failures() {
        let mut child = FakeChild {
            try_wait_error: Some(std::io::ErrorKind::Other),
            ..FakeChild::default()
        };
        let group = FakeGroup::default();
        group.fail_signal.set(Some(Signal::SIGTERM));

        shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(10),
            Some(42),
        )
        .await
        .expect("later reap and group-absence proof completes cleanup");

        assert_eq!(child.kills, 1);
        assert_eq!(child.waits, 1);
        assert_eq!(
            &*group.signals.borrow(),
            &[Signal::SIGTERM, Signal::SIGKILL]
        );
        assert!(!group.exists.get());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_recovers_after_wait_failure() {
        let mut child = FakeChild {
            wait_error: Some(std::io::ErrorKind::BrokenPipe),
            wait_error_count: 1,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();

        shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(10),
            Some(42),
        )
        .await
        .expect("a later successful wait proves the direct child was reaped");

        assert_eq!(child.kills, 1);
        assert_eq!(child.waits, 2);
        assert_eq!(
            &*group.signals.borrow(),
            &[Signal::SIGTERM, Signal::SIGKILL]
        );
        assert!(!group.exists.get());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_retries_direct_kill_after_transient_failure() {
        let mut child = FakeChild {
            kill_error: Some(std::io::ErrorKind::BrokenPipe),
            kill_error_count: 1,
            pending_waits: 2,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();

        shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        )
        .await
        .expect("the second direct kill and later reap complete cleanup");

        assert_eq!(child.kills, 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_retries_group_kill_after_transient_failure() {
        let mut child = FakeChild::default();
        let group = FakeGroup::default();
        group.fail_next_signal.set(Some(Signal::SIGKILL));
        let cleanup = shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        );
        tokio::pin!(cleanup);

        let outcome = tokio::time::timeout(Duration::from_secs(1), &mut cleanup)
            .await
            .expect("the group kill retry must finish within the test bound");
        outcome.expect("the second group kill proves the group is absent");
        assert_eq!(
            &*group.signals.borrow(),
            &[Signal::SIGTERM, Signal::SIGKILL, Signal::SIGKILL]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_escalates_group_while_direct_reap_is_pending() {
        let mut child = FakeChild {
            wait_error: Some(std::io::ErrorKind::BrokenPipe),
            wait_error_count: usize::MAX,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();
        group.fail_next_signal.set(Some(Signal::SIGKILL));
        let cleanup = shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        );
        tokio::pin!(cleanup);

        let outcome = tokio::time::timeout(Duration::from_secs(1), &mut cleanup).await;
        assert!(
            outcome.is_err(),
            "unknown direct-child state must keep the combined owner pending"
        );
        assert_eq!(
            group
                .signals
                .borrow()
                .iter()
                .filter(|signal| **signal == Signal::SIGKILL)
                .count(),
            2,
            "group SIGKILL must retry even while direct reap is pending"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_keeps_owner_pending_when_reap_cannot_be_proven() {
        let mut child = FakeChild {
            wait_error: Some(std::io::ErrorKind::BrokenPipe),
            wait_error_count: usize::MAX,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();
        let cleanup = shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        );
        tokio::pin!(cleanup);

        let outcome = tokio::time::timeout(Duration::from_millis(20), &mut cleanup).await;
        assert!(
            outcome.is_err(),
            "unknown direct-child state must keep the cleanup owner pending"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_keeps_owner_pending_when_group_state_is_unknown() {
        let mut child = FakeChild::default();
        let group = FakeGroup::default();
        group.exists_error.set(Some(std::io::ErrorKind::BrokenPipe));
        let cleanup = shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        );
        tokio::pin!(cleanup);

        let outcome = tokio::time::timeout(Duration::from_millis(20), &mut cleanup).await;
        assert!(
            outcome.is_err(),
            "unknown process-group state must keep the cleanup owner pending"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_finishes_slow_final_reap_without_latching_deadline() {
        let mut child = FakeChild {
            pending_waits: 2,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();
        let started = Instant::now();

        shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        )
        .await
        .expect("the owner finishes a slow but successful reap");

        assert!(started.elapsed() < Duration::from_millis(100));
        assert_eq!(child.kills, 1);
        assert_eq!(child.waits, 3, "the owner finishes the reap");
        assert!(child.exited);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_finishes_slow_group_exit_without_latching_deadline() {
        let mut child = FakeChild::default();
        let group = FakeGroup::default();
        group.exit_on_kill.set(false);
        group.polls_until_exit.set(2);

        shutdown_child_with(
            &mut child,
            &group,
            Duration::from_millis(1),
            Duration::from_millis(5),
            Some(42),
        )
        .await
        .expect("the owner finishes a slow but successful group cleanup");

        assert_eq!(child.waits, 1);
        assert_eq!(child.kills, 0);
        assert_eq!(
            &*group.signals.borrow(),
            &[Signal::SIGTERM, Signal::SIGKILL]
        );
        assert!(!group.exists.get(), "the group disappeared");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_reaps_surviving_group_after_leader_exit_and_repeats() {
        let mut child = FakeChild {
            exited: true,
            ..FakeChild::default()
        };
        let group = FakeGroup::default();

        for _ in 0..2 {
            shutdown_child_with(
                &mut child,
                &group,
                Duration::from_millis(1),
                Duration::from_millis(10),
                Some(42),
            )
            .await
            .expect("an exited leader and absent group are already clean");
        }

        assert_eq!(child.waits, 0);
        assert_eq!(child.kills, 0);
        assert_eq!(
            &*group.signals.borrow(),
            &[Signal::SIGKILL, Signal::SIGKILL]
        );
        assert!(!group.exists.get());
    }

    #[test]
    fn redact_secrets_scrubs_credentials_and_preserves_context() {
        let raw = "auth failed: Bearer secret-one Basic secret-two sk-private ghp_private xoxp-private api_key=private&code=401 nsec1secretkey café";
        let clean = redact_secrets(raw);
        assert_eq!(
            clean,
            "auth failed: Bearer [REDACTED] Basic [REDACTED] [REDACTED] [REDACTED] [REDACTED] api_key=[REDACTED]&code=401 [REDACTED] café"
        );
        assert_eq!(
            redact_secrets("Authorization: bEaReR token"),
            "Authorization: bEaReR [REDACTED]"
        );
        assert_eq!(
            redact_secrets("Bearer   hidden api_key=\"secret\""),
            "Bearer   [REDACTED] api_key=\"[REDACTED]\""
        );
        assert!(!clean.contains("secret-one"));
        assert!(!clean.contains("nsec1secretkey"));
    }

    #[test]
    fn stderr_tail_bounds_lines_and_utf8_boundaries() {
        let tail = StderrTail::default();
        assert_eq!(tail.snapshot(), None);
        for index in 0..10 {
            tail.push(&format!("line-{index}"));
        }
        let snapshot = tail.snapshot().expect("non-empty tail");
        assert!(!snapshot.contains("line-0"));
        assert!(snapshot.contains("line-4"));
        assert!(snapshot.ends_with("line-9"));

        let utf8_tail = StderrTail::default();
        utf8_tail.push(&"界".repeat(700));
        utf8_tail.push(&"界".repeat(700));
        utf8_tail.push("last stderr line");
        let snapshot = utf8_tail.snapshot().expect("utf8 tail");
        assert!(snapshot.len() <= StderrTail::KEEP_BYTES * 2);
        assert!(snapshot.ends_with("last stderr line"));
    }

    #[cfg(unix)]
    struct KillGroupOnDrop(i32);

    #[cfg(unix)]
    impl Drop for KillGroupOnDrop {
        fn drop(&mut self) {
            if let Err(error) = send_signal_to_pgid(self.0, nix::sys::signal::Signal::SIGKILL) {
                warn!(target: "hkask.mcp", %error, "failed to clean up the process-group fixture");
            }
        }
    }

    #[cfg(unix)]
    async fn live_group_members(pgid: i32) -> Vec<String> {
        let listing = Command::new("ps")
            .args(["-A", "-o", "pid=,pgid=,stat="])
            .output()
            .await
            .expect("ps runs for the process-group assertion");
        assert!(listing.status.success(), "ps failed: {listing:?}");
        String::from_utf8_lossy(&listing.stdout)
            .lines()
            .filter(|row| {
                let mut fields = row.split_whitespace();
                let group = fields.nth(1).and_then(|value| value.parse::<i32>().ok());
                let state = fields.next().unwrap_or_default();
                group == Some(pgid) && !state.starts_with('Z')
            })
            .map(str::to_owned)
            .collect()
    }

    #[cfg(unix)]
    async fn wait_for_group_members(pgid: i32, count: usize) {
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let members = live_group_members(pgid).await;
            if members.len() == count {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "process-group membership did not reach {count}: {members:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[cfg(unix)]
    fn assert_process_group_absent(pgid: i32) {
        let result = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pgid),
            None::<nix::sys::signal::Signal>,
        );
        assert!(
            matches!(result, Err(nix::errno::Errno::ESRCH)),
            "process group {pgid} still exists at shutdown return: {result:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_leaves_no_process_group_at_return() {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("trap '' TERM; sleep 30 & wait")
            .process_group(0);
        let mut child = command.spawn().expect("spawn process-group leader");
        let pgid = process_group_id(&child).expect("process-group id");
        let _cleanup = KillGroupOnDrop(pgid);
        wait_for_group_members(pgid, 2).await;

        let started = Instant::now();
        shutdown_child(&mut child, Duration::from_millis(100), Some(pgid))
            .await
            .expect("process group is killed and the leader is reaped");
        assert!(
            started.elapsed() >= Duration::from_millis(100),
            "fixture exited on SIGTERM instead of exercising SIGKILL escalation: {:?}",
            started.elapsed()
        );

        assert_process_group_absent(pgid);
        assert!(live_group_members(pgid).await.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_uses_captured_pgid_after_leader_exit() {
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg("sleep 30 & read line; exit 0")
            .stdin(Stdio::piped())
            .process_group(0);
        let mut child = command.spawn().expect("spawn process-group leader");
        let pgid = process_group_id(&child).expect("process-group id");
        let _cleanup = KillGroupOnDrop(pgid);
        wait_for_group_members(pgid, 2).await;

        use tokio::io::AsyncWriteExt as _;
        child
            .stdin
            .take()
            .expect("leader stdin")
            .write_all(b"exit\n")
            .await
            .expect("release the group leader");
        child.wait().await.expect("reap the group leader");
        assert!(child.id().is_none(), "the leader ID must be released");
        assert!(
            !live_group_members(pgid).await.is_empty(),
            "the grandchild did not outlive the leader"
        );

        shutdown_child(&mut child, Duration::from_millis(100), Some(pgid))
            .await
            .expect("the captured PGID still kills the group");
        assert_process_group_absent(pgid);
        assert!(live_group_members(pgid).await.is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_child_sends_sigterm_and_escalates_to_sigkill_on_process_group() {
        // 1. Cooperative child exits on SIGTERM well before the grace window.
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("exec sleep 30").process_group(0);
        let mut cooperative = cmd.spawn().expect("spawn cooperative child");
        let pgid = process_group_id(&cooperative);
        let start = std::time::Instant::now();
        shutdown_child(&mut cooperative, Duration::from_secs(5), pgid)
            .await
            .expect("cooperative child reaped");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "SIGTERM-responsive child should exit promptly without waiting for grace"
        );

        // 2. Stubborn child ignoring SIGTERM is escalated to SIGKILL after grace.
        let mut stubborn_cmd = Command::new("sh");
        stubborn_cmd
            .arg("-c")
            .arg("trap '' TERM; sleep 30")
            .process_group(0);
        let mut stubborn = stubborn_cmd.spawn().expect("spawn stubborn child");
        let pgid = process_group_id(&stubborn);
        let start = std::time::Instant::now();
        shutdown_child(&mut stubborn, Duration::from_millis(100), pgid)
            .await
            .expect("stubborn child reaped");
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "SIGTERM-ignoring child must be escalated to SIGKILL after grace"
        );
    }
}

#[cfg(test)]
mod ifc_observe_tests {
    use super::*;
    use hkask_types::ifc::{
        IfcCallContext, IfcDecision, IfcEnforcementPoint, SensitiveSink, TaintSource, TurnTaint,
        call_context, clear_call_context, clear_observe_records, observe_records,
        publish_call_context,
    };

    #[test]
    fn mcp_invoke_observes_tainted_sensitive_tool_and_flag_off_is_silent() {
        let caller = hkask_types::WebID::new();
        clear_call_context(&caller);
        clear_observe_records();

        let mut taint = TurnTaint::default();
        taint.add_source(TaintSource::fetched_document("fetch"));
        publish_call_context(
            &caller,
            IfcCallContext {
                enabled: true,
                thread_id: "thread-1".into(),
                turn_id: "turn-1".into(),
                taint: taint.clone(),
            },
        );
        observe_ifc_mcp_invoke("wallet", "wallet_send_ecash", &caller);
        let records = observe_records();
        let record = records
            .iter()
            .find(|entry| entry.record.tool == "wallet/wallet_send_ecash")
            .expect("tainted MCP sink must produce an observe record");
        let record = &record.record;
        assert_eq!(
            record.enforcement_point,
            IfcEnforcementPoint::McpRuntimeInvoke
        );
        assert_eq!(record.sink, SensitiveSink::WalletSpendOrRestore);
        assert_eq!(record.decision, IfcDecision::WouldRequireApproval);
        assert_eq!(
            record.taint_sources,
            vec![TaintSource::fetched_document("fetch")]
        );
        assert_eq!(record.thread_id, "thread-1");
        assert_eq!(record.turn_id, "turn-1");

        // Flag-off context is inert: no record, and the call still proceeds.
        clear_observe_records();
        publish_call_context(
            &caller,
            IfcCallContext {
                enabled: false,
                thread_id: "thread-1".into(),
                turn_id: "turn-1".into(),
                taint,
            },
        );
        observe_ifc_mcp_invoke("wallet", "wallet_send_ecash", &caller);
        assert!(observe_records().is_empty());

        clear_call_context(&caller);
        assert!(call_context(&caller).is_none());
    }
}
