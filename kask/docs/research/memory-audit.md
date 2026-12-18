---
title: "Memory audit: frame-queue attribution and background-initializer confound"
audience: [developers, architects, agents]
last_updated: 2026-12-17
version: "1.0.0"
status: "Active"
domain: "Memory / GPUI"
mds_categories: [domain, composition, trust, lifecycle]
---

# Memory audit: frame-queue attribution and background-initializer confound

Date: 2026-12-17
Status: diagnostic record. No leak or ownership verdict. The post-isolation
baseline has not been run.

## Question

Does the GPUI frame-event queue explain the boundary Rust live-heap growth in
the opt-in memory-audit workload (3 warm-ups + 20 measured serial cycles, one
isolated editor process, 69 distinct session IDs)?

## Method

- Diagnostic binary: `target/release-fast/zed-kask`, SHA-256
  `683a027d5e2674228eba7fb302a5067580ac3773450803846cb67ee74d48f483`.
  This was a diagnostic build, not the installed editor.
- GDB `gdb -readnever`, breakpoint only at
  `zed_kask::memory_audit::sample`. 46 samples paired with 23 cycle rows, one
  PID, normal exit. Log SHA-256
  `7682fd74c1665e036d9a5a6ccfd5843bc98863612124280470a58dd102868e2e`.
- Layout was validated from the exact binary, not source order:
  `FRAME_TIMINGS` is `spin::Mutex<FrameTimings>`; the `VecDeque<FrameEvent>`
  occupies `+0x08` (capacity, buffer pointer, tail, head) and `total_pushed`
  is at `+0x28`. `size_of::<FrameEvent>() = 0x90 = 144` bytes, from the
  `push_back_mut` memcpy length and the `grow` stride.
- Attribution report: `frame-queue-attribution.md`, SHA-256
  `02192606b5795e772424315299cd866a226a6beb1819ce7fe774b4db51915232`.

## Findings

1. **Frame queue ruled out.** Over the measured interval its backing grew
   18,432 -> 147,456 bytes = **+129,024 bytes**, or **0.6406%** of the
   +20,141,232-byte boundary live-heap growth. In overall cycle 9 (measured
   cycle 6), capacity stayed at 512, so backing grew **0 bytes** against a
   +18,028,895-byte live-heap delta. Logical length grew 308 -> 364 events
   (+56 x 144 = 8,064 bytes, 0.0447%), but no backing allocation occurred.
2. **Per-thread task-timing buffers are real but secondary.** In a separate
   diagnostic run, `VecDeque<TaskTiming>` backing (56-byte elements, 16 MiB
   cap per thread) grew **+3,655,680 bytes**, **11.7%** of that run's
   +31,155,200-byte measured growth. These buffers grow by doubling and never
   shrink during the run.
3. **Background initializers dominate the large idle-window jumps.** Exact
   captures showed 15,728,640-byte allocations from language-model provider
   catalog fetches (Ollama, DeepSeek, OpenCode) via
   `model_catalog_cache::fetch_resource` / `ollama::State::fetch_models`.
   Sampled stacks also implicate `hkask_bridge_ontology::published::Index` /
   `OntologyGraph::build` (~20 MB estimated) and Wasmtime/Cranelift
   compilation (~16 MB idle-window delta). The 2-second quiesce window shows
   these allocations land outside `run_cycle`.
4. **No leak or ownership verdict.** Allocation site is not current owner;
   Rust live heap is not RSS, GPU memory, or native allocations; aggregate
   growth alone does not establish a leak.

## Harness changes

- `d503ca31e4` removed the temporary allocation-site sampler.
- `b89bf55353` gates built-in language-model provider registration and the
  native goal host behind the `memory-audit` feature, so the audit measures
  the scripted workload rather than background catalogs and drains.
- The quiesce step (in `63ab21ab16`) separates post-cycle idle allocation from
  cycle work.

## Limits and next step

- GDB perturbs timing; no latency comparison with the original baseline is
  made.
- The post-isolation 3+20 baseline has **not** been run. It requires launching
  the GUI audit process, which needs explicit operator approval for the
  display/focus impact. No window should be opened without notifying the
  operator and obtaining that approval.
- Raw logs and reports live under
  `~/Documents/zk-data/memory-audit.7783K1Sj/`: `frame-batch.log`,
  `task-batch.log`, `sites-batch3.log`, `sites-batch4.log`,
  `sites-batch5.log`, `deep-smoke.log`, and `frame-queue-attribution.md`.
- Experiment `exp_0a18e30ff22b4bf5b2e2c71ff4226c0b`, baseline variant
  `var_016c4132807c45ba9caa76935f4d3ab4`, fitness
  `fit_9f9b7617b06c41ebb1e004a7c302787b`; continues
  `exp_244fc2b13c62467d8364349b3521fa3d`.

## Interpretation

Steady-state growth under the approved workload is much smaller than the raw
boundary deltas suggest. Future audits should keep provider, goal, and other
background initialization out of the measured interval and treat one-time
lazy initializers as warm-up, not per-cycle retention.
