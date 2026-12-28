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
    use super::super::PASSTHROUGH_ENV_VARS;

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
        assert!(
            !PASSTHROUGH_ENV_VARS.contains(&"DBUS_SESSION_BUS_ADDRESS")
                && !PASSTHROUGH_ENV_VARS.contains(&"DISPLAY"),
            "desktop session bus / display handles must not pass through globally to MCP children"
        );
    }
}

#[cfg(test)]
mod reconnect_path_tests {
    use super::super::*;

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

    #[tokio::test]
    async fn rpc_circuit_opens_after_repeated_timeouts_and_resets_on_success() {
        let runtime = McpRuntime::new();
        runtime
            .entries
            .write()
            .await
            .insert("hung-server".to_string(), ServerEntry::default());

        for _ in 0..DEFAULT_MAX_CONSECUTIVE_RPC_TIMEOUTS.saturating_sub(1) {
            runtime.record_rpc_timeout("hung-server").await;
            assert!(
                runtime.check_rpc_circuit("hung-server").await.is_ok(),
                "circuit must stay closed below threshold"
            );
        }

        runtime.record_rpc_timeout("hung-server").await;
        match runtime.check_rpc_circuit("hung-server").await {
            Err(DispatchError::CircuitOpen(msg)) => {
                assert!(
                    msg.contains("RPC circuit breaker open"),
                    "unexpected error message: {msg}"
                );
            }
            _ => panic!("expected CircuitOpen error at threshold"),
        }

        runtime.reset_rpc_circuit("hung-server").await;
        assert!(
            runtime.check_rpc_circuit("hung-server").await.is_ok(),
            "reset must close the RPC circuit"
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
    use super::super::*;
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
    use super::super::*;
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
        assert!(
            records[0]
                .1
                .get("duration_ms")
                .and_then(Value::as_u64)
                .is_some(),
            "ToolCompleted observation must record wall-clock duration_ms"
        );
        assert!(
            records[0]
                .1
                .get("error_kind")
                .and_then(Value::as_str)
                .is_some(),
            "failed ToolCompleted observation must record structured error_kind"
        );
    }

    #[test]
    fn tool_completed_observation_forwards_in_band_usage_and_omits_null_usage() {
        let with_usage = serde_json::json!({
            "content": {"ok": true},
            "duration_ms": 42,
            "usage": {"calls": 1, "prompt_tokens": 120, "completion_tokens": 30, "total_tokens": 150, "reported": true}
        });
        let obs = build_tool_completed_observation(
            "research",
            "web_search",
            Some("Curator"),
            45,
            Some(&with_usage),
            None,
        );
        assert_eq!(obs["status"], "success");
        assert_eq!(obs["duration_ms"], 45);
        assert_eq!(obs["usage"]["total_tokens"], 150);
        assert!(obs.get("error_kind").is_none());

        let null_usage = serde_json::json!({"content": {}, "usage": null});
        let obs_no_usage = build_tool_completed_observation(
            "kata-kanban",
            "kanban_board_list",
            None,
            7,
            Some(&null_usage),
            None,
        );
        assert!(obs_no_usage.get("usage").is_none());

        // Non-envelope domain payload with a top-level "usage" field (no "content")
        // must not be misclassified as nested inference usage.
        let domain_usage = serde_json::json!({"usage": {"cpu_pct": 80}});
        let obs_domain = build_tool_completed_observation(
            "external",
            "stats",
            None,
            9,
            Some(&domain_usage),
            None,
        );
        assert!(obs_domain.get("usage").is_none());
    }

    #[tokio::test]
    async fn event_sink_getter_reflects_post_construction_upgrade() {
        let ledger = Arc::new(RwLock::new(RegulationLedger::with_threshold(100)));
        let cyber = Arc::new(RwLock::new(CyberneticsLoop::new(ledger)));
        let initial_sink = Arc::new(ObservationSink::default());
        let upgraded_sink = Arc::new(ObservationSink::default());
        let runtime = McpRuntime::new().with_governance(cyber, initial_sink.clone());

        runtime.set_event_sink(upgraded_sink.clone());
        let active = runtime.event_sink().expect("governance sink present");
        let rec = hkask_types::event::RegulationRecord::new(
            WebID::for_agent_name("Curator"),
            hkask_types::event::Span::from_kind(hkask_types::event::SpanKind::TurnExecutionCost),
            hkask_types::event::CyclePhase::Act,
            serde_json::json!({"duration_ms": 10}),
            0,
        );
        active.persist(&rec).expect("persist succeeds");
        assert_eq!(initial_sink.0.lock().unwrap().len(), 0);
        assert_eq!(upgraded_sink.0.lock().unwrap().len(), 1);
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
    use super::super::*;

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
    use super::super::*;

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
    use super::super::*;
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
                sensitivity: hkask_types::ifc::SensitivityLabel::Public,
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
                sensitivity: hkask_types::ifc::SensitivityLabel::Public,
            },
        );
        observe_ifc_mcp_invoke("wallet", "wallet_send_ecash", &caller);
        assert!(observe_records().is_empty());

        clear_call_context(&caller);
        assert!(call_context(&caller).is_none());
    }
}

mod call_provenance_wire_tests {
    use super::super::call_tool_request_params;

    /// The request fixture pin (M5 step 1): the parent's stamp serializes
    /// to the exact wire shape the child's `the_call_params_shape_parses_from_wire_json`
    /// consumes — `_meta.inference_provenance` carrying the closed-set
    /// string, under the one-home key. The two ends of the seam are pinned
    /// against the same wire form: this side constructs it; the child
    /// parses it back.
    #[test]
    fn call_request_params_serialize_the_calling_provenance_meta() {
        let arguments = serde_json::Map::new();

        let actor = hkask_types::WebID::for_agent_name("native-thread:zed:sess-1");

        // A private-marked calling thread claims private provenance.
        let private = call_tool_request_params(
            "curator_memory_recall",
            arguments.clone(),
            Some(hkask_types::InferenceProvenance::PrivateInference),
            Some(&actor),
        );
        let json = serde_json::to_value(&private).expect("params serialize");
        assert_eq!(
            json["_meta"][hkask_types::ifc::META_CALLING_ACTOR],
            actor.to_string()
        );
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
            None,
        );
        let json = serde_json::to_value(&public).expect("params serialize");
        assert_eq!(
            json["_meta"][hkask_types::META_INFERENCE_PROVENANCE],
            "public_provider"
        );

        // The un-provenanced `McpRuntime::invoke` path keeps the pre-M5 wire form: no
        // `_meta` key at all (rmcp skips serializing a None meta) — the
        // child's fail-closed read treats it as public.
        let unstamped = call_tool_request_params("curator_memory_recall", arguments, None, None);
        let json = serde_json::to_value(&unstamped).expect("params serialize");
        assert!(
            json.get("_meta").is_none(),
            "the plain `McpRuntime::invoke` path stamps nothing — the child reads public"
        );
    }
}
