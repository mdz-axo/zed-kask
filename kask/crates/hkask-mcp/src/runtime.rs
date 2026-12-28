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
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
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

/// Parse a numeric env var value with a warning on malformed input per `.rules`.
fn parse_env_or_default<T: std::str::FromStr, R>(
    var: &str,
    val: &str,
    default: R,
    expected: &str,
    convert: impl FnOnce(T) -> R,
) -> R {
    match val.parse::<T>() {
        Ok(parsed) => convert(parsed),
        Err(_) => {
            tracing::warn!(
                target: "hkask.mcp",
                env_var = %var,
                value = %val,
                "Failed to parse as {expected} — using default"
            );
            default
        }
    }
}

fn resolve_parsed_env<T: std::str::FromStr, R>(
    var: &str,
    default: R,
    expected: &str,
    convert: impl FnOnce(T) -> R,
) -> R {
    match std::env::var(var) {
        Ok(val) => parse_env_or_default(var, &val, default, expected, convert),
        Err(_) => default,
    }
}

/// Resolve a duration from an env var (seconds), falling back to `default`.
fn resolve_duration_env_secs(var: &str, default: Duration) -> Duration {
    resolve_parsed_env::<u64, _>(var, default, "u64 seconds", Duration::from_secs)
}

/// Resolve a duration used as a `tokio::time::interval` period. Zero is
/// rejected in favor of `default`: `tokio::time::interval` panics on a zero
/// period, which would silently kill the consuming task.
fn resolve_interval_env_secs(var: &str, default: Duration) -> Duration {
    match std::env::var(var) {
        Ok(val) => parse_duration_env_secs(var, &val, default, false),
        Err(_) => default,
    }
}

fn parse_duration_env_secs(var: &str, val: &str, default: Duration, allow_zero: bool) -> Duration {
    parse_env_or_default::<u64, _>(var, val, default, "u64 seconds", |secs| {
        if secs == 0 && !allow_zero {
            tracing::warn!(
                target: "hkask.mcp",
                env_var = %var,
                value = %val,
                "Zero seconds is not a valid interval — using default"
            );
            default
        } else {
            Duration::from_secs(secs)
        }
    })
}

/// Resolve a duration from an env var (milliseconds), falling back to `default`.
fn resolve_duration_env_millis(var: &str, default: Duration) -> Duration {
    resolve_parsed_env::<u64, _>(var, default, "u64 milliseconds", Duration::from_millis)
}

/// Resolve a u32 from an env var, falling back to `default`.
fn resolve_u32_env(var: &str, default: u32) -> u32 {
    resolve_parsed_env::<u32, _>(var, default, "u32", |n| n)
}

/// Resolved MCP runtime tuning parameters. Read once at first server launch
/// and cached for the process lifetime.
/// Default deadline for one supervisor MCP `ping` readiness probe.
const DEFAULT_HEALTH_PING_TIMEOUT: Duration = Duration::from_secs(5);
/// Default consecutive RPC timeouts before opening a server's fast-fail RPC circuit.
const DEFAULT_MAX_CONSECUTIVE_RPC_TIMEOUTS: u32 = 3;
/// Default cooldown while a server's RPC timeout circuit is open.
const DEFAULT_RPC_CIRCUIT_OPEN_DURATION: Duration = Duration::from_secs(30);

#[derive(Clone, Debug)]
struct McpRuntimeConfig {
    reconnect_cooldown: Duration,
    reconnect_max_backoff: Duration,
    startup_max_retries: u32,
    startup_timeout: Duration,
    startup_initial_backoff: Duration,
    startup_max_backoff: Duration,
    health_check_interval: Duration,
    health_ping_timeout: Duration,
    max_consecutive_health_failures: u32,
    call_timeout: Duration,
    max_consecutive_rpc_timeouts: u32,
    rpc_circuit_open_duration: Duration,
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
            health_ping_timeout: DEFAULT_HEALTH_PING_TIMEOUT,
            max_consecutive_health_failures: resolve_u32_env(
                "HKASK_MCP_MAX_HEALTH_FAILURES",
                DEFAULT_MAX_CONSECUTIVE_HEALTH_FAILURES,
            ),
            call_timeout: resolve_duration_env_secs(
                "HKASK_MCP_CALL_TIMEOUT_SECS",
                DEFAULT_CALL_TIMEOUT,
            ),
            max_consecutive_rpc_timeouts: DEFAULT_MAX_CONSECUTIVE_RPC_TIMEOUTS,
            rpc_circuit_open_duration: DEFAULT_RPC_CIRCUIT_OPEN_DURATION,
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
/// `DBUS_SESSION_BUS_ADDRESS`, `DISPLAY`, and every other secret or desktop
/// session bus handle. A server that needs a credential must declare it in its
/// credential allowlist (`kask_bridge::mcp_servers`); passing D-Bus/X11 into
/// every child would let any low-privilege server query Secret Service /
/// KWallet directly.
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
];

/// Grace window between SIGTERM and SIGKILL on Unix process-group teardown,
/// and the minimum interval between repeated group SIGKILL attempts.
/// `stop_children` cancels all managed children concurrently before awaiting,
/// so their grace windows overlap.
const DEFAULT_SHUTDOWN_KILL_GRACE: Duration = Duration::from_millis(500);

mod process_lifecycle;
#[cfg(test)]
use process_lifecycle::{ChildProcess, ProcessGroup, send_signal_to_pgid, shutdown_child_with};
use process_lifecycle::{
    DEFAULT_SHUTDOWN_WAIT_TIMEOUT, StderrTail, process_group_id, record_first_error,
    redact_secrets, resolve_mcp_binary, shutdown_child,
};
pub use process_lifecycle::{ServerStartError, StopServerError};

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

mod connection;
use connection::{
    CONNECTION_GENERATION, ChildFailure, Connection, ConnectionState, LaunchSpec, ManagedChild,
    ReconnectPacing,
};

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
    /// Consecutive RPC call timeouts on this server (PR-H1 RPC circuit breaker).
    consecutive_rpc_timeouts: u32,
    /// While `Some(until)` with `Instant::now() < until`, `dispatch` fails fast
    /// instead of waiting another full `call_timeout` on a wedged child.
    rpc_circuit_open_until: Option<Instant>,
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

    /// Read the currently active Regulation event sink (upgraded from
    /// `NoopEventSink` to `RegulationArchive` by `upgrade_regulation_archive`).
    pub fn event_sink(&self) -> Option<Arc<dyn hkask_types::RegulationSink>> {
        self.governance
            .as_ref()
            .and_then(|g| g.event_sink.read().ok().map(|guard| Arc::clone(&*guard)))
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
            entry.consecutive_rpc_timeouts = 0;
            entry.rpc_circuit_open_until = None;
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
            entry.consecutive_rpc_timeouts = 0;
            entry.rpc_circuit_open_until = None;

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
    /// The supervisor detects transport-closed, missing, AND hung connections
    /// (PR-H1): when a connection's transport is open, it sends a bounded MCP
    /// `ping` readiness probe (`health_ping_timeout`) outside the entries lock.
    /// A timed-out or failing ping evicts the wedged connection and routes into
    /// the existing restart / circuit-breaker path.
    ///
    /// Restarts retain the recorded desired generation and run on the runtime's
    /// blocking pool. Stop cancels that generation even during startup.
    ///
    /// After `config.max_consecutive_health_failures` consecutive failures
    /// the circuit breaker stops auto-healing the server with an
    /// operator-actionable error. The failure counter increments on every
    /// check where the connection is dead, unresponsive, or missing, and only
    /// resets when a genuinely healthy ping-verified connection is seen.
    fn spawn_health_supervisor(&self, server_id: &str, cancel: CancellationToken) {
        let supervisor_cancel = cancel;
        let supervisor_entries = self.entries.clone();
        let supervisor_surface_tx = self.tool_surface_tx.clone();
        let supervisor_runtime = self.clone();
        let supervisor_id = server_id.to_string();
        let normal_interval = self.config.health_check_interval;
        let ping_timeout = self.config.health_ping_timeout;
        let max_health_failures = self.config.max_consecutive_health_failures;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(normal_interval);
            interval.tick().await; // skip the immediate first tick
            loop {
                tokio::select! {
                    _ = supervisor_cancel.cancelled() => return,
                    _ = interval.tick() => {}
                }

                // Snapshot the live peer (if any) before releasing the read lock
                // so the active MCP `ping` probe never holds `entries`.
                let live_conn = {
                    let entries = supervisor_entries.read().await;
                    match entries
                        .get(&supervisor_id)
                        .and_then(|entry| entry.connection.as_ref())
                    {
                        Some(conn) if !conn.peer.is_transport_closed() => {
                            Ok((conn.peer.clone(), conn.generation))
                        }
                        Some(_) => Err(ConnectionState::TransportClosed),
                        None => Err(ConnectionState::Missing),
                    }
                };
                let connection_state = match live_conn {
                    Ok((peer, generation)) => {
                        let ping = rmcp::model::ClientRequest::PingRequest(
                            rmcp::model::PingRequest::default(),
                        );
                        match tokio::time::timeout(ping_timeout, peer.send_request(ping)).await {
                            Ok(Ok(_)) => ConnectionState::Healthy,
                            Ok(Err(error)) => {
                                warn!(
                                    target: "hkask.mcp",
                                    server_id = %supervisor_id,
                                    %error,
                                    "MCP server health ping failed — classifying as unresponsive"
                                );
                                ConnectionState::Unresponsive(generation)
                            }
                            Err(_) => {
                                warn!(
                                    target: "hkask.mcp",
                                    server_id = %supervisor_id,
                                    timeout_ms = ping_timeout.as_millis() as u64,
                                    "MCP server health ping timed out — live-but-hung child detected"
                                );
                                ConnectionState::Unresponsive(generation)
                            }
                        }
                    }
                    Err(state) => state,
                };

                match connection_state {
                    ConnectionState::Healthy => {
                        let mut entries = supervisor_entries.write().await;
                        if let Some(entry) = entries.get_mut(&supervisor_id) {
                            if entry.health_failures > 0 {
                                entry.health_failures = 0;
                            }
                            entry.consecutive_rpc_timeouts = 0;
                            entry.rpc_circuit_open_until = None;
                        }
                        continue;
                    }
                    ConnectionState::Unresponsive(probed_generation) => {
                        let _lifecycle = supervisor_runtime.lifecycle.lock().await;
                        let evicted = {
                            let mut entries = supervisor_entries.write().await;
                            if let Some(entry) = entries.get_mut(&supervisor_id)
                                && entry.connection.as_ref().is_some_and(|connection| {
                                    connection.generation == probed_generation
                                })
                            {
                                entry.connection = None;
                                supervisor_surface_tx.send_replace(());
                                true
                            } else {
                                false
                            }
                        };
                        if evicted {
                            let deadline =
                                tokio::time::Instant::now() + DEFAULT_SHUTDOWN_WAIT_TIMEOUT;
                            if let Err(error) = supervisor_runtime
                                .stop_children(Some(&supervisor_id), deadline)
                                .await
                            {
                                warn!(
                                    target: "hkask.mcp",
                                    server_id = %supervisor_id,
                                    %error,
                                    "Failed to reap unresponsive MCP child before restart"
                                );
                            }
                        }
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

            // Call the tool, timing wall-clock latency across both success and failure.
            let calling_actor = call_provenance.map(|_| &agent);
            let call_start = std::time::Instant::now();
            let result = self
                .call_tool_inner(server, tool, args, call_provenance, calling_actor)
                .await;
            let duration_ms = u64::try_from(call_start.elapsed().as_millis()).unwrap_or(u64::MAX);
            let error_kind = result.as_ref().err().map(ledger_error_kind);

            // Regulation: emit the call-settled span (best-effort,
            // non-blocking) — EXCEPT the regulation loop's own board-sensing
            // polls, which are 98% of this span's volume with no reader (the
            // reliability/variety sensors feed from the in-process ledger
            // below, never the journal). The loop's non-sensing
            // interventions (card creates/comments/moves — the escalation
            // audit trail) and every real-agent call still journal.
            if !hkask_types::event::is_regulation_board_sensing_call(&agent, tool) {
                use hkask_types::event::{CyclePhase, RegulationRecord, Span, SpanKind};
                let observation = build_tool_completed_observation(
                    server,
                    tool,
                    agent_id.as_deref(),
                    duration_ms,
                    result.as_ref().ok(),
                    error_kind.as_deref(),
                );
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
            let calling_actor = call_provenance.map(|_| &agent);
            self.call_tool_inner(server, tool, args, call_provenance, calling_actor)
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
        calling_actor: Option<&hkask_types::WebID>,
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
            .dispatch(
                server,
                tool,
                arguments.clone(),
                call_provenance,
                calling_actor,
            )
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
                self.dispatch(server, tool, arguments, call_provenance, calling_actor)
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
    async fn check_rpc_circuit(&self, server: &str) -> Result<(), DispatchError> {
        let entries = self.entries.read().await;
        if let Some(until) = entries
            .get(server)
            .and_then(|entry| entry.rpc_circuit_open_until)
        {
            let now = Instant::now();
            if now < until {
                let remaining = until.saturating_duration_since(now);
                return Err(DispatchError::CircuitOpen(format!(
                    "server '{server}' RPC circuit breaker open after repeated timeouts; retry after {remaining:?}"
                )));
            }
        }
        Ok(())
    }

    async fn record_rpc_timeout(&self, server: &str) {
        let threshold = self.config.max_consecutive_rpc_timeouts.max(1);
        let open_duration = self.config.rpc_circuit_open_duration;
        let mut entries = self.entries.write().await;
        if let Some(entry) = entries.get_mut(server) {
            entry.consecutive_rpc_timeouts = entry.consecutive_rpc_timeouts.saturating_add(1);
            if entry.consecutive_rpc_timeouts >= threshold {
                entry.rpc_circuit_open_until = Some(Instant::now() + open_duration);
                tracing::error!(
                    target: "hkask.mcp",
                    server_id = %server,
                    consecutive_timeouts = entry.consecutive_rpc_timeouts,
                    open_secs = open_duration.as_secs(),
                    "MCP server RPC circuit breaker opened after repeated call timeouts"
                );
            }
        }
    }

    async fn reset_rpc_circuit(&self, server: &str) {
        let mut entries = self.entries.write().await;
        if let Some(entry) = entries.get_mut(server)
            && (entry.consecutive_rpc_timeouts > 0 || entry.rpc_circuit_open_until.is_some())
        {
            entry.consecutive_rpc_timeouts = 0;
            entry.rpc_circuit_open_until = None;
        }
    }

    async fn dispatch(
        &self,
        server: &str,
        tool: &str,
        arguments: serde_json::Map<String, Value>,
        call_provenance: Option<hkask_types::InferenceProvenance>,
        calling_actor: Option<&hkask_types::WebID>,
    ) -> Result<Value, DispatchError> {
        self.check_rpc_circuit(server).await?;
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

        let params = call_tool_request_params(tool, arguments, call_provenance, calling_actor);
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
                self.record_rpc_timeout(server).await;
                return Err(DispatchError::Interrupted(format!(
                    "server '{server}' did not reply to '{tool}' within {:?}{}",
                    self.config.call_timeout,
                    interrupted_effect_note(server, tool),
                )));
            }
            Ok(Ok(result)) => {
                self.reset_rpc_circuit(server).await;
                result
            }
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
    /// Server's RPC timeout circuit breaker is open; fail fast without
    /// triggering an on-demand reconnect or retry.
    CircuitOpen(String),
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

/// Build the `SpanKind::ToolCompleted` observation JSON carrying wall-clock
/// `duration_ms`, optional in-band nested inference `usage` from child MCP
/// responses, and `error_kind` on failure.
fn build_tool_completed_observation(
    server: &str,
    tool: &str,
    agent_id: Option<&str>,
    duration_ms: u64,
    ok_value: Option<&Value>,
    error_kind: Option<&str>,
) -> Value {
    let status = if ok_value.is_some() {
        "success"
    } else {
        "failure"
    };
    let mut observation = serde_json::json!({
        "server": server,
        "tool": tool,
        "calls": 1,
        "status": status,
        "duration_ms": duration_ms,
    });
    if let Some(agent_id) = agent_id {
        observation["agent_id"] = Value::String(agent_id.to_string());
    }
    if ok_value.and_then(|v| v.get("content")).is_some()
        && let Some(usage) = ok_value
            .and_then(|v| v.get("usage"))
            .filter(|u| u.is_object())
    {
        observation["usage"] = usage.clone();
    }
    if let Some(kind) = error_kind {
        observation["error_kind"] = Value::String(kind.to_string());
    }
    observation
}

impl DispatchError {
    fn into_port_error(self) -> crate::tool_port::ToolPortError {
        match self {
            DispatchError::NotDelivered(detail) => {
                crate::tool_port::ToolPortError::Unavailable(format!("not delivered: {detail}"))
            }
            DispatchError::CircuitOpen(detail) => {
                crate::tool_port::ToolPortError::Unavailable(detail)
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
    calling_actor: Option<&hkask_types::WebID>,
) -> CallToolRequestParams {
    let mut params = CallToolRequestParams::new(tool.to_string()).with_arguments(arguments);
    if call_provenance.is_some() || calling_actor.is_some() {
        let mut meta = serde_json::Map::new();
        if let Some(provenance) = call_provenance {
            meta.insert(
                hkask_types::META_INFERENCE_PROVENANCE.to_string(),
                Value::String(provenance.as_str().to_string()),
            );
        }
        if let Some(actor) = calling_actor {
            meta.insert(
                hkask_types::ifc::META_CALLING_ACTOR.to_string(),
                Value::String(actor.to_string()),
            );
        }
        params.meta = Some(rmcp::model::RequestMetaObject(rmcp::model::MetaObject(
            meta,
        )));
    }
    params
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

#[cfg(test)]
mod tests;
