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
                const MEASURED: usize = 20;
                // Declared fixed idle window between the post-cycle and quiesced
                // samples: the event loop runs freely with no audit-driven work.
                // This is not an executor-drain witness; GPUI exposes none publicly.
                const QUIESCENT_WINDOW: Duration = Duration::from_millis(2_000);
                let mut sessions = std::collections::HashSet::with_capacity(3 * (WARM_UP + MEASURED));
                let cycles = if batch { WARM_UP + MEASURED } else { 1 };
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
    let allocation_sites = alloc_sites::take_sites();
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
        "allocation_sites": allocation_sites
            .iter()
            .map(|site| {
                serde_json::json!({
                    "sampled_bytes": site.sampled_bytes,
                    "sampled_count": site.sampled_count,
                    "exact_bytes": site.exact_bytes,
                    "exact_count": site.exact_count,
                    "frames": site.frames,
                })
            })
            .collect::<Vec<_>>(),
    }))
}

/// Temporary diagnostic wrapper: samples allocation call sites for the audit.
pub(super) struct SiteTrackingAllocator<A>(pub(super) A);

// SAFETY: forwards to the wrapped allocator unchanged; the only added work is
// sampling the requested size after a successful allocation.
unsafe impl<A: std::alloc::GlobalAlloc> std::alloc::GlobalAlloc for SiteTrackingAllocator<A> {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        let pointer = unsafe { self.0.alloc(layout) };
        if !pointer.is_null() {
            alloc_sites::record(layout.size());
        }
        pointer
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        let pointer = unsafe { self.0.alloc_zeroed(layout) };
        if !pointer.is_null() {
            alloc_sites::record(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
        unsafe { self.0.dealloc(pointer, layout) }
    }

    unsafe fn realloc(
        &self,
        pointer: *mut u8,
        layout: std::alloc::Layout,
        new_size: usize,
    ) -> *mut u8 {
        let new_pointer = unsafe { self.0.realloc(pointer, layout, new_size) };
        if !new_pointer.is_null() {
            alloc_sites::record(new_size);
        }
        new_pointer
    }
}

/// Temporary diagnostic: sampled allocation call sites for the memory audit.
/// Reverted after the audit; not part of the harness contract.
mod alloc_sites {
    use std::cell::Cell;
    use std::sync::Mutex;

    const SAMPLE_MASK: u64 = 1023;
    const LARGE_THRESHOLD: usize = 1 << 20;
    const MAX_SITES: usize = 1024;
    const FRAMES: usize = 20;

    pub(super) struct AllocationSite {
        pub(super) sampled_bytes: u64,
        pub(super) sampled_count: u64,
        pub(super) exact_bytes: u64,
        pub(super) exact_count: u64,
        pub(super) frames: Vec<usize>,
    }

    #[derive(Clone, Copy)]
    struct Site {
        sampled_bytes: u64,
        sampled_count: u64,
        exact_bytes: u64,
        exact_count: u64,
        depth: usize,
        frames: [usize; FRAMES],
    }

    impl Site {
        const EMPTY: Self = Self {
            sampled_bytes: 0,
            sampled_count: 0,
            exact_bytes: 0,
            exact_count: 0,
            depth: 0,
            frames: [0; FRAMES],
        };
    }

    struct Table {
        sites: [Site; MAX_SITES],
        len: usize,
    }

    static TABLE: Mutex<Table> = Mutex::new(Table {
        sites: [Site::EMPTY; MAX_SITES],
        len: 0,
    });

    thread_local! {
        static IN_ALLOC: Cell<bool> = const { Cell::new(false) };
        static COUNTER: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn record(size: usize) {
        let exact = size >= LARGE_THRESHOLD;
        let should_sample = IN_ALLOC
            .try_with(|in_alloc| {
                if in_alloc.get() {
                    return false;
                }
                if exact {
                    return true;
                }
                COUNTER
                    .try_with(|counter| {
                        let next = counter.get().wrapping_add(1);
                        counter.set(next);
                        next & SAMPLE_MASK == 0
                    })
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if !should_sample {
            return;
        }
        IN_ALLOC.try_with(|in_alloc| in_alloc.set(true)).ok();
        let mut frames = [0usize; FRAMES];
        let depth = unsafe { libc::backtrace(frames.as_mut_ptr().cast(), FRAMES as i32) };
        if depth > 0 {
            let depth = (depth as usize).min(FRAMES);
            let mut table = TABLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut found = None;
            for (index, site) in table.sites[..table.len].iter().enumerate() {
                if site.depth == depth && site.frames[..depth] == frames[..depth] {
                    found = Some(index);
                    break;
                }
            }
            let index = match found {
                Some(index) => Some(index),
                None if table.len < MAX_SITES => {
                    let index = table.len;
                    table.len += 1;
                    table.sites[index] = Site {
                        depth,
                        frames,
                        ..Site::EMPTY
                    };
                    Some(index)
                }
                None => None,
            };
            if let Some(index) = index {
                if exact {
                    table.sites[index].exact_bytes += size as u64;
                    table.sites[index].exact_count += 1;
                } else {
                    table.sites[index].sampled_bytes += size as u64;
                    table.sites[index].sampled_count += 1;
                }
            }
        }
        IN_ALLOC.try_with(|in_alloc| in_alloc.set(false)).ok();
    }

    pub(super) fn take_sites() -> Vec<AllocationSite> {
        // Select the top stacks while holding the lock, but allocate only
        // after releasing it: an allocation made under the lock would re-enter
        // `record` on this thread and deadlock.
        let mut top = [Site::EMPTY; 16];
        let mut top_len = 0usize;
        {
            let mut table = TABLE
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for site in &table.sites[..table.len] {
                if site.sampled_count == 0 && site.exact_count == 0 {
                    continue;
                }
                let weight = site.exact_bytes + site.sampled_bytes;
                let mut position = top_len;
                while position > 0
                    && top[position - 1].exact_bytes + top[position - 1].sampled_bytes < weight
                {
                    if position < top.len() {
                        top[position] = top[position - 1];
                    }
                    position -= 1;
                }
                if position < top.len() {
                    top[position] = *site;
                    if top_len < top.len() {
                        top_len += 1;
                    }
                }
            }
            // Start each interval with an empty table so a startup burst cannot
            // crowd out the stacks of the interval being measured.
            table.len = 0;
        }
        top[..top_len]
            .iter()
            .map(|site| AllocationSite {
                sampled_bytes: site.sampled_bytes,
                sampled_count: site.sampled_count,
                exact_bytes: site.exact_bytes,
                exact_count: site.exact_count,
                frames: site.frames[..site.depth].to_vec(),
            })
            .collect()
    }
}
