//! Linux entry point for the opt-in memory audit.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use agent_ui::{AgentPanel, memory_audit};
use anyhow::{Context as _, Result};
use feature_flags::FeatureFlagAppExt as _;
use gpui::App;
use workspace::Workspace;

pub(super) fn prepare_profile(args: &super::Args) -> Result<String> {
    anyhow::ensure!(
        args.paths_or_urls.is_empty() && args.diff.is_empty(),
        "memory audit creates its own empty project; do not pass paths or diffs"
    );
    let data_dir = Path::new(
        args.user_data_dir
            .as_deref()
            .context("missing audit data directory")?,
    );
    anyhow::ensure!(
        data_dir.is_absolute(),
        "audit data directory must be absolute"
    );
    for name in ["HKASK_CURATOR_DB", "HKASK_ARTIFACTS_DIR"] {
        anyhow::ensure!(
            std::env::var_os(name).is_none(),
            "unset {name} before starting the isolated memory audit"
        );
    }
    std::fs::create_dir(data_dir).context("audit requires a new, non-existing data directory")?;
    let data_dir = data_dir.canonicalize()?;
    let config_dir = data_dir.join("config");
    std::fs::create_dir(&config_dir)?;
    std::fs::write(
        config_dir.join("settings.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "agent": { "max_idle_retained_threads": 0 },
            "auto_update": false,
            // The submission witness needs frame events on every release channel.
            "instrumentation": { "performance_profiler": { "enabled": true } },
            "session": { "trust_all_worktrees": true },
            "restore_on_startup": "none",
            "telemetry": { "diagnostics": false, "metrics": false },
            "kask": {
                "data_dir": data_dir.join("kask-data"),
                "artifacts_dir": data_dir.join("kask-artifacts"),
                "mcp": { "load_default": false },
                "curator": { "always_on": false }
            }
        }))?,
    )?;
    let project_dir = data_dir.join("audit-project");
    std::fs::create_dir(&project_dir)?;
    Ok(project_dir
        .to_str()
        .context("audit project path must be UTF-8")?
        .to_owned())
}

pub(super) fn bind_cycles(cx: &mut App, batch: bool) {
    let model = memory_audit::ScriptedModel::install(cx);
    cx.update_flags(true, vec!["subagents".into()]);
    let claimed = std::cell::Cell::new(false);
    cx.observe_new::<Workspace>(move |_, window, cx| {
        let Some(window) = window else {
            return;
        };
        if claimed.replace(true) {
            return;
        }
        let model = model.clone();
        cx.spawn_in(window, async move |workspace, cx| {
            let outcome = async {
                let started = Instant::now();
                let panel = loop {
                    let panel = workspace.update_in(cx, |workspace, window, cx| {
                        let panel = workspace.panel::<AgentPanel>(cx)?;
                        workspace.open_panel::<AgentPanel>(window, cx);
                        Some(panel)
                    })?;
                    if let Some(panel) = panel {
                        break panel;
                    }
                    anyhow::ensure!(
                        started.elapsed() < Duration::from_secs(15),
                        "audit agent panel did not load"
                    );
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                };
                const WARM_UP: usize = 3;
                const DEFAULT_MEASURED: usize = 20;
                // Declared fixed idle window between the post-cycle and quiesced
                // samples: the event loop runs freely with no audit-driven work.
                // This is not an executor-drain witness; GPUI exposes none publicly.
                const QUIESCENT_WINDOW: Duration = Duration::from_millis(2_000);
                // Longer retention runs override the measured count with
                // HKASK_MEMORY_AUDIT_MEASURED_CYCLES; the warm-up count is fixed.
                let measured: usize = match std::env::var("HKASK_MEMORY_AUDIT_MEASURED_CYCLES") {
                    Ok(value) => value
                        .parse()
                        .with_context(|| format!("invalid HKASK_MEMORY_AUDIT_MEASURED_CYCLES: {value}"))?,
                    Err(std::env::VarError::NotPresent) => DEFAULT_MEASURED,
                    Err(error) => anyhow::bail!("invalid HKASK_MEMORY_AUDIT_MEASURED_CYCLES: {error}"),
                };
                let mut sessions = std::collections::HashSet::with_capacity(3 * (WARM_UP + measured));
                let cycles = if batch { WARM_UP + measured } else { 1 };
                for cycle in 1..=cycles {
                    let phase = match (batch, cycle <= WARM_UP) {
                        (false, _) => "smoke",
                        (true, true) => "warm-up",
                        (true, false) => "measured",
                    };
                    async {
                        memory_audit::prepare_draft(&panel, &model, cx).await?;
                        let before = sample()?;
                        let receipt = memory_audit::run_cycle(&panel, &model, cx).await?;
                        let after = sample()?;
                        let quiesce_started = Instant::now();
                        cx.background_executor().timer(QUIESCENT_WINDOW).await;
                        let quiesced = sample()?;
                        for id in [&receipt.parent, &receipt.children[0], &receipt.children[1]] {
                            anyhow::ensure!(sessions.insert(id.clone()), "audit session ID reused across cycles");
                        }
                        println!("{}", serde_json::json!({
                            "kind": "memory-audit-cycle",
                            "phase": phase,
                            "cycle": cycle,
                            "pid": std::process::id(),
                            "parent": receipt.parent,
                            "children": receipt.children,
                            "reopen_ms": receipt.reopen.as_secs_f64() * 1_000.0,
                            "navigation_ms": receipt.navigation.as_secs_f64() * 1_000.0,
                            "before": before,
                            "after": after,
                            "quiesce": {
                                "kind": "fixed_idle_window",
                                "declared_ms": QUIESCENT_WINDOW.as_secs_f64() * 1_000.0,
                                "observed_ms": quiesce_started.elapsed().as_secs_f64() * 1_000.0,
                            },
                            "quiesced": quiesced,
                        }));
                        anyhow::Ok(())
                    }.await.with_context(|| format!("{phase} cycle {cycle}/{cycles}"))?;
                }
                println!("{}", serde_json::json!({"kind": "memory-audit-complete", "cycles": cycles, "pid": std::process::id()}));
                anyhow::Ok(())
            }
            .await;
            if let Err(error) = outcome {
                eprintln!("memory audit cycle failed: {error:#}");
                std::process::exit(1);
            }
            cx.update(|_, cx| cx.quit())
                .expect("audit window closed before quit");
        })
        .detach();
    })
    .detach();
}

fn sample() -> Result<serde_json::Value> {
    let stats = bench_metrics::allocation_stats().context("audit allocator not installed")?;
    let status = std::fs::read_to_string("/proc/self/status")?;
    let kib = |key: &str| -> Result<u64> {
        let mut fields = status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .with_context(|| format!("missing {key} in /proc/self/status"))?
            .split_whitespace();
        let value = fields
            .next()
            .context("missing procfs metric value")?
            .parse()?;
        anyhow::ensure!(
            fields.next() == Some("kB") && fields.next().is_none(),
            "unexpected units for {key}"
        );
        Ok(value)
    };
    Ok(serde_json::json!({
        "allocations": stats.allocations,
        "allocated_bytes": stats.allocated_bytes,
        "freed_bytes": stats.freed_bytes,
        "live_bytes": stats.live_bytes(),
        "rss_kib": kib("VmRSS:")?,
        "process_peak_rss_kib": kib("VmHWM:")?,
    }))
}
