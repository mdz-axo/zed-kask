## Choose the right GPUI measurement API

`#[gpui::bench]` creates a Criterion benchmark using `BenchAppContext` and a production-style threaded dispatcher. The benchmark function itself is synchronous; use the context's task APIs for asynchronous work.

The attribute supports options such as:

```rust
#[gpui::bench(
    fps = 120,
    inputs = workload_sizes(),
    input_name = "items",
    group = "Streaming update",
    sample_size = 10
)]
```

Inspect the current macro before depending on an option because the API is evolving.

For randomized workloads, take a `StdRng` parameter (by value) and draw the workload from it instead of hand-rolling seeds. The macro then runs one Criterion benchmark per seed, named `<input>/seed-<n>`, with `seed = N`, `seeds(...)`, `iterations = N`, `SEED`, and `ITERATIONS` meaning exactly what they do for `#[gpui::test]`, so `SEED=3` reproduces the same workload in a test and a benchmark. The RNG is rebuilt for every Criterion routine call, so warm-up and every sample see the same workload.

```rust
#[gpui::bench(inputs = tree_families(), input_name = "tree", iterations = 6)]
fn full_refresh(family: &TreeFamily, mut rng: StdRng, cx: &mut gpui::BenchAppContext) {
    let tree = family.sample(&mut rng);
    // ...
}
```

Register benchmark functions with `gpui::bench_group!` and `gpui::bench_main!` (drop-in for Criterion's `criterion_group!`/`criterion_main!`, including the `name = ...; config = ...; targets = ...` form). The generated functions take `&mut criterion::Criterion<gpui::BenchMeasurement>`; `bench_group!` supplies that measurement from the environment. `bench_main!` also installs `gpui::CountingAllocator` as the binary's global allocator, so a GPUI bench file must not declare its own `#[global_allocator]`; to measure with another allocator, write `gpui::bench_main!(allocator = mimalloc::MiMalloc; benches)`, which wraps it. `allocator = none;` installs no allocator and drops the allocation metrics.

### Measurements: wall time, hardware counters, rusage, and allocations

`gpui::BenchMeasurement` (from the gpui-independent `bench_metrics` crate) records several metrics per Criterion sample. Criterion analyzes one of them (the *primary*, shown on its `time:` line with confidence intervals and baseline comparison); the rest are *secondaries*, printed per iteration in the GPUI bench report as median/min/max. `BENCH_MEASUREMENT` selects the arrangement:

| `BENCH_MEASUREMENT` | Criterion analyzes | Reported as secondaries |
|---|---|---|
| unset (default) | wall time | every counter the machine supports (below) |
| `instructions` | process-wide retired instructions; fails fast if counters are unavailable | the rest, plus wall time |
| `foreground-instructions` | the benchmark thread's retired instructions; fails fast if unavailable | the rest, plus wall time |
| `allocations` | process-wide heap allocations; fails fast without `CountingAllocator` | the rest, plus wall time |
| `foreground-allocations` | the benchmark thread's heap allocations, without background workers' timing noise; fails fast without `CountingAllocator` | the rest, plus wall time |
| `wall-time` | wall time | nothing; no counters are opened |

For a CI gate on frame cost prefer `foreground-instructions`: it excludes background parsing and GPU-driver submission threads, whose work varies run to run, and on Apple Silicon the process-wide count includes driver jitter that widens the interval (about ±0.6% versus ±0.01% for the foreground thread).

Default secondaries, each skipped with a one-time note when unavailable:

- **instructions** (process-wide) and **foreground instructions** (the benchmark thread only, where GPUI polls tasks, lays out, paints, and submits). Near-deterministic, so a ~0.1% spread is typical and small regressions are detectable. Blind to waits, memory stalls, and GPU shader work. Their ratio, **foreground share of instructions**, shows work moving between the foreground and background threads even when the total is flat; with a headless renderer it also exposes driver-thread submission work (about 7% of a small Metal frame).
- **cycles** and **IPC** (`instructions / cycles`). Falling IPC with flat instructions means worse cache or branch behavior, not more work.
- **branch misses** and **cache misses** (last-level), for diagnosing an IPC drop. Linux only.
- **foreground context switches**: voluntary switches on the benchmark thread per iteration, i.e. how many times a frame blocked on a lock, channel, or fence. This is the metric that catches the waits instructions cannot see. Linux only.
- **page faults**: minor faults per iteration, a privilege-free proxy for fresh memory touched.
- **allocations**, **foreground allocations**, and **allocated bytes**: heap allocations (reallocations count as one each) across every thread and on the benchmark thread alone, and the bytes requested across every thread, per iteration. Background workers allocate on their own schedule, so the foreground count excludes that noise. It can still vary between samples when the workload does, e.g. frames coalescing or caches growing in early samples, so a CI gate needs a small tolerance. Arena placements (GPUI's element arena) are not heap allocations and are not counted once the arena is warm. Needs `bench_metrics::CountingAllocator` as the global allocator, which `gpui::bench_main!` installs; it wraps any allocator (`CountingAllocator<MiMalloc>`) and costs a few relaxed atomics per allocation. For heap held between iterations, read `bench_metrics::allocation_stats()` before and after setup; `live_bytes()` is allocated minus freed.

Run one benchmark process per machine at a time. Hardware counters are per task, so instruction counts stay correct next to a concurrent `cargo bench`, but wall time, IPC, and cache misses share the hardware and degrade, and two processes requesting counters can exceed a core's counter slots, at which point the kernel multiplexes and the counts become scaled estimates (a warning is printed once). Within one process, benchmarks already run sequentially; process-wide counters can still attribute a previous benchmark's trailing background work to the next benchmark's first sample, which the foreground-thread metrics are immune to.

Platform support: on Linux, hardware counters come from `perf_event_open` and need `CAP_PERFMON` or `/proc/sys/kernel/perf_event_paranoid` at 2 or below; Docker's default seccomp profile and many cloud VMs block it, and the default mode then reports wall time plus the `getrusage` metrics. On Apple Silicon, instructions and cycles (both scopes) come from `proc_pid_rusage` and `thread_selfcounts` with no privileges; Intel Macs have no source. Criterion baselines are keyed by benchmark id, not measurement, so use distinct `--save-baseline` names when switching the primary on one machine.

Never present instructions alone for a latency claim; pair them with wall time and the frame metrics from the same run. Other Criterion measurements plug in with `criterion_group!` and `config = Criterion::default().with_measurement(gpui::BenchMeasurement::new(primary).with_secondary("name", other))`.

#### Benchmarks outside GPUI

`bench_metrics` has no GPUI dependency, so any Criterion benchmark in the workspace (`rope`, `sum_tree`, `text`, ...) gets the same metrics and the same `BENCH_MEASUREMENT` switch. Add `bench_metrics.workspace = true` to `[dev-dependencies]`, take `&mut Criterion<bench_metrics::BenchMeasurement>` in the benchmark functions, and register them with:

```rust
criterion_group! {
    name = benches;
    config = Criterion::default()
        .with_measurement(bench_metrics::BenchMeasurement::from_env_or_exit());
    targets = rope_benchmarks
}
```

That alone switches Criterion's analyzed metric with `BENCH_MEASUREMENT=instructions`. To also print the per-iteration secondaries, run each routine through a `MetricReport`, which counts iterations for you:

```rust
let report = bench_metrics::MetricReport::new();
group.bench_function("append", |b| report.iter(b, || rope.append(small.clone())));
report.print("  ");
```

Criterion's `Throughput` lines keep working alongside. Page faults per iteration are a useful allocation-pressure signal even without a counting allocator; for exact counts, install `bench_metrics::CountingAllocator` as the binary's `#[global_allocator]`.

### `bench_iter`: synchronous functions and compute work

Use `bench_iter` for synchronous application or compute code:

```rust
#[gpui::bench(inputs = sizes(), input_name = "bytes", group = "Parse")]
fn parse_document(byte_count: &usize, cx: &mut gpui::BenchAppContext) {
    let input = build_input(*byte_count);
    cx.bench_iter(|_| {
        std::hint::black_box(parse(std::hint::black_box(&input)));
    });
}
```

Build reusable fixtures outside the measured closure. Use `black_box` for pure computation whose result could otherwise be optimized away. If the code does not interact with GPUI, ordinary Criterion may be simpler.

### `bench_task`: asynchronous work to completion

Use `bench_task` when the measured operation returns a GPUI `Task` and setup can be reused:

```rust
cx.bench_task(|cx| fixture.run_one_workload(cx));
```

This captures foreground task polls, action handlers, input dispatches, and draws produced while the task runs. It can surface a long foreground poll even when no window manages to draw during the stall.

### `bench_batched_task`: per-iteration setup outside timing

Use `bench_batched_task` when each iteration needs fresh input or state:

```rust
cx.bench_batched_task(
    |cx| fixture.prepare_iteration(cx),
    |iteration, cx| iteration.run(cx),
);
```

The setup result and task output are dropped outside the timed operation. This is the preferred shape for queues, streams, synchronization, and workloads whose setup must not contaminate measurement.

### `bench_renderer`: frame production

Use `bench_renderer` when each iteration updates an entity in a window's render tree and should draw and present a frame:

```rust
let mut window = cx.add_empty_window();
let view = window.update(|window, cx| {
    window.replace_root(cx, |_window, cx| cx.new(|_| BenchmarkView::new()))
});

cx.bench_renderer(view, |view, _window, cx| {
    view.advance_one_step();
    cx.notify();
});
```

Do not benchmark a detached entity and call the result rendering performance. Do not call `run_until_idle` inside a measured loop merely to make the fixture pass: production does not drain all asynchronous work before every frame, and doing so erases the scheduling behavior being measured. For deadline-driven workloads, `bench_renderer_session` (`crates/gpui/src/app/bench_context.rs:864`) provides a timeout-bounded renderer session with deadline checks between polls and frames — currently without callers outside its own module; inspect it before choosing an API.

## Headless rendering and frame data

`#[gpui::bench]` constructs its platform through `gpui::bench_platform` and requests `gpui_platform::current_headless_renderer`.

The headless renderer uses Metal on macOS and wgpu (Vulkan) on Linux, without showing a window. `bench_renderer` shapes text with the platform text system, builds the scene, exercises the sprite atlas, and submits the frame to the GPU on present. This catches CPU rendering, glyph, atlas, scene, and GPU-submission regressions that a no-op renderer misses.

Windows has no headless renderer yet. There, GPUI still performs CPU-side window work, but presenting discards the scene and does not measure real GPU submission. State this limitation in results.

`BenchReport` is printed once per benchmark, and once per input for `inputs = ...` benchmarks, labeled with the Criterion benchmark id so the two can be correlated. Depending on the pinned revision, it can include:

- secondary measurements per iteration (median, min, max): instructions, foreground instructions, cycles, IPC, branch and cache misses, foreground context switches, page faults;
- dirty-to-draw duration;
- draw and present intervals;
- invalidations per frame;
- foreground task, action, and input-dispatch durations;
- p50, p90, p95, p99, and maximum durations;
- total and maximum frame-budget overruns;
- GPU frame time: how long the GPU spent executing each presented frame, from Metal command buffer times or wgpu timestamp queries. It's omitted when the renderer can't time GPU work;
- GPU vertex and fragment shader invocations per frame, from wgpu pipeline statistics queries (Vulkan and DX12). Unlike GPU frame time, these don't depend on GPU clocks or load, so they compare across revisions like instruction counts do. Overdraw shows up as fragment invocations.

Frame-budget overruns are a synthetic missed-deadline proxy because the headless harness has no display vsync. Do not call them literal display-dropped frames. Supplement important results with app automation and an Instruments, xctrace, miniprof, or equivalent profile.

The report may include Criterion warmup and calibration events even though Criterion's timing estimate uses its measurement phase. Read the current `BenchReport` implementation before interpreting its sample count or percentiles.

## Responsiveness benchmarks

A throughput-only benchmark is insufficient for foreground UI work. Measure both:

1. **Responsiveness:** longest uninterrupted foreground poll, high-percentile foreground duration, frame-budget overruns, dirty-to-draw delay, and frame/present cadence.
2. **Completion:** total time to consume the workload and, where useful, items or bytes per second.

A strong workload keeps an independent UI signal alive while expensive work runs. Suitable signals include a loading icon, cursor blink, scrolling viewport, progress counter, or small animation. The heavy workload and signal must share the production foreground executor so starvation is observable.

For each fixed input size, report:

- workload units: bytes, messages, edits, rows, frames, or tool calls;
- p50/p95/p99/max foreground work;
- total and maximum frame-budget overruns;
- draw and dirty-to-draw percentiles when a window is involved;
- total completion time;
- correctness and progress counts.

A fix that improves maximum foreground latency while making completion slightly slower may be a valid responsiveness tradeoff. State the tradeoff rather than hiding either metric.

## Reproducing hangs safely

A benchmark should reproduce a hang as a long or starved operation, not leave the process stuck forever.

For queue or streaming hangs:

- Drive more work than the queue capacity.
- Ensure a concurrent producer can refill the queue while the consumer drains it.
- Use the production blocking, wake, gather, synchronization, and rendering path.
- Include expensive update shapes, not only small append-only inputs.
- Add fixed small, medium, and severe workloads to show the scaling curve and point where frame budgets are missed.
- Record work counts alongside durations so a faster run cannot hide dropped work.
- Assert final state, ordering, and completion.
- Use a short internal watchdog for a true deadlock and the five-minute outer command timeout.

When possible, share the fixture between:

- a production-shaped benchmark that measures the performance progression; and
- a deterministic regression test that asserts the underlying invariant, work bound, or eventual progress.

Avoid fixed wall-clock performance assertions in portable unit tests. Prefer deterministic visit counts, batch bounds, no-loss assertions, or scaling properties. Use benchmark history or controlled performance CI for timing regressions.

A smoke mode should execute the complete benchmark path once and verify correctness without doing a long statistical run.

## Measure before optimizing

Profile before choosing an optimization. First reduce total work or improve the algorithm and data structures. Then consider allocations, cloning, cache behavior, and only finally specialized techniques such as SIMD.

For a hot operation, ask:

1. Can it be called fewer times by coalescing or incremental indexing?
2. Can it process less data by staying viewport- or change-bounded?
3. Can it avoid allocation, cloning, format conversion, or repeated lookup?
4. Can its data layout improve locality?
5. Does a profile still show a compute-heavy inner loop suitable for vectorization?

Do not infer a hot leaf from one stack or optimize a nearby function because it looks expensive. Profiles show where time is spent; the benchmark proves whether changing that work improves the user-visible result.

Parameterize workload sizes and report throughput units when they clarify scaling. Criterion estimates include confidence intervals and outlier analysis; report raw ranges and percentiles rather than only saying a result improved. Measurement time can exceed its configured value when one iteration is long, so retain the outer five-minute timeout.

## Before-and-after method

1. Add the benchmark before changing the production rule when practical.
2. Prove it reproduces the symptom on the baseline.
3. Keep benchmark code identical between baseline and candidate. Use a benchmark-only commit that can be applied to both revisions, building the baseline binary, then switching to the candidate and building again — the two binaries persist side by side without a second working tree. Never create a second clone, worktree, or copy of this repository for the comparison (`.rules`, Repository fragmentation — a working tree here is a governance surface: its skills and docs load into agent sessions).
4. Build both with the same optimized profile, features, Rust flags, and lockfile.
5. Run on the same machine under similar thermal and power conditions.
6. Run a short smoke first, then a bounded measured run with the same warmup, measurement time, sample size, and input filter.
7. If results are noisy, alternate baseline and candidate runs instead of running every baseline first.
8. Report raw before/after numbers and percentage changes. Keep regressions and tradeoffs visible.
9. Profile when the benchmark shows a change but does not explain the hot path.

Do not treat a benchmark that only passes on the fixed branch as valid before understanding why it cannot run on the baseline.

## Profile with Instruments and xctrace

Use the normal optimized `release-fast` build for benchmark timing. For attribution-focused profiling on macOS, build the exact target with linker deduplication disabled:

```sh
RUSTFLAGS="-C link-arg=-Wl,-no_deduplicate -C codegen-units=1" \
  cargo bench -p <package> --bench <target> \
  --features bench-support --profile release-fast --no-run
```

These flags improve Rust symbol attribution but change code generation. Do not use that build for baseline timing numbers.

Run `dsymutil` on the exact executable printed by Cargo:

```sh
dsymutil target/release-fast/deps/<target>-<hash>
```

No custom `.tracetemplate` is checked into this repo, so the default is the built-in `Time Profiler` template; if the operator has defined a local custom template combining Time Profiler data, CPU counters, and hang or microhang tables, prefer it, falling back to `Time Profiler` if it is unavailable:

Traces are user-facing artifacts: keep them under the skill's artifacts route,
`~/Documents/zk-data/skills/gpui-bench/{date}-{run}/`, not `/tmp`.

```sh
OUT=~/Documents/zk-data/skills/gpui-bench/<date>-<run>
mkdir -p "$OUT"
rm -rf "$OUT/<name>.trace"
xctrace record \
  --template "Time Profiler" \
  --output "$OUT/<name>.trace" \
  --launch -- target/release-fast/deps/<target>-<hash> \
  --bench <workload-filter> --profile-time 10
```

Running a Criterion executable directly requires `--bench`. `--profile-time` repeats the measured routine without Criterion's statistical analysis, making profiler samples easier to interpret.

Inspect the trace table of contents and export only focused tables such as `time-sample`; never load a complete `.trace` or large XML export into agent context. Filter by target PID, main thread when investigating foreground stalls, running state, and timer-fired samples. Symbolicate with the exact binary, dSYM, architecture, and load address using `atos`, then use `rustfilt` for Rust names.

If the profile contains a large `<deduplicated_symbol>` bucket or implausible functions, stop treating its symbol-level attribution as actionable and recapture with `-Wl,-no_deduplicate`, once. If the recapture shows the same bucket or implausible functions, report symbol-level attribution as `unverified`; do not recapture again. Report both flat leaf and inclusive bottom-up profiles. (There is no `xctrace-rust-profile` skill in this corpus — the export and symbolication workflow is the one in this section: focused-table exports, `atos` with the exact binary, dSYM, architecture, and load address, `rustfilt` for Rust names.)

Trace bundles can contain process environments, paths, source, and credentials. Keep them local, inspect focused exports, and never paste raw trace metadata into a shared thread.

