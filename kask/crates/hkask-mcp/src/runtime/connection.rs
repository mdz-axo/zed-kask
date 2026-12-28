//! Connection identity, launch specification, managed child handles, and
//! exponential reconnect pacing for `McpRuntime`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rmcp::service::{Peer, RoleClient};
use tokio_util::sync::CancellationToken;

/// How to (re-)spawn a server, recorded at launch so a dead connection can be
/// rebuilt without the composition root re-supplying the binary and env.
#[derive(Clone, Debug)]
pub(super) struct LaunchSpec {
    pub(super) command: String,
    pub(super) args: Vec<String>,
    pub(super) env: hkask_types::ServerEnv,
    pub(super) generation: u64,
    pub(super) cancel: CancellationToken,
}

impl LaunchSpec {
    #[cfg(test)]
    pub(super) fn new(command: String, env: hkask_types::ServerEnv) -> Self {
        Self::with_args(command, &[], env)
    }

    pub(super) fn with_args(command: String, args: &[&str], env: hkask_types::ServerEnv) -> Self {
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
pub(super) static CONNECTION_GENERATION: AtomicU64 = AtomicU64::new(0);

/// A live connection plus the generation that installed it.
#[derive(Clone)]
pub(super) struct Connection {
    pub(super) peer: Peer<RoleClient>,
    pub(super) generation: u64,
}

/// Owns process termination independently of rmcp's detached transport cleanup.
pub(super) struct ManagedChild {
    pub(super) server_id: String,
    pub(super) cancel: CancellationToken,
    pub(super) task: tokio::task::JoinHandle<std::io::Result<()>>,
}

#[derive(Clone)]
pub(super) struct ChildFailure {
    kind: std::io::ErrorKind,
    message: String,
}

impl ChildFailure {
    pub(super) fn new(error: &std::io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }

    pub(super) fn to_io(&self) -> std::io::Error {
        std::io::Error::new(self.kind, self.message.clone())
    }
}

/// The supervisor's view of a server's connection state.
#[derive(Debug)]
pub(super) enum ConnectionState {
    /// Connection exists, transport is open, and MCP `ping` answered within the bound.
    Healthy,
    /// Connection exists with an open transport, but MCP `ping` timed out or failed
    /// (live-but-hung child). Carries the probed generation so removal cannot clobber
    /// a concurrent replacement.
    Unresponsive(u64),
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
pub(super) struct ReconnectPacing {
    pub(super) last_attempt: Option<Instant>,
    pub(super) consecutive_failures: u32,
}

impl ReconnectPacing {
    /// The wait a restart must clear right now.
    pub(super) fn current_delay(&self, base: Duration, cap: Duration) -> Duration {
        base.saturating_mul(1u32 << self.consecutive_failures.min(16))
            .min(cap)
    }

    /// Whether a restart may be attempted at `now`, stamping the attempt
    /// when it is. Gate and stamp are one operation, so a single lock
    /// scope keeps concurrent callers from both passing.
    pub(super) fn admit_at(&mut self, now: Instant, base: Duration, cap: Duration) -> bool {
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
    pub(super) fn record_outcome(&mut self, succeeded: bool) {
        if succeeded {
            self.consecutive_failures = 0;
        } else {
            self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        }
    }
}
