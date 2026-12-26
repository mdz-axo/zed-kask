---
name: gpui-bench
description: >-
  Design, write, review, run, and interpret production-shaped GPUI Criterion
  benchmarks, including gpui::bench, BenchAppContext, renderer and task
  benchmarks, headless GPU frame data, responsiveness and hang regressions,
  feature isolation from test-support, and before/after performance evidence.
audience: platform
---

# GPUI Benchmarks

## Reference models

Georges, Buytaert & Eeckhout, "Statistically Rigorous Java Performance Evaluation" (OOPSLA 2007, `doi:10.1145/1297027.1297033`), Criterion.rs statistical benchmarking, and Rust Performance Book; `onto_anchor` → derived `frame_budget` and `instructions_per_cycle`.

## Initial and target condition

- **Initial condition:** the user-visible slowdown, frame drop or hang as observed (or explicitly unmeasured), the production path and competing UI work, baseline commit, fixed workload, platform, feature graph, and measurement configuration. If there is no measured baseline, do not describe it as a regression.
- **Target condition:** for *benchmark design*, a production-shaped fixture that reproduces the symptom on the baseline while asserting completion and work counts. For *fix evaluation*, a predeclared user-visible responsiveness threshold or direction, with the same benchmark/config on baseline and candidate, no correctness loss, and observed results including timing uncertainty. A threshold invented after reading the candidate result is not a target.

## When to Use

Use this skill when a user asks to benchmark GPUI code, reproduce a UI hang or frame drop, evaluate a performance fix, use `#[gpui::bench]`, interpret `BenchReport`, or review whether a GPUI benchmark represents production.

The primary goal is UI responsiveness. Throughput matters, but a UI that finishes work quickly while blocking input and frames is still regressed.

## When NOT to Use

- Non-GPUI benchmarks — the APIs, feature gates, and frame-data paths are GPUI-specific.
- Running measured benchmarks concurrently — parallel benchmark processes contaminate each other's results (its own rule).
- Performance claims without a reproducing benchmark — a fix should include or extend a benchmark that reproduces its problem, or explain why not.

## Instructions — start with the performance question

Before editing, establish or derive:

1. What user-visible problem is being reproduced: slow computation, long foreground poll, delayed input, frame drops, scrolling hitch, GPU draw cost, or a true hang?
2. What production event starts the work, and what path performs it?
3. What competing UI work must remain responsive? Prefer a rendered progress indicator, cursor, spinner, or scrolling frame when practical.
4. What target frame rate applies? GPUI defaults to 120 FPS, an 8.33 ms frame budget. At 60 FPS the budget is 16.67 ms.
5. What fixed workload sizes expose a progression from normal to degraded to severe?
6. What state proves the workload completed without dropping, duplicating, or reordering work?
7. Which commits are the baseline and candidate, and can the exact same benchmark code run on both?

Ask only for inputs that cannot be derived from the repository, issue, trace, or existing benchmark.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|------|------|-------------------|
| Plan | P | the predeclared target and falsifier, set before any candidate run |
| Do, Check | D | Criterion output, `BenchReport` frame data, the fixture's completion and work-count assertions, and `lisp_eval` gates `GPB-1` (feature isolation & timeout) and `GPB-2` (work conservation & frame budget) |
| Act | P | bounded to one fixture correction; the implementation owner decides the next experiment |

No template: the arithmetic is Criterion's and the work is benchmark code.

## Local PDCA — benchmark evidence, not a formatting loop

1. **Plan:** state which target above applies, the expected observation and falsifier, the baseline and candidate identities (when applicable), workload, competing-frame signal, correctness invariant, and a predeclared target. The target may be a directional improvement with uncertainty rather than an arbitrary fixed millisecond cutoff.
2. **Do:** use the production-shaped setup below; run bounded smoke before measured runs, then follow the identical before-and-after method. Keep receipts and traces under `{artifacts_dir}/skills/gpui-bench/{date}-{run}/`. Never run measured variants concurrently.
3. **Check:** run `lisp_eval` gates `GPB-1` and `GPB-2` (defined in `## Regression case` below) over the measured run facts, and compare actual baseline/candidate readings with the predeclared target, including frame responsiveness, total completion, correctness/work counts, sample variation and fixture fidelity. A compiler pass, empty trace, timeout, unsupported platform or missing baseline is `unverified`, not a performance pass. A faster median with worse frames or lost work fails the target.
4. **Act (bounded):** if the *measurement fixture* is invalid or noisy, correct one specified fixture/measurement defect and repeat the same smoke and comparison once, with the original target unchanged. If a valid measurement shows a real regression or no supported improvement, report that result and hand the next experiment to the implementation owner; do not tune the benchmark to make it pass. Stop after the first valid passing Check or this one correction, and report any remaining gap. The operator's outcome judgment remains separate from this run.

## Constraints

- A benchmark must not enable any crate's `test-support` feature, directly or transitively.
- Use production constructors, storage, executors, rendering, synchronization, and data sizes whenever practical.
- Do not use `TestAppContext`, deterministic test executors, reduced test-only CRDT settings, fake clocks, fake filesystems, or fake services merely because setup is easier.
- A narrow benchmark seam may simulate an external boundary such as a PTY, server, or filesystem event, but everything after that boundary should follow the production path.
- A performance fix should normally include or extend a benchmark that reproduces its problem. If it does not, explain why before implementing the fix.
- Every benchmark or profile invocation run by an agent must have a hard timeout of at most five minutes. Use `timeout_ms <= 300000` with the terminal tool.
- Run smoke and quick modes before measured runs. Never start an unbounded profile or Criterion run.
- Do not run measured benchmarks concurrently. Parallel benchmark processes contaminate each other's results.
- Preserve correctness assertions in benchmark fixtures. Faster output that loses work is not an improvement.
- Never invent timing, frame, percentile, or throughput results.

## Verify feature isolation first

Use GPUI's canonical `bench-support` feature. The published `bench` feature is a temporary compatibility alias; new code should not use it. Neither feature may enable `test-support`.

Inspect the complete feature graph for the actual benchmark package:

```sh
feature_tree="$(cargo tree -p <benchmark-package> -e normal,build,dev,features)"
if printf '%s\n' "${feature_tree}" | grep -F 'feature "test-support"'; then
  echo 'benchmark graph contains test-support' >&2
  exit 1
fi
```

Also use inverse feature trees when diagnosing a leak:

```sh
cargo tree -p <benchmark-package> -e features -i gpui
cargo tree -p <benchmark-package> -e features -i <crate-under-benchmark>
```

Cargo unifies features across every target in one package. If an unrelated benchmark needs `test-support`, move the production benchmark to a separate package when necessary; selecting one `--bench` target does not undo package-wide feature unification.

Add a repository script or CI check for important isolation rules. Do not rely only on a one-time manual `cargo tree` inspection.

## Benchmark-only APIs

Use these feature names:

- `bench-support`: benchmark infrastructure and narrow, production-faithful constructors or external-boundary seams.
- `test-support`: test doubles, mutation hooks, failure injection, and test harnesses. It is forbidden in benchmark graphs.

The `#[gpui::bench]` attribute keeps its existing name. The Cargo feature describes support consumed by benchmark targets, not the benchmark declaration itself.

When a useful function is currently test-gated:

1. Determine whether its behavior is production-safe or whether it is a fake.
2. Extract shared production logic into a private primitive when possible.
3. Expose the smallest wrapper under `#[cfg(any(test, feature = "bench-support"))]`.
4. Keep mutations, failure injection, and fake global state test-only unless the benchmark specifically models that production boundary.
5. Add a parity test when the benchmark wrapper must match an existing test helper.
6. Verify that enabling `bench-support` alone brings in no `test-support` feature.

Prefer a seam that supplies bytes or events to a production pipeline over widening an entire fake test harness.

## Model the production path

Map the workload before constructing the fixture:

```text
production trigger
    -> queue or event boundary
    -> background preparation
    -> foreground application
    -> invalidation
    -> layout
    -> prepaint
    -> paint
    -> present
    -> observable completion
```

Keep each relevant boundary in the benchmark. For a queue or stream, drive enough work to exceed capacity and let a concurrent producer refill it while the consumer drains. A burst that fits entirely in the queue cannot reproduce sustained backpressure.

Use realistic expensive shapes, not only easy append-only inputs. For rendering, include representative text lengths, styles, images, tools, comments, viewport sizes, and invalidation patterns. Change one workload dimension at a time so scaling remains interpretable.

Separate each iteration into:

1. **Prepare:** construct or reset state outside timing.
2. **Measure:** perform the production operation.
3. **Validate:** assert output, work counts, ordering, and completion outside timing when possible.

State whether caches, glyph atlases, storage, and other fixtures are cold or warm. Do not accidentally compare a cold baseline with a warm candidate.

## GPUI Measurement API, Counters & Profiling Reference

The detailed `#[gpui::bench]` macro options, `BenchAppContext` / `BENCH_MEASUREMENT` counter tables, headless GPU frame metrics, and macOS `xctrace` export/symbolication recipes live in [references/api-and-profiling.md](references/api-and-profiling.md). Read it when authoring or profiling a benchmark.

## Using agents well

Delegate independent analysis, not competing benchmark measurements.

Useful parallel roles:

- **Production-path auditor:** maps the real entry point, queues, executors, storage, rendering, and completion signal; read-only.
- **Feature-isolation auditor:** proves the graph contains no `test-support` and identifies the smallest `bench-support` seams; read-only.
- **Workload designer:** derives realistic fixed inputs from the incident, trace, or production data shapes and defines correctness checks; read-only.
- **Profile analyst:** analyzes an existing xctrace or miniprof without loading the raw profile into model context.

Keep one owner for benchmark implementation and measured runs. Do not let two agents modify the same fixture or run CPU or GPU measurements concurrently.

Every delegated task must state:

- exact branch/base and files in scope;
- the production path and user-visible symptom;
- the prohibition on `test-support`;
- the five-minute timeout for every benchmark invocation;
- required correctness checks and metrics;
- whether the task is read-only or may edit;
- that no PR should be opened until the benchmark reproduces the baseline and validates the candidate.

Ask agents to retain large trace exports and benchmark logs on disk and report only focused aggregates.

## Review checklist

Before accepting a GPUI benchmark, verify:

- [ ] The benchmark states the user-visible performance hypothesis.
- [ ] The exact benchmark feature graph has zero `test-support` occurrences.
- [ ] Any `bench-support` seam is narrow and production-faithful.
- [ ] The benchmark uses production storage, executors, and render paths where they affect the result.
- [ ] Setup is excluded from the timed interval unless setup is the operation being measured.
- [ ] Inputs are deterministic, fixed, realistic, and include a severe case.
- [ ] Cache state is controlled and documented.
- [ ] A responsiveness signal competes with the heavy work when foreground starvation matters.
- [ ] Frame metrics and completion throughput are both reported.
- [ ] Instructions and IPC (Linux and Apple Silicon) and foreground context switches (Linux) are reported next to wall time, and none is presented alone as the whole result.
- [ ] Final correctness, ordering, and work counts are asserted.
- [ ] The workload completes under bounded smoke and measured runs.
- [ ] The same benchmark code runs on baseline and candidate.
- [ ] Results include raw percentiles, maxima, and confidence information, and disclose regressions.
- [ ] Headless GPU coverage (Metal on macOS, wgpu on Linux) or its absence on Windows is stated.
- [ ] A deterministic regression test covers the non-timing invariant where practical.
- [ ] Benchmark and profile commands are bounded to five minutes and not run concurrently.

## Reporting results

Lead with whether the user-visible responsiveness problem was reproduced and whether the candidate fixed it. Then provide:

1. Exact commits, command, profile, platform, FPS, inputs, and sample configuration.
2. Foreground and frame metrics plus total completion before and after.
3. Correctness and work-count evidence.
4. Feature-isolation evidence.
5. Headless-renderer limitations and sources of noise.
6. Remaining expensive work and the next profile or optimization to pursue.

## Regression case

All receipts executed live (2026-10-01, batch-13 audit):

- Feature-isolation probe, clean: `cargo tree -p hkask-media-benchmarks -e
  normal,build,dev,features` (5,414 lines) greps zero
  `feature "test-support"` occurrences — the kask-owned benchmark package
  passes the isolation rule. The upstream `crates/benchmarks` package
  intentionally enables `test-support` in its dev-dependencies and fails
  this probe; it is upstream's package, outside this skill's isolation
  rule — do not "fix" it, and do not host production-shaped kask benchmarks
  there (the separate-package rule is what `hkask-media-benchmarks` exists
  to satisfy).
- Work-count reconciliation, green: 1,000 enqueued = 1,000 completed +
  0 dropped, 0 ordering violations, final state asserted → `true`.
- Work-count reconciliation, dropped work: 1,000 = 998 + 2 → `false` —
  the `(= work_dropped 0)` clause fails; a faster run cannot hide dropped
  work.
- Work-count reconciliation, ordering violation: counts green but
  `ordering_violations: 1` → `false`.

The pre-run isolation/timeout gate (`GPB-1`) and post-run work-conservation & frame-budget gate (`GPB-2`, grounded in Georges, Buytaert & Eeckhout, "Statistically rigorous Java performance evaluation", OOPSLA 2007 `doi:10.1145/1297027.1297033` and `derived:frame_budget` / `derived:instructions_per_cycle`) execute over flat scalar bindings in `lisp_eval`:

- **`GPB-1`** (pre-run isolation and timeout gate):
  - form: `(and (numberp test_support_occurrences) (= test_support_occurrences 0) (numberp timeout_ms) (> timeout_ms 0) (<= timeout_ms 300000) (numberp concurrent_bench_runs) (= concurrent_bench_runs 0))`
  - env: `{ "test_support_occurrences": <grep count>, "timeout_ms": <positive timeout <= 300000>, "concurrent_bench_runs": <concurrent bench process count> }`
  - receipts:
    ```lisp-receipts
    {"gate":"GPB-1","case":"clean-isolated-run","env":{"test_support_occurrences":0,"timeout_ms":180000,"concurrent_bench_runs":0},"expected":true}
    {"gate":"GPB-1","case":"zero-timeout-refused","env":{"test_support_occurrences":0,"timeout_ms":0,"concurrent_bench_runs":0},"expected":false}
    {"gate":"GPB-1","case":"over-five-minute-timeout-refused","env":{"test_support_occurrences":0,"timeout_ms":300001,"concurrent_bench_runs":0},"expected":false}
    {"gate":"GPB-1","case":"test-support-leak-refused","env":{"test_support_occurrences":1,"timeout_ms":180000,"concurrent_bench_runs":0},"expected":false}
    {"gate":"GPB-1","case":"concurrent-run-refused","env":{"test_support_occurrences":0,"timeout_ms":180000,"concurrent_bench_runs":1},"expected":false}
    ```

- **`GPB-2`** (post-run work-conservation and frame-budget gate):
  - form: `(and (numberp work_enqueued) (> work_enqueued 0) (numberp work_completed) (= work_enqueued work_completed) (numberp work_dropped) (= work_dropped 0) (numberp ordering_violations) (= ordering_violations 0) (numberp candidate_p99_ms) (> candidate_p99_ms 0) (numberp frame_budget_ms) (> frame_budget_ms 0) (<= candidate_p99_ms frame_budget_ms))`
  - env: `{ "work_enqueued": <positive fixture counter>, "work_completed": <fixture counter>, "work_dropped": <fixture counter>, "ordering_violations": <fixture counter>, "candidate_p99_ms": <positive observed p99 frame ms>, "frame_budget_ms": <positive predeclared target ms, e.g. 8.33 at 120 FPS> }`
  - receipts:
    ```lisp-receipts
    {"gate":"GPB-2","case":"clean-conserved-within-budget","env":{"work_enqueued":1000,"work_completed":1000,"work_dropped":0,"ordering_violations":0,"candidate_p99_ms":6.2,"frame_budget_ms":8.33},"expected":true}
    {"gate":"GPB-2","case":"empty-workload-refused","env":{"work_enqueued":0,"work_completed":0,"work_dropped":0,"ordering_violations":0,"candidate_p99_ms":5.0,"frame_budget_ms":8.33},"expected":false}
    {"gate":"GPB-2","case":"dropped-work-refused","env":{"work_enqueued":1000,"work_completed":998,"work_dropped":2,"ordering_violations":0,"candidate_p99_ms":6.2,"frame_budget_ms":8.33},"expected":false}
    {"gate":"GPB-2","case":"ordering-violation-refused","env":{"work_enqueued":1000,"work_completed":1000,"work_dropped":0,"ordering_violations":1,"candidate_p99_ms":6.2,"frame_budget_ms":8.33},"expected":false}
    {"gate":"GPB-2","case":"over-frame-budget-refused","env":{"work_enqueued":1000,"work_completed":1000,"work_dropped":0,"ordering_violations":0,"candidate_p99_ms":9.5,"frame_budget_ms":8.33},"expected":false}
    ```

The skill's forms are executed at use time, never anchored in code.

## References

- [Criterion measurement analysis](https://bheisler.github.io/criterion.rs/book/analysis.html)
- [Criterion advanced configuration](https://bheisler.github.io/criterion.rs/book/user_guide/advanced_configuration.html)
- [Criterion external profiling](https://bheisler.github.io/criterion.rs/book/user_guide/profiling.html)
- [The Rust Performance Book: Profiling](https://nnethercote.github.io/perf-book/profiling.html)
- [The Rust Performance Book: General Tips](https://nnethercote.github.io/perf-book/general-tips.html)
