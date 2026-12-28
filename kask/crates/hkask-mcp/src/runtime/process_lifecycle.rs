//! Child-process lifecycle, stderr redaction, process-group reaping, and
//! startup/shutdown errors for `McpRuntime`.

use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;
use tracing::warn;

use super::DEFAULT_SHUTDOWN_KILL_GRACE;

/// Bound for each direct-child wait attempt; the owner retries without dropping the child.
const DEFAULT_SHUTDOWN_REAP_TIMEOUT: Duration = Duration::from_secs(2);
/// Bound for the caller's complete shutdown wait. Owner tasks keep reaping
/// after this deadline and remain registered until they finish.
pub(super) const DEFAULT_SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(unix)]
const PROCESS_GROUP_POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Bounded ring buffer of redacted child stderr lines for startup diagnostics.
#[derive(Clone, Default)]
pub(super) struct StderrTail(Arc<std::sync::Mutex<std::collections::VecDeque<String>>>);

impl StderrTail {
    const KEEP_LINES: usize = 6;
    pub(super) const KEEP_BYTES: usize = 700;

    pub(super) fn push(&self, line: &str) {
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

    pub(super) fn snapshot(&self) -> Option<String> {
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
pub(super) fn redact_secrets(text: &str) -> String {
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
pub(super) fn send_signal_to_pgid(pid: i32, sig: nix::sys::signal::Signal) -> std::io::Result<()> {
    // Child was spawned with `process_group(0)`, so its process-group id equals its pid.
    match nix::sys::signal::killpg(nix::unistd::Pid::from_raw(pid), sig) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => Ok(()),
        Err(error) => Err(std::io::Error::from_raw_os_error(error as i32)),
    }
}

#[cfg(unix)]
pub(super) fn process_group_id(child: &tokio::process::Child) -> Option<i32> {
    child.id().and_then(|pid| i32::try_from(pid).ok())
}

pub(super) fn record_first_error(slot: &mut Option<std::io::Error>, result: std::io::Result<()>) {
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
pub(super) trait ChildProcess {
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
pub(super) trait ProcessGroup {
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
pub(super) async fn shutdown_child_with<C: ChildProcess, G: ProcessGroup + ?Sized>(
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
pub(super) async fn shutdown_child(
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
pub(super) async fn shutdown_child(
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
pub(super) fn resolve_mcp_binary(server_id: &str, command: &str) -> String {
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
