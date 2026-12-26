//! Source video inspection, extraction, and traceable presentation derivatives.

use std::io;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

pub mod ffmpeg;
pub mod ytdlp;

pub use ffmpeg::FfmpegRunner;
pub use ytdlp::YtDlpRunner;

/// Wall-clock ceiling for one synchronous version probe at startup. A wedged
/// local binary must not block server startup indefinitely.
pub(crate) const PROCESS_DETECTION_TIMEOUT: Duration = Duration::from_secs(2);

/// Spawn a synchronous probe in its own process group on Unix.
///
/// Version probes are allowed to terminate descendants: a `--version` command
/// has no legitimate long-running children, and a descendant holding the
/// captured output must not survive the probe. The group id is the child pid,
/// which `wait_for_probe_child` uses for cleanup.
#[allow(clippy::disallowed_methods)]
pub(crate) fn spawn_probe(command: &mut Command) -> io::Result<Child> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command.spawn()
}

/// Signal the probe's process group, returning `Ok(())` if it no longer exists.
#[cfg(unix)]
fn signal_probe_group(child: &Child) -> io::Result<()> {
    let pid = i32::try_from(child.id()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "probe pid does not fit the platform process-group id",
        )
    })?;
    if pid <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "probe pid is not a valid process-group id",
        ));
    }
    // `spawn_probe` starts the child as the leader of a fresh process group
    // whose id equals its pid, so the negative pid addresses only this probe
    // and its descendants, never the media server's own group.
    match nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGKILL,
    ) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => Ok(()),
        Err(error) => Err(io::Error::from_raw_os_error(error as i32)),
    }
}

fn terminate_probe(child: &mut Child) -> io::Result<()> {
    #[cfg(unix)]
    {
        signal_probe_group(child)
    }
    #[cfg(not(unix))]
    {
        child.kill()
    }
}

/// Wait for a `spawn_probe` child to exit, killing and reaping its process
/// group at `timeout`.
///
/// Returns `Ok(Some(status))` for a child that exited on its own and
/// `Ok(None)` after killing and reaping a child that exceeded the deadline.
/// The timeout path signals the still-live child's group, so descendants
/// cannot be orphaned by the deadline. Used by the synchronous ffmpeg/yt-dlp
/// detection paths; async media work uses `tokio::time::timeout` +
/// `kill_on_drop` instead.
pub(crate) fn wait_for_probe_child(
    child: &mut Child,
    timeout: Duration,
) -> io::Result<Option<ExitStatus>> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            terminate_probe(child)?;
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(10).min(deadline - now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    #[test]
    #[allow(clippy::disallowed_methods)]
    fn child_wait_times_out_and_reaps_a_stalled_process() {
        let mut command = Command::new("sleep");
        command.arg("30");
        let mut child = spawn_probe(&mut command).expect("spawn sleep");
        let start = Instant::now();
        let status =
            wait_for_probe_child(&mut child, Duration::from_millis(100)).expect("wait result");
        assert!(status.is_none(), "the deadline must stop the child");
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the helper must return at the deadline, not when the child exits"
        );
        assert!(
            child.try_wait().expect("reap status").is_some(),
            "the timed-out child must be reaped"
        );
    }

    #[cfg(unix)]
    #[test]
    #[allow(clippy::disallowed_methods)]
    fn probe_timeout_kills_descendants() {
        let directory = tempfile::tempdir().expect("temp dir");
        let marker = directory.path().join("descendant-survived");
        let script = format!(
            "(sleep 1; printf survived > '{}') & wait",
            marker.to_string_lossy()
        );
        let mut command = Command::new("sh");
        command
            .arg("-c")
            .arg(script)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = spawn_probe(&mut command).expect("spawn probe fixture");
        let status = wait_for_probe_child(&mut child, Duration::from_millis(100))
            .expect("probe cleanup result");
        assert!(status.is_none(), "the direct child must hit the deadline");
        std::thread::sleep(Duration::from_millis(1200));
        assert!(
            !marker.exists(),
            "a probe descendant survived the process-group timeout"
        );
    }
}
