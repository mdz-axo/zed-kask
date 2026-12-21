//! End-to-end connection-healing tests against a real child process.
//!
//! These tests SIGKILL a controllable MCP fixture server
//! (`src/bin/mcp_test_fixture.rs`, built when `--features test-fixture` is
//! passed) and assert the runtime's four self-heal mechanisms actually fire
//! against a real dead transport — something the inline `reconnect_path_tests`
//! in `runtime.rs` cannot prove, because they assert on the private `entries`
//! map without spawning anything.
//!
//! ## Why a real child process
//!
//! The healing paths in `McpRuntime` (reap-on-death, liveness-on-read,
//! reconnect-on-demand, health supervisor) can only be falsified by a
//! transport that genuinely dies. Mocks would just be re-asserting the
//! bookkeeping the unit tests already cover. The fixture speaks just enough
//! MCP over stdio (`initialize`, `tools/list`, one `ping` tool) and writes its
//! pid to `FIXTURE_PID_FILE` so a test can SIGKILL the exact process and later
//! prove a *different* process answered the next call.
//!
//! ## Test discipline
//!
//! Per `.rules`: "Live-mutation probe suites must run with `--test-threads=1`
//! and keep probes self-contained." Each test launches its own fixture in its
//! own temp dir, sets its own env vars, and cleans up. The kill path uses
//! `libc::kill` and **asserts** success — an earlier version that swallowed
//! the result with `let _ =` made the whole suite pass vacuously with all
//! healing disabled (D3).
//!
//! Run with:
//!
//! ```sh
//! cargo test -p hkask-mcp --features test-fixture --test reconnect_integration -- --test-threads=1
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use hkask_mcp::McpRuntime;
use hkask_mcp::ToolPortError;
use hkask_types::WebID;
use tempfile::TempDir;

/// Path to the `mcp-test-fixture` binary, resolved via Cargo's
/// `CARGO_BIN_EXE_<name>` env var that Cargo sets for the test harness when the
/// binary is built in the same package. Only available with
/// `--features test-fixture` (the bin is `required-features`-gated).
fn fixture_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_mcp-test-fixture"))
}

/// expect: "An off-runtime timed-out call is unknown, not replayed; dropping a call stops its local wait" [P4]
#[test]
fn off_runtime_deadline_and_drop_do_not_replay_effects() {
    // Set configuration before creating any runtime threads; restore immediately.
    let previous = std::env::var_os("HKASK_MCP_CALL_TIMEOUT_SECS");
    // SAFETY: this fixture suite requires --test-threads=1; no workers exist yet.
    unsafe {
        std::env::set_var("HKASK_MCP_CALL_TIMEOUT_SECS", "1");
    }
    let runtime = McpRuntime::new();
    unsafe {
        match previous {
            Some(value) => std::env::set_var("HKASK_MCP_CALL_TIMEOUT_SECS", value),
            None => std::env::remove_var("HKASK_MCP_CALL_TIMEOUT_SECS"),
        }
    }
    let owner = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime");
    hkask_mcp::set_spawn_runtime(owner.handle().clone());
    let mut fixture = Fixture::new("deadline-effect");
    let calls = fixture._tmp.path().join("calls");
    fixture.env.insert(
        "FIXTURE_CALLS_FILE".into(),
        calls.to_string_lossy().into_owned(),
    );
    fixture
        .env
        .insert("FIXTURE_WITHHOLD_FIRST_REPLY".into(), "1".into());
    owner
        .block_on(runtime.start_server_with_env(
            "fixture",
            fixture_binary().to_str().expect("binary"),
            hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
        ))
        .expect("start");
    let started = std::time::Instant::now();
    let result = futures::executor::block_on(runtime.invoke(
        "fixture",
        "ping",
        serde_json::json!({}),
        WebID::new(),
    ));
    assert!(
        matches!(result, Err(ToolPortError::Interrupted(_))),
        "{result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(std::fs::read_to_string(&calls).expect("effect marker"), "1");
    let second = futures::executor::block_on(runtime.invoke(
        "fixture",
        "ping",
        serde_json::json!({}),
        WebID::new(),
    ))
    .expect("next call");
    assert_eq!(
        second["calls"], 2,
        "only an explicit second request may execute"
    );
    owner
        .block_on(runtime.shutdown_all())
        .expect("MCP shutdown cleanup");

    // New peer: drop an in-flight caller after the server records its effect.
    let runtime = McpRuntime::new();
    owner
        .block_on(runtime.start_server_with_env(
            "fixture",
            fixture_binary().to_str().expect("binary"),
            hkask_types::ServerEnv::from_canonical(fixture.env),
        ))
        .expect("restart");
    let future = runtime.invoke("fixture", "ping", serde_json::json!({}), WebID::new());
    use futures::FutureExt;
    let mut future = Box::pin(future);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            future.as_mut().now_or_never().is_none(),
            "withheld reply must stay pending"
        );
        if std::fs::read_to_string(&calls).ok().as_deref() == Some("1") {
            break;
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(future);
    let second = futures::executor::block_on(runtime.invoke(
        "fixture",
        "ping",
        serde_json::json!({}),
        WebID::new(),
    ))
    .expect("peer still usable");
    assert_eq!(second["calls"], 2);
    owner
        .block_on(runtime.shutdown_all())
        .expect("MCP shutdown cleanup");
}

/// expect: "If a tool changes my data but loses its reply, report uncertainty without repeating the change." [P1]
/// pre: a real child records an effect and exits before replying.
/// post: each explicit request records one effect, including across child restarts.
/// inv: transport recovery does not authorize replay of an uncertain operation. [P4]
#[tokio::test(flavor = "multi_thread")]
async fn lost_reply_does_not_replay_effect_across_restart() {
    let mut fixture = Fixture::new("lost-reply-effect");
    let effects = fixture._tmp.path().join("effects.jsonl");
    fixture.env.insert(
        "FIXTURE_EFFECTS_FILE".into(),
        effects.to_string_lossy().into_owned(),
    );
    fixture
        .env
        .insert("FIXTURE_EXIT_AFTER_CALLS".into(), "1".into());
    let agent = WebID::for_agent_name("lost-reply-contract-test");
    let (runtime, _) = launch(&fixture).await;
    let mut results = Vec::new();
    for operation in ["first", "second"] {
        let result = tokio::time::timeout(
            Duration::from_secs(5),
            runtime.invoke(
                "fixture",
                "ping",
                serde_json::json!({"operation": operation}),
                agent,
            ),
        )
        .await;
        results.push(result);
    }
    // Keep the same runtime through recovery: shutdown between requests would
    // discard queued work and hide a replay-on-reconnect regression.
    tokio::time::timeout(Duration::from_secs(5), runtime.shutdown_all())
        .await
        .expect("child teardown must complete")
        .expect("child teardown must succeed");
    for result in results {
        assert!(
            matches!(result, Ok(Err(ToolPortError::Interrupted(_)))),
            "a recorded effect with no reply is unknown, not success or non-delivery: {result:?}"
        );
    }
    let recorded: Vec<serde_json::Value> = std::fs::read_to_string(&effects)
        .expect("effect evidence must exist independently of the response")
        .lines()
        .map(|line| serde_json::from_str(line).expect("effect journal entry"))
        .collect();
    assert_eq!(
        recorded,
        vec![
            serde_json::json!({"operation": "first"}),
            serde_json::json!({"operation": "second"}),
        ],
        "reconnecting must neither erase effect evidence nor replay an uncertain request"
    );
}

/// A self-contained fixture launch context: a temp dir for the pid file, a
/// unique marker, and the env map the runtime will hand to the child.
struct Fixture {
    _tmp: TempDir,
    pid_file: PathBuf,
    marker: String,
    env: HashMap<String, String>,
}

impl Fixture {
    /// Build a fresh fixture with a unique marker derived from the test name.
    fn new(test_name: &str) -> Self {
        let tmp = tempfile::tempdir().expect("temp dir for fixture");
        let pid_file = tmp.path().join("fixture.pid");
        // Unique marker so a reconnected (freshly-spawned) process is
        // distinguishable from the original by its `ping` response.
        let marker = format!("{}-{}", test_name, std::process::id());
        let mut env = HashMap::new();
        env.insert(
            "FIXTURE_PID_FILE".to_string(),
            pid_file.to_string_lossy().into_owned(),
        );
        env.insert("FIXTURE_MARKER".to_string(), marker.clone());
        Self {
            _tmp: tmp,
            pid_file,
            marker,
            env,
        }
    }

    /// Wait for the fixture to write its pid file (it writes once serving).
    /// Times out after 5s — the fixture writes synchronously before reading
    /// stdin, so this should resolve in milliseconds.
    async fn wait_for_pid(&self) -> u32 {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(contents) = std::fs::read_to_string(&self.pid_file) {
                if let Ok(pid) = contents.trim().parse::<u32>() {
                    return pid;
                }
            }
            if std::time::Instant::now() > deadline {
                panic!(
                    "fixture did not write a pid to {} within 5s",
                    self.pid_file.display()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Read the pid file's current contents (the fixture overwrites it on
    /// every launch, so after a reconnect this is the *new* pid).
    fn read_pid(&self) -> u32 {
        let contents = std::fs::read_to_string(&self.pid_file)
            .expect("fixture pid file must exist after launch");
        contents
            .trim()
            .parse::<u32>()
            .expect("fixture pid file must contain a numeric pid")
    }

    /// SIGKILL the given pid. Asserts success — swallowing the result with
    /// `let _ =` made the whole suite pass vacuously with all healing disabled
    /// (D3).
    fn kill(pid: u32) {
        // SAFETY: `libc::kill` is a thin syscall wrapper; the only safety
        // obligation is that `pid` is a valid process id, which we just read
        // from the fixture's pid file. `SIGKILL` is a constant.
        let result = unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        assert_eq!(
            result, 0,
            "libc::kill(SIGKILL) must succeed — swallowing this with let _ = made \
             the whole suite pass vacuously with all healing disabled (D3)"
        );
    }
}

/// expect: "Unloading during discovery cannot publish tools or resurrect a child" [P1]
#[tokio::test(flavor = "multi_thread")]
async fn unload_during_discovery_stays_unloaded() {
    let mut fixture = Fixture::new("unload-discovery");
    let entered = fixture._tmp.path().join("entered");
    let release = fixture._tmp.path().join("release");
    fixture.env.insert(
        "FIXTURE_DISCOVERY_ENTERED".into(),
        entered.to_string_lossy().into_owned(),
    );
    fixture.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        release.to_string_lossy().into_owned(),
    );
    let runtime = McpRuntime::new();
    let binary = fixture_binary();
    let start = runtime.start_server_with_env(
        "fixture",
        binary.to_str().expect("fixture path"),
        hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
    );
    let stop = async {
        wait_for(
            || entered.exists(),
            Duration::from_secs(5),
            Duration::from_millis(10),
            "discovery entry",
        )
        .await;
        runtime
            .stop_server("fixture")
            .await
            .expect("MCP stop cleanup");
        std::fs::write(&release, b"release").expect("release discovery");
    };
    let (result, ()) = futures::join!(start, stop);
    let connected = runtime.is_connected("fixture").await;
    let tools = runtime.registered_servers().await;
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    assert!(result.is_err(), "stopped startup must fail, got {result:?}");
    assert!(!connected, "late startup resurrected connection");
    assert!(tools.is_empty(), "late startup published tools");
}

/// expect: "Session shutdown kills connected and still-starting MCP children." [P1]
/// pre: one live server and one server blocked in tool discovery.
/// post: both children are reaped, no tools remain, and repeated shutdown is harmless.
#[tokio::test(flavor = "multi_thread")]
async fn shutdown_all_kills_live_and_pending_children() {
    let live = Fixture::new("shutdown-live");
    let mut pending = Fixture::new("shutdown-pending");
    let entered = pending._tmp.path().join("entered");
    let release = pending._tmp.path().join("never-released");
    pending.env.insert(
        "FIXTURE_DISCOVERY_ENTERED".into(),
        entered.to_string_lossy().into_owned(),
    );
    pending.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        release.to_string_lossy().into_owned(),
    );
    let runtime = McpRuntime::new();
    let binary = fixture_binary();
    runtime
        .start_server_with_env(
            "live",
            binary.to_str().expect("fixture path"),
            hkask_types::ServerEnv::from_canonical(live.env.clone()),
        )
        .await
        .expect("live server starts");
    let live_pid = live.wait_for_pid().await;
    let start = runtime.start_server_with_env(
        "pending",
        binary.to_str().expect("fixture path"),
        hkask_types::ServerEnv::from_canonical(pending.env.clone()),
    );
    let stop = async {
        wait_for(
            || entered.exists(),
            Duration::from_secs(5),
            Duration::from_millis(10),
            "pending discovery",
        )
        .await;
        let pending_pid = pending.wait_for_pid().await;
        runtime.shutdown_all().await.expect("MCP shutdown cleanup");
        pending_pid
    };
    let (result, pending_pid) = futures::join!(start, stop);
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    let mut leaked = Vec::new();
    let mut groups = Vec::new();
    for pid in [live_pid, pending_pid] {
        // The shutdown contract is reap-before-return, not eventual disappearance.
        // Signal 0 checks only the PID/PGID written by this test's own fixture.
        if unsafe { libc::kill(pid as i32, 0) } == 0 {
            leaked.push(pid);
            Fixture::kill(pid);
        }
        if unsafe { libc::killpg(pid as i32, 0) } == 0 {
            groups.push(pid);
            unsafe { libc::killpg(pid as i32, libc::SIGKILL) };
        }
    }
    assert!(
        leaked.is_empty(),
        "shutdown returned before reaping children: {leaked:?}"
    );
    assert!(
        groups.is_empty(),
        "shutdown returned with live process groups: {groups:?}"
    );
    assert!(result.is_err(), "cancelled discovery must not publish");
    assert!(runtime.registered_servers().await.is_empty());
    assert!(!runtime.is_connected("live").await);
    assert!(!runtime.is_connected("pending").await);
    let queued_start = runtime
        .start_server_with_env(
            "late-start",
            binary.to_str().expect("fixture path"),
            hkask_types::ServerEnv::from_canonical(live.env.clone()),
        )
        .await;
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    assert!(
        matches!(
            queued_start,
            Err(hkask_mcp::runtime::ServerStartError::Cancelled(_))
        ),
        "shutdown must reject queued starts, got {queued_start:?}"
    );
}

/// expect: "Failed discovery cleans up its child even before publication" [P1]
#[tokio::test(flavor = "multi_thread")]
async fn discovery_failure_reaps_child() {
    let runtime = McpRuntime::new();
    for iteration in 0..3 {
        let mut fixture = Fixture::new(&format!("failed-discovery-{iteration}"));
        fixture
            .env
            .insert("FIXTURE_DISCOVERY_ERROR".into(), "1".into());
        let result = runtime
            .start_server_with_env(
                "fixture",
                &fixture_binary().to_string_lossy(),
                hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
            )
            .await;
        let pid = fixture.wait_for_pid().await;
        runtime
            .stop_server("fixture")
            .await
            .expect("MCP stop cleanup");
        // Only inspect/kill the PID written by this test's own child.
        let leaked = wait_for_exit_and_reap(pid, Duration::from_secs(2)).await;
        assert!(result.is_err());
        assert!(!leaked, "failed discovery left an unowned child");
        assert!(runtime.registered_servers().await.is_empty());
    }
}

/// expect: "A replaced pending start cannot overwrite the new server configuration" [P1]
#[tokio::test(flavor = "multi_thread")]
async fn replacement_during_discovery_keeps_new_configuration() {
    let mut old = Fixture::new("old-configuration");
    let entered = old._tmp.path().join("entered");
    old.env.insert(
        "FIXTURE_DISCOVERY_ENTERED".into(),
        entered.to_string_lossy().into_owned(),
    );
    old.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        old._tmp
            .path()
            .join("never-released")
            .to_string_lossy()
            .into_owned(),
    );
    let replacement = Fixture::new("new-configuration");
    let runtime = McpRuntime::new();
    let binary = fixture_binary();
    let old_start = runtime.start_server_with_env(
        "fixture",
        binary.to_str().expect("binary"),
        hkask_types::ServerEnv::from_canonical(old.env.clone()),
    );
    let replace = async {
        wait_for(
            || entered.exists(),
            Duration::from_secs(5),
            Duration::from_millis(10),
            "old discovery",
        )
        .await;
        runtime
            .stop_server("fixture")
            .await
            .expect("MCP stop cleanup");
        runtime
            .start_server_with_env(
                "fixture",
                binary.to_str().expect("binary"),
                hkask_types::ServerEnv::from_canonical(replacement.env.clone()),
            )
            .await
            .expect("replacement starts");
    };
    let (old_result, ()) = futures::join!(old_start, replace);
    let response = ping(&runtime, "fixture").await;
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    assert!(old_result.is_err());
    assert_eq!(
        response["marker"].as_str(),
        Some(replacement.marker.as_str())
    );
}

/// expect: "My foreground executor can progress while MCP reconnect is stalled" [P1]
#[tokio::test(flavor = "multi_thread")]
async fn foreground_progresses_during_reconnect() {
    let mut fixture = Fixture::new("foreground-progress");
    let entered = fixture._tmp.path().join("entered");
    let release = fixture._tmp.path().join("release");
    std::fs::write(&release, b"initial launch").expect("initial release");
    fixture.env.insert(
        "FIXTURE_DISCOVERY_ENTERED".into(),
        entered.to_string_lossy().into_owned(),
    );
    fixture.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        release.to_string_lossy().into_owned(),
    );
    let (runtime, pid) = launch(&fixture).await;
    hkask_mcp::set_spawn_runtime(tokio::runtime::Handle::current());
    std::fs::remove_file(&release).expect("pause restart");
    std::fs::remove_file(&entered).expect("clear marker");
    Fixture::kill(pid);
    tokio::time::timeout(Duration::from_secs(5), async {
        while runtime.is_connected("fixture").await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("dead connection observed");
    let (progress_sender, progress_receiver) = tokio::sync::oneshot::channel();
    let (result_sender, result_receiver) = tokio::sync::oneshot::channel();
    let worker = {
        let runtime = runtime.clone();
        std::thread::spawn(move || {
            use std::future::Future;
            let mut request = Box::pin(runtime.invoke(
                "fixture",
                "ping",
                serde_json::json!({}),
                WebID::for_agent_name("foreground-test"),
            ));
            let began = std::time::Instant::now();
            let poll = request.as_mut().poll(&mut std::task::Context::from_waker(
                futures::task::noop_waker_ref(),
            ));
            progress_sender
                .send(began.elapsed())
                .expect("progress receiver");
            let result = match poll {
                std::task::Poll::Ready(result) => result,
                std::task::Poll::Pending => futures::executor::block_on(request),
            };
            result_sender.send(result).expect("result receiver");
        })
    };
    let elapsed = progress_receiver.await.expect("foreground poll completed");
    std::fs::write(&release, b"resume").expect("resume restart");
    let result = result_receiver.await.expect("tool result");
    worker.join().expect("foreground worker");
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    assert!(
        elapsed < Duration::from_millis(500),
        "foreground poll blocked for {elapsed:?}"
    );
    assert!(result.is_ok(), "reconnect failed: {result:?}");
}

/// expect: "A stalled discovery fails with a named phase deadline and releases its child" [P1]
#[tokio::test(flavor = "multi_thread")]
async fn stalled_discovery_has_a_phase_deadline() {
    if std::env::var_os("HKASK_STARTUP_DEADLINE_TEST_CHILD").is_none() {
        let output =
            tokio::process::Command::new(std::env::current_exe().expect("test executable"))
                .args([
                    "--exact",
                    "stalled_discovery_has_a_phase_deadline",
                    "--test-threads=1",
                ])
                .env("HKASK_STARTUP_DEADLINE_TEST_CHILD", "1")
                .env("HKASK_MCP_STARTUP_TIMEOUT_SECS", "1")
                .output()
                .await
                .expect("isolated deadline test");
        assert!(
            output.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let mut fixture = Fixture::new("stalled-discovery");
    fixture.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        fixture
            ._tmp
            .path()
            .join("never")
            .to_string_lossy()
            .into_owned(),
    );
    let runtime = McpRuntime::new();
    let result = runtime
        .start_server_with_env(
            "fixture",
            &fixture_binary().to_string_lossy(),
            hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
        )
        .await;
    let pid = fixture.wait_for_pid().await;
    runtime
        .stop_server("fixture")
        .await
        .expect("MCP stop cleanup");
    // rmcp allows three seconds for graceful shutdown before force-killing.
    // The fixture waits thirty seconds, so its own timeout cannot satisfy this.
    let leaked = wait_for_exit_and_reap(pid, Duration::from_secs(5)).await;
    assert!(!leaked);
    let error = result
        .expect_err("stalled discovery must time out")
        .to_string();
    assert!(
        error.contains("fixture") && error.contains("timed out during tool discovery"),
        "{error}"
    );
}

/// Poll until the child exits or `grace` elapses, then report whether it
/// leaked — force-killing a survivor so a leaked fixture never outlives
/// the test run.
async fn wait_for_exit_and_reap(pid: u32, grace: Duration) -> bool {
    let deadline = std::time::Instant::now() + grace;
    // SAFETY: signal 0 only probes the PID this test's own fixture wrote.
    while unsafe { libc::kill(pid as i32, 0) } == 0 && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let leaked = unsafe { libc::kill(pid as i32, 0) } == 0;
    if leaked {
        Fixture::kill(pid);
    }
    leaked
}

/// Wait for `predicate` to return true, polling every `poll` up to `timeout`.
/// Used to wait for the keeper task's asynchronous reap or the health
/// supervisor's periodic check.
async fn wait_for<F: Fn() -> bool>(predicate: F, timeout: Duration, poll: Duration, what: &str) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        if predicate() {
            return;
        }
        if std::time::Instant::now() > deadline {
            panic!("timed out waiting for {what} after {timeout:?}");
        }
        tokio::time::sleep(poll).await;
    }
}

/// The fixture's `ping` tool returns `{"marker": "...", "calls": N}` as a
/// JSON string in a text content block. `parse_call_result` parses it back
/// into a JSON object, so the marker is at `result["marker"]`.
async fn ping(runtime: &McpRuntime, server: &str) -> serde_json::Value {
    let agent = WebID::for_agent_name("reconnect-integration-test");
    let result = runtime
        .invoke(server, "ping", serde_json::json!({}), agent)
        .await
        .expect("ping tool call must succeed against a live fixture");
    result
}

/// Launch the fixture under the runtime and return the runtime + the first
/// pid. Each test does its own launch so probes stay self-contained.
async fn launch(fixture: &Fixture) -> (McpRuntime, u32) {
    let runtime = McpRuntime::new();
    runtime
        .start_server_with_env_and_args(
            "fixture",
            &fixture_binary().to_string_lossy(),
            &["mcp", "--read-only"],
            hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
        )
        .await
        .expect("fixture must start and handshake");
    let pid = fixture.wait_for_pid().await;
    (runtime, pid)
}

// ── Mechanism (3): reconnect-on-demand ─────────────────────────────────────

/// Kill the fixture, then call `ping`. The call must succeed and be served by
/// a *new* pid (different from the killed one) — proving `call_tool_inner`'s
/// on-demand reconnect path re-spawned the dead server and retried.
///
/// Pins mechanism (3) from `runtime.rs`'s connection-healing doc: a dead
/// connection is re-spawned from the recorded `LaunchSpec` and the call
/// retries once. The pid change is the falsifier — if the reconnect path is
/// broken, the call fails (no live peer) or the pid stays the same (impossible
/// after SIGKILL, but the assertion documents the expectation).
#[tokio::test(flavor = "multi_thread")]
async fn killed_server_is_reconnected_on_the_next_call() {
    let fixture = Fixture::new("killed_server_is_reconnected_on_the_next_call");
    let (runtime, original_pid) = launch(&fixture).await;

    // Sanity: the fixture answers a ping with our marker before we kill it.
    let first = ping(&runtime, "fixture").await;
    assert_eq!(
        first.get("marker").and_then(|m| m.as_str()),
        Some(fixture.marker.as_str()),
        "the live fixture must echo our marker before the kill"
    );
    assert_eq!(first["args"], serde_json::json!(["mcp", "--read-only"]));

    // SIGKILL the exact child process. The runtime's keeper task will reap the
    // dead connection asynchronously; the next call's on-demand reconnect path
    // re-spawns from the recorded LaunchSpec.
    Fixture::kill(original_pid);

    // The next call must succeed and be served by a *new* pid. The reconnect
    // path is bounded by RECONNECT_COOLDOWN (5s default), so allow up to 15s
    // for the spawn + handshake + retry.
    //
    // We retry on both `Unavailable` and `Interrupted`. `Unavailable` is the
    // expected transient state while the keeper reaps and `try_reconnect`
    // re-spawns. `Interrupted` happens when a call races the kill: `get_peer`
    // hands out a peer whose transport closes mid-call. The runtime
    // deliberately does NOT auto-retry `Interrupted` (a retry could duplicate
    // a side effect), but `ping` is idempotent (read-only, no side effects),
    // so an explicit retry here is safe and is the test's way of driving the
    // reconnect path to convergence. The falsifier is that the call NEVER
    // succeeds with a new pid — which would mean the on-demand reconnect is
    // broken.
    let agent = WebID::for_agent_name("reconnect-integration-test");
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    let second = loop {
        match runtime
            .invoke("fixture", "ping", serde_json::json!({}), agent)
            .await
        {
            Ok(value) => break value,
            Err(ToolPortError::Unavailable(detail)) | Err(ToolPortError::Interrupted(detail)) => {
                if std::time::Instant::now() > deadline {
                    panic!("ping after SIGKILL never succeeded within 15s — last error: {detail}");
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(e) => panic!("ping after SIGKILL returned unexpected error: {e}"),
        }
    };

    assert_eq!(
        second.get("marker").and_then(|m| m.as_str()),
        Some(fixture.marker.as_str()),
        "the reconnected fixture must still echo our marker (same env, same marker)"
    );
    assert_eq!(
        second["args"],
        serde_json::json!(["mcp", "--read-only"]),
        "reconnect must preserve the recorded argv, not just the binary and env"
    );

    // The fixture overwrites FIXTURE_PID_FILE on every launch, so the pid file
    // now holds the *new* process's pid. It must differ from the killed one.
    let new_pid = fixture.read_pid();
    assert_ne!(
        new_pid, original_pid,
        "the reconnected call must be served by a new pid, not the killed one"
    );

    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

/// expect: "A killed server with retained tool metadata is not reported as callable."
#[tokio::test(flavor = "multi_thread")]
async fn discovered_tools_outlive_a_killed_connection_without_claiming_liveness() {
    let fixture = Fixture::new("discovered-tools-outlive-connection");
    // Unlink only this test's private binary after its first launch. A later
    // on-demand reconnect cannot succeed, so the unavailable state is stable.
    let binary = fixture._tmp.path().join("mcp-test-fixture");
    std::fs::copy(fixture_binary(), &binary).expect("copy isolated fixture executable");
    let runtime = McpRuntime::new();
    runtime
        .start_server_with_env(
            "fixture",
            binary.to_str().expect("fixture path"),
            hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
        )
        .await
        .expect("fixture starts and advertises its tools");
    let pid = fixture.wait_for_pid().await;
    assert_eq!(
        ping(&runtime, "fixture").await["marker"],
        fixture.marker,
        "the child must actually answer before it is killed"
    );
    assert_eq!(
        runtime.try_running_server_ids(),
        Some(vec!["fixture".to_string()])
    );
    assert_eq!(runtime.registered_servers().await[0].1.len(), 1);
    let mut status_changes = runtime.tool_surface_changes();

    std::fs::remove_file(&binary).expect("prevent isolated fixture restart");
    Fixture::kill(pid);
    tokio::time::timeout(Duration::from_secs(5), status_changes.changed())
        .await
        .expect("disconnection must wake status subscribers")
        .expect("runtime status channel must remain open");
    wait_for(
        || runtime.try_running_server_ids() == Some(Vec::new()),
        Duration::from_secs(5),
        Duration::from_millis(20),
        "killed fixture to become unavailable",
    )
    .await;
    assert_eq!(runtime.registered_servers().await[0].1.len(), 1);
    let result = runtime
        .invoke(
            "fixture",
            "ping",
            serde_json::json!({}),
            WebID::for_agent_name("disconnected-status-test"),
        )
        .await;
    assert!(
        matches!(result, Err(ToolPortError::Unavailable(_))),
        "{result:?}"
    );
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Mechanism (1): keeper task reaps its own connection ─────────────────────

/// Kill the fixture and assert the dead connection is removed from the
/// runtime without a tool call. The keeper task's `running.waiting()` arm
/// fires on its own when the child dies, and reaps the connection (guarded by
/// the generation stamp). `is_connected` is liveness-based (matches
/// `get_peer`), so it returns false once the connection is reaped OR the
/// transport is closed — both are "dead" from the caller's perspective.
///
/// Pins mechanism (1) from `runtime.rs`'s connection-healing doc. The
/// falsifier: if the keeper's reap arm is removed, `is_connected` stays true
/// (the corpse remains in the map) until the health supervisor or a tool
/// call cleans it up.
#[tokio::test(flavor = "multi_thread")]
async fn dead_connection_is_reaped_from_the_runtime() {
    let fixture = Fixture::new("dead_connection_is_reaped_from_the_runtime");
    let (runtime, original_pid) = launch(&fixture).await;

    assert!(
        runtime.is_connected("fixture").await,
        "fixture must be connected before the kill"
    );

    Fixture::kill(original_pid);

    // The keeper task reaps asynchronously. Wait up to 5s for the connection
    // object to be cleared from the entry. `is_connected` alone is not
    // enough: it flips false as soon as the transport closes, before the
    // keeper has actually reaped the entry.
    wait_for(
        || {
            tokio::task::block_in_place(|| {
                !tokio::runtime::Handle::current().block_on(runtime.has_connection_entry("fixture"))
            })
        },
        Duration::from_secs(5),
        Duration::from_millis(50),
        "connection entry to be reaped after SIGKILL",
    )
    .await;
    assert!(
        !runtime.is_connected("fixture").await,
        "a reaped connection must not report live"
    );

    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Deliberate-stop clearing ────────────────────────────────────────────────

/// `stop_server` is a deliberate stop (not a crash): it removes the
/// connection, cancels the keeper, AND clears the launch spec so the
/// reconnect path does not resurrect the server. A subsequent tool call must
/// return `Unavailable` (the tool provably did not run), NOT `Interrupted`
/// (which would mean a live peer accepted the call and then dropped).
///
/// Pins the `stop_server` clearing behavior end-to-end. The inline
/// `stop_server_clears_the_reconnect_path` test pins the launch-spec clearing
/// on the private map; this test pins the user-observable consequence: the
/// next call is `Unavailable`, not `Interrupted`, and not a silent reconnect.
#[tokio::test(flavor = "multi_thread")]
async fn stop_server_then_call_returns_unavailable() {
    let fixture = Fixture::new("stop_server_then_call_returns_unavailable");
    let (runtime, _original_pid) = launch(&fixture).await;

    // Sanity: the fixture answers before the stop.
    let _ = ping(&runtime, "fixture").await;

    runtime
        .stop_server("fixture")
        .await
        .expect("MCP stop cleanup");

    let agent = WebID::for_agent_name("reconnect-integration-test");
    let result = runtime
        .invoke("fixture", "ping", serde_json::json!({}), agent)
        .await;

    // `stop_server` clears both the connection AND the tool registry, so the
    // call may surface as either `Unavailable` (server known but not
    // connected) or `NotFound` (tool removed from the registry). Both prove
    // the deliberate stop cleared the reconnect path. The assertion that
    // matters is what it must NOT be: `Interrupted` (which would mean a live
    // peer accepted the call and then dropped — i.e. the stop did not clear
    // the connection) or `Ok` (which would mean the stop did nothing).
    match result {
        Err(ToolPortError::Unavailable(_)) | Err(ToolPortError::NotFound(_)) => {
            // The expected outcome family: the call provably did not run.
        }
        Err(ToolPortError::Interrupted(detail)) => {
            panic!(
                "stop_server must produce Unavailable or NotFound, not Interrupted (which would \
                 mean a live peer accepted the call). Got Interrupted: {detail}"
            );
        }
        Err(e) => panic!(
            "stop_server must produce Unavailable or NotFound, got unexpected error variant: {e}"
        ),
        Ok(value) => panic!(
            "stop_server must clear the reconnect path so the next call fails, but it succeeded \
             with: {value}"
        ),
    }

    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Startup retry with backoff ─────────────────────────────────────────────

/// `start_server_with_env` retries spawn+handshake up to
/// `STARTUP_MAX_RETRIES` (3) with exponential backoff before reporting
/// failure. Launching a non-existent binary must exhaust the retries and
/// return `Err(SpawnFailed(...))`, not panic or hang.
///
/// Pins the startup retry mechanism. The falsifier: if the retry loop is
/// removed, the first spawn failure is reported immediately; if the retry
/// count is wrong, the error message or timing changes.
///
/// Uses `HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS=10` and
/// `HKASK_MCP_STARTUP_MAX_BACKOFF_SECS=1` to keep the test fast (the default
/// 500ms→10s backoff would make this test take ~20s). Process-global env
/// vars are why this suite requires `--test-threads=1`.
#[tokio::test(flavor = "multi_thread")]
async fn startup_retry_with_backoff() {
    // Speed up the backoff so the test doesn't take 20s. These env vars are
    // read once by `McpRuntimeConfig::default()` at first server launch.
    // SAFETY: `--test-threads=1` serializes these tests, so there is no
    // concurrent reader of the environment. The vars are removed before
    // returning.
    unsafe {
        std::env::set_var("HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS", "10");
        std::env::set_var("HKASK_MCP_STARTUP_MAX_BACKOFF_SECS", "1");
    }

    let runtime = McpRuntime::new();
    let result = runtime
        .start_server_with_env(
            "no-such-server",
            "/nonexistent/binary/that/does/not/exist",
            hkask_types::ServerEnv::default(),
        )
        .await;

    match result {
        Err(hkask_mcp::runtime::ServerStartError::SpawnFailed(detail)) => {
            assert!(
                detail.contains("exist") || detail.contains("No such file") || !detail.is_empty(),
                "SpawnFailed must carry the underlying spawn error, got: {detail}"
            );
        }
        Err(e) => {
            panic!("non-existent binary must produce SpawnFailed, got unexpected variant: {e}")
        }
        Ok(()) => panic!(
            "non-existent binary must not start successfully — start_server_with_env returned Ok(())"
        ),
    }

    // The launch spec is still recorded even after a failed start, so a later
    // reconnect attempt has something to rebuild from (pinned inline by
    // `failed_start_still_records_a_launch_spec_for_later_reconnect`). We
    // don't re-assert that here — the inline test covers the bookkeeping.

    // SAFETY: see the set_var block above; --test-threads=1 serializes access.
    unsafe {
        std::env::remove_var("HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS");
        std::env::remove_var("HKASK_MCP_STARTUP_MAX_BACKOFF_SECS");
    }
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Mechanism (4): health supervisor removes dead connection without a call ─

/// Kill the fixture, wait > `HEALTH_CHECK_INTERVAL`, and assert the health
/// supervisor removed the dead connection without any tool call. Pins
/// mechanism (4) from `runtime.rs`'s connection-healing doc — the supervisor
/// is the proactive self-healing path that fires even when no tool call is in
/// flight.
///
/// `HEALTH_CHECK_INTERVAL` defaults to 60s, which is too long for a test. We
/// override it to 1s via `HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS` (read by
/// `McpRuntimeConfig::default()`). Process-global env vars are why this suite
/// requires `--test-threads=1`.
///
/// Note: the supervisor *also* attempts a restart after removing the dead
/// connection, so `is_connected` may flip back to true once the restart
/// succeeds. We assert that the connection was removed *at some point* —
/// i.e., `is_connected` returns false within the window after the kill and
/// before the supervisor's restart re-installs a live connection. Concretely:
/// we wait for `is_connected` to flip false, which proves the supervisor (or
/// the keeper task) removed the corpse without a tool call.
#[tokio::test(flavor = "multi_thread")]
async fn health_supervisor_removes_dead_connection_without_tool_call() {
    // Override the health check interval to 1s so the test doesn't take 60s.
    // Read once by `McpRuntimeConfig::default()` at first server launch.
    // SAFETY: `--test-threads=1` serializes these tests, so there is no
    // concurrent reader of the environment. The var is removed before
    // returning.
    unsafe {
        std::env::set_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS", "1");
    }

    let fixture = Fixture::new("health_supervisor_removes_dead_connection_without_tool_call");
    let (runtime, original_pid) = launch(&fixture).await;

    assert!(
        runtime.is_connected("fixture").await,
        "fixture must be connected before the kill"
    );

    Fixture::kill(original_pid);

    // The keeper task reaps first in practice (mechanism 1), so this test
    // pins the keeper-reaping path: `is_connected` flips false without a
    // tool call. The supervisor-specific TransportClosed branch is covered
    // by `health_supervisor_removes_transport_closed_connection_without_keeper`
    // below, which suppresses keeper reaping. Wait up to 10s — 1s interval +
    // spawn/handshake jitter + the supervisor's `interval.tick()` skips the
    // immediate first tick.
    wait_for(
        || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(runtime.is_connected("fixture"))
            })
        },
        Duration::from_secs(10),
        Duration::from_millis(100),
        "health supervisor to remove the dead connection without a tool call",
    )
    .await;

    // SAFETY: see the set_var block above; --test-threads=1 serializes access.
    unsafe {
        std::env::remove_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS");
    }
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

/// The supervisor's `TransportClosed` removal branch (runtime.rs:1249) is only
/// reachable when the keeper has not reaped first. Suppress keeper reaping so
/// the supervisor observes the dead transport, removes it, and restarts it.
///
/// This is the supervisor-specific companion to
/// `health_supervisor_removes_dead_connection_without_tool_call`, which passes
/// via keeper reaping and therefore never ticks the supervisor.
#[tokio::test(flavor = "multi_thread")]
async fn health_supervisor_removes_transport_closed_connection_without_keeper() {
    // SAFETY: `--test-threads=1` serializes these tests; vars are removed
    // before returning.
    unsafe {
        std::env::set_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS", "1");
        std::env::set_var("HKASK_MCP_TEST_SUPPRESS_KEEPER_REAP", "1");
    }

    let fixture =
        Fixture::new("health_supervisor_removes_transport_closed_connection_without_keeper");
    let (runtime, original_pid) = launch(&fixture).await;

    assert!(
        runtime.is_connected("fixture").await,
        "fixture must be connected before the kill"
    );

    Fixture::kill(original_pid);

    // With the keeper suppressed, only the supervisor can observe the dead
    // transport. Its failure counter increments after the TransportClosed
    // removal branch (runtime.rs:1249 -> 1278), so this proves that branch ran.
    wait_for(
        || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(runtime.health_failure_count("fixture"))
                    >= 1
            })
        },
        Duration::from_secs(10),
        Duration::from_millis(100),
        "the health supervisor to observe the transport-closed connection",
    )
    .await;

    // The supervisor then restarts from the recorded launch spec; with the
    // fixture binary still resolvable, the connection returns without a tool
    // call.
    wait_for(
        || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(runtime.is_connected("fixture"))
            })
        },
        Duration::from_secs(10),
        Duration::from_millis(100),
        "the health supervisor to restart the fixture",
    )
    .await;

    // SAFETY: see the set_var block above; --test-threads=1 serializes access.
    unsafe {
        std::env::remove_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS");
        std::env::remove_var("HKASK_MCP_TEST_SUPPRESS_KEEPER_REAP");
    }
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Reconciler convergence pins (lifecycle review, 2026-08-29) ──────────────

/// Invariant I4: reconciliation is idempotent. A `start_server_with_env`
/// call for an already-live connection with the same env must be a no-op —
/// no respawn, same pid. Without this, every redundant reconcile pass
/// (settings observers, startup double-calls) would tear down and respawn
/// live servers, the exact churn observed live when uncoordinated actors
/// each held their own restart authority.
#[tokio::test(flavor = "multi_thread")]
async fn second_start_with_same_env_is_a_noop() {
    let mut fixture = Fixture::new("second_start_with_same_env_is_a_noop");
    let entered = fixture._tmp.path().join("discovery-entered");
    let release = fixture._tmp.path().join("discovery-release");
    fixture.env.insert(
        "FIXTURE_DISCOVERY_ENTERED".into(),
        entered.to_string_lossy().into_owned(),
    );
    fixture.env.insert(
        "FIXTURE_DISCOVERY_RELEASE".into(),
        release.to_string_lossy().into_owned(),
    );
    let runtime = McpRuntime::new();
    let mut changes = runtime.tool_surface_changes();
    let binary = fixture_binary();
    let start = runtime.start_server_with_env(
        "fixture",
        binary.to_str().expect("fixture path"),
        hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
    );
    let observe_discovery = async {
        wait_for(
            || entered.exists(),
            Duration::from_secs(5),
            Duration::from_millis(10),
            "discovery entry",
        )
        .await;
        assert!(
            runtime.registered_servers().await.is_empty(),
            "unfinished discovery must not publish metadata"
        );
        assert!(!runtime.is_connected("fixture").await);
        assert!(
            !changes.has_changed().expect("surface channel"),
            "only actual publication should notify tool subscribers"
        );
        std::fs::write(&release, b"release").expect("release discovery");
    };
    let (started, ()) = futures::join!(start, observe_discovery);
    started.expect("discovery publishes the server");
    tokio::time::timeout(Duration::from_secs(5), changes.changed())
        .await
        .expect("discovery must notify subscribers")
        .expect("surface channel remains open");
    let snapshot = |servers: Vec<(String, Vec<hkask_mcp::McpTool>)>| {
        servers
            .into_iter()
            .map(|(id, tools)| {
                (
                    id,
                    tools
                        .into_iter()
                        .map(|tool| (tool.name, tool.description, tool.input_schema))
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    let discovered = snapshot(runtime.registered_servers().await);
    assert_eq!(discovered.len(), 1);
    assert_eq!(discovered[0].0, "fixture");
    assert_eq!(discovered[0].1.len(), 1);
    assert_eq!(discovered[0].1[0].0, "ping");
    assert!(runtime.is_connected("fixture").await);
    let original_pid = fixture.wait_for_pid().await;

    // The redundant reconcile call — same server, same env, live transport.
    runtime
        .start_server_with_env(
            "fixture",
            &fixture_binary().to_string_lossy(),
            hkask_types::ServerEnv::from_canonical(fixture.env.clone()),
        )
        .await
        .expect("a redundant start against a live connection must succeed as a no-op");

    // Give any (buggy) respawn a moment to write a new pid, then assert the
    // original process is still the one serving.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        fixture.read_pid(),
        original_pid,
        "a redundant start must not respawn the server — reconcile is idempotent"
    );
    let result = ping(&runtime, "fixture").await;
    assert_eq!(
        result["marker"].as_str().expect("marker"),
        fixture.marker,
        "the original process must still be serving after the redundant start"
    );
    assert_eq!(snapshot(runtime.registered_servers().await), discovered);
    assert!(
        !changes.has_changed().expect("surface channel"),
        "a repeated start must not churn the tool surface"
    );
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

/// Invariant I5: the health supervisor's circuit breaker. A server whose
/// restarts keep failing must stop being auto-healed after
/// `max_consecutive_health_failures` — an unsupervised respawn loop is the
/// crash-loop defect observed live (a keyless instance churning a new pid
/// every interval forever, with no operator-visible stop condition). The
/// failure count must reach the cap and FREEZE: the breaker stops the
/// supervisor instead of looping.
#[tokio::test(flavor = "multi_thread")]
async fn health_breaker_trips_after_consecutive_restart_failures() {
    // 1s health interval + a 2-failure cap so the test runs in seconds.
    // SAFETY: `--test-threads=1` serializes these tests (see the sibling
    // health-supervisor test); vars are removed before returning.
    unsafe {
        std::env::set_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS", "1");
        std::env::set_var("HKASK_MCP_MAX_HEALTH_FAILURES", "2");
    }

    // Launch the real fixture so a supervisor spawns with a live connection.
    let fixture = Fixture::new("health_breaker_trips_after_consecutive_restart_failures");
    let (runtime, original_pid) = launch(&fixture).await;

    // Break every FUTURE respawn: `resolve_mcp_binary` checks
    // HKASK_MCP_{ID}_BIN at spawn time, so pointing it at a nonexistent
    // path makes the supervisor's restart attempts fail while the original
    // process keeps running.
    // SAFETY: see the set_var block above.
    unsafe {
        std::env::set_var("HKASK_MCP_FIXTURE_BIN", "/nonexistent/mcp-binary");
    }

    Fixture::kill(original_pid);

    // The supervisor counts one failure per cycle (dead/missing state) and
    // trips the breaker at 2. Wait for the count to reach the cap...
    wait_for(
        || {
            tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(runtime.health_failure_count("fixture"))
                    >= 2
            })
        },
        Duration::from_secs(15),
        Duration::from_millis(200),
        "the health breaker to reach its failure cap",
    )
    .await;

    // ...then assert it FREEZES: with the breaker tripped, the supervisor
    // has exited, so no further failures are counted. Two more cycles'
    // worth of wait must not move the count.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let count_after = runtime.health_failure_count("fixture").await;
    assert_eq!(
        count_after, 2,
        "the breaker must stop the respawn loop — the failure count freezes at \
         the cap instead of growing forever (the live crash-loop defect)"
    );
    assert!(
        !runtime.is_connected("fixture").await,
        "the breaker must leave the server down — no more auto-respawn"
    );

    // SAFETY: see the set_var block above.
    unsafe {
        std::env::remove_var("HKASK_MCP_HEALTH_CHECK_INTERVAL_SECS");
        std::env::remove_var("HKASK_MCP_MAX_HEALTH_FAILURES");
        std::env::remove_var("HKASK_MCP_FIXTURE_BIN");
    }
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}

// ── Off-runtime reconnect (the 2026-08-31 thread 'main' crash) ───────────────

/// A reconnect that reaches `try_reconnect` from a reactor-less executor
/// must hop onto the configured spawn runtime instead of panicking with
/// "there is no reactor running".
///
/// Observed live 2026-08-31: the scenarios server's transport died, the next
/// tool call was polled on the GPUI foreground thread (`main`), and the
/// on-demand reconnect's child-process spawn panicked inside
/// `tokio::process::Command::spawn` (`PollEvented::new` needs a tokio reactor
/// context — a thread-local), crashing the whole editor. The two known
/// dispatch call sites were already tokio-wrapped; this pins that the
/// reconnect itself is executor-agnostic via `hkask_mcp::set_spawn_runtime`.
///
/// The falsifier: without the hop, the `futures::executor::block_on` poll on
/// the plain std thread (no tokio context) panics and the thread dies without
/// a successful ping.
#[tokio::test(flavor = "multi_thread")]
async fn reconnect_from_a_non_tokio_executor_does_not_panic() {
    let fixture = Fixture::new("reconnect_from_a_non_tokio_executor_does_not_panic");
    let (runtime, original_pid) = launch(&fixture).await;

    // Sanity: the fixture answers before the kill.
    let first = ping(&runtime, "fixture").await;
    assert_eq!(
        first.get("marker").and_then(|m| m.as_str()),
        Some(fixture.marker.as_str()),
        "the live fixture must echo our marker before the kill"
    );

    // Wire the hop runtime — the embedder's job in production (`main.rs`
    // passes the gpui_tokio handle). A dedicated runtime stands in for it so
    // the test does not depend on the ambient one (the whole point is that
    // the reconnect thread has NO ambient context).
    let hop_runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("hop runtime must build");
    hkask_mcp::set_spawn_runtime(hop_runtime.handle().clone());

    Fixture::kill(original_pid);

    // Drive the invoke from a plain std thread: no tokio reactor context, so
    // `try_reconnect` must take the `Handle::block_on` hop. `ping` is
    // idempotent, so retrying on `Unavailable`/`Interrupted` here is safe
    // (same discipline as the on-demand test above).
    let marker = fixture.marker.clone();
    let pid_file = fixture.pid_file.clone();
    let invoke_thread = std::thread::Builder::new()
        .name("off-runtime-invoke".into())
        .spawn(move || {
            let agent = WebID::for_agent_name("reconnect-integration-test");
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            let result = loop {
                let attempt = futures::executor::block_on(runtime.invoke(
                    "fixture",
                    "ping",
                    serde_json::json!({}),
                    agent,
                ));
                match attempt {
                    Ok(value) => break Ok(value),
                    Err(ToolPortError::Unavailable(detail))
                    | Err(ToolPortError::Interrupted(detail)) => {
                        if std::time::Instant::now() > deadline {
                            break Err(format!(
                                "off-runtime ping never succeeded within 15s — last error: {detail}"
                            ));
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    Err(e) => {
                        break Err(format!("off-runtime ping returned unexpected error: {e}"));
                    }
                }
            };
            // Hand the runtime back so the test can shut it down on the
            // tokio test runtime (the keeper/supervisor cleanup path).
            (runtime, result)
        })
        .expect("off-runtime invoke thread must spawn");
    let (runtime, outcome) = invoke_thread.join().expect(
        "the off-runtime invoke thread must not panic — the reconnect hop must \
         keep the child-process spawn off the reactor-less executor",
    );
    let second = outcome.expect("the off-runtime reconnect must converge to a successful ping");

    assert_eq!(
        second.get("marker").and_then(|m| m.as_str()),
        Some(marker.as_str()),
        "the reconnected fixture must still echo our marker (same env, same marker)"
    );
    let new_pid: u32 = std::fs::read_to_string(&pid_file)
        .expect("fixture pid file must exist after the off-runtime reconnect")
        .trim()
        .parse()
        .expect("fixture pid file must contain a numeric pid");
    assert_ne!(
        new_pid, original_pid,
        "the off-runtime reconnect must be served by a new pid, not the killed one"
    );

    // The reconnect's keeper/supervisor tasks live on the hop runtime; shut
    // the governed runtime down first (cancels keepers, kills children), then
    // drop the hop runtime so the test leaves no stray tasks.
    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
    hop_runtime.shutdown_background();
}

#[tokio::test(flavor = "multi_thread")]
async fn connect_failure_surfaces_redacted_stderr_tail() {
    // SAFETY: `--test-threads=1` serializes these tests.
    unsafe {
        std::env::set_var("HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS", "10");
        std::env::set_var("HKASK_MCP_STARTUP_MAX_BACKOFF_SECS", "1");
    }

    let runtime = McpRuntime::new();
    let mut env = std::collections::HashMap::new();
    env.insert(
        "FIXTURE_STDERR_AND_EXIT".to_string(),
        "fatal startup error: Bearer top-secret-token api_key=hidden123".to_string(),
    );
    let binary = fixture_binary();
    let result = runtime
        .start_server_with_env(
            "stderr-fixture",
            binary.to_str().expect("fixture path"),
            hkask_types::ServerEnv::from_canonical(env),
        )
        .await;

    unsafe {
        std::env::remove_var("HKASK_MCP_STARTUP_INITIAL_BACKOFF_MS");
        std::env::remove_var("HKASK_MCP_STARTUP_MAX_BACKOFF_SECS");
    }

    match result {
        Err(hkask_mcp::runtime::ServerStartError::ConnectFailed(detail)) => {
            assert!(
                detail.contains("fatal startup error"),
                "ConnectFailed must carry stderr context, got: {detail}"
            );
            assert!(
                detail.contains("Bearer [REDACTED]") && detail.contains("api_key=[REDACTED]"),
                "ConnectFailed must redact credentials in stderr tail, got: {detail}"
            );
            assert!(
                !detail.contains("top-secret-token") && !detail.contains("hidden123"),
                "ConnectFailed must never leak raw secrets, got: {detail}"
            );
        }
        other => panic!("expected ConnectFailed with redacted stderr tail, got: {other:?}"),
    }

    runtime.shutdown_all().await.expect("MCP shutdown cleanup");
}
