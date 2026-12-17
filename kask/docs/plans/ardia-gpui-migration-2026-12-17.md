---
title: "Ardia GPUI Migration Plan"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-17
version: "1.0.0"
status: "Proposed"
domain: "GPUI / Ardia migration"
mds_categories: [domain, composition, trust, lifecycle]
---

# Ardia GPUI migration plan — 2026-12-17

**This is a plan only. Implementation is not yet authorized.**

Status: **design only; no GPUI code has been replaced.** This plan is registered as D143 in `DIVERGENCE.md`. It covers milestone 2 only: moving zed-kask onto Ardia's GPUI. Ardia browser-panel hosting is milestone 3, Murmur is milestone 4, and policy/content rules are milestone 5.

Baseline observations: zed-kask HEAD `c115ff8231fe7e9eaeec7599089bdc163cb0af4e`, Ardia `9bba5d7d248be7a3733acef21f3f3f218c64a5e5`, engine key `256880bff0f2fddcd1e32e7e91d05e30d2853eaa`. The zed-kask tree is shared and other sessions are committing; re-run the census against the execution HEAD before editing.

## Operator constraints

- Option A stands: migrate zed-kask's GPUI to Ardia's version, then bring Ardia's browser crates in as vendored path dependencies. Do not write a replacement browser, engine binding, toolbar, or input-forwarding layer.
- The scratch Ardia build and page load succeeded. The operator removed the Chromium sandbox requirement on 2026-12-17; the scratch instance used `--no-sandbox`. This plan does not reintroduce that requirement. Ardia policy/content rules remain a separate milestone.
- Murmur remains `crates/html_to_markdown/src/murmur.rs` (D139): URL + sanitized page content + page image into the active Curator composer as an editable user draft, `auto_submit: false`, no popup and no status-bar control.
- Verification uses Rust tests and zed-kask's GPUI test harness. No visible Ardia/Zed window is launched without the operator's explicit go-ahead immediately before launch.

## The measured migration surface

The handoff counts were re-measured over `.rs` files, including tests, benches and examples. The resulting census is in [Appendix A](#appendix-a--ardia-gpui-file-census).

| Crate | zed-kask | Ardia | Common | Identical | Differ | zed-kask only | Ardia only |
|---|---:|---:|---:|---:|---:|---:|---:|
| `crates/gpui` | 155 | 230 | 101 | 28 | 73 | 54 | 129 |
| `crates/gpui_linux` | 28 | 55 | 28 | 13 | 15 | 0 | 27 |
| `crates/gpui_wgpu` | 6 | 28 | 5 | 0 | 5 | 1 | 23 |
| `crates/gpui_platform` | 7 | 9 | 1 | 0 | 1 | 6 | 8 |

This differs materially from the handoff count. In particular, Ardia's mandatory `src/fast` tree contributes 112 core files, 19 Linux files and 23 WGPU files that the earlier count did not capture. It is not an optional browser add-on:

- `gpui/src/gpui.rs:34-40,60-63` declares `mod fast` and redirects `bounds_tree`, `tab_stop`, and `taffy` into it.
- `gpui_wgpu/src/gpui_wgpu.rs:2` and `wgpu_renderer.rs:217,233` use `fast` in the normal renderer.
- `gpui_linux/src/fast/` supplies the attached host-loop, native-view and composition paths the browser needs.

**Conclusion:** replacing GPUI is a framework migration, not a file merge. The four crates must be replaced as one coherent unit; copying only the native-view files cannot work.

## Architecture decisions

### 1. One GPUI identity in the zed-kask workspace

Vendor Ardia's GPUI source at the existing `crates/gpui`, `crates/gpui_linux`, `crates/gpui_wgpu`, and `crates/gpui_platform` paths. Do not keep a second live `third_party/gpui` package in the zed-kask build graph. The editor and Ardia browser crates must share the same `gpui::App`, `Entity`, `Window`, `scheduler::Task`, `SharedString`, and foundational collection types. Two GPUI path packages with the same name/version are still different Rust types.

Ardia's `.rs` files are the baseline. Manifest edits are allowed only to bind Ardia's dependencies into the zed-kask workspace, preserve zed-kask's D67/D127/D141 requirements, exclude real-window tests from ordinary headless test runs, and remove the non-Linux target sections covered by the Linux-only decision. Record each intentional source delta in D143. A source-byte comparison excluding that explicit delta list must remain clean.

Cargo cannot represent two path packages named `gpui 0.2.2` in one lockfile, even under aliases. The identity spike therefore uses separate graphs for Ardia GPUI and zed-kask GPUI, each proving its public `Task`/`SharedString` types are the local foundational types; it does not attempt a direct cross-GPUI assignment.

### 2. Foundational crate identity: keep zed-kask's copies, do not import gpui-fast's

Ardia's GPUI manifests resolve these packages from `longbridge/gpui-fast` at `5ac1f03aa1d9a570159c06db4996f35de1e1a1ba`:

`bench_metrics`, `collections`, `derive_refineable`, `gpui_macros`, `gpui_shared_string`, `gpui_util`, `http_client`, `http_client_tls`, `perf`, `refineable`, `reqwest_client`, `scheduler`, `sum_tree`, `util_macros`, `ztracing`, `ztracing_macro`.

Bind those dependency names to zed-kask's existing workspace paths, not to the git source. The APIs are source-compatible where Ardia uses them; using one path identity is what matters:

- `scheduler`: `UtcTime` is a private alias for `web_time::SystemTime` on the gpui-fast side, matching zed-kask's public `SystemTime`; `executor.rs` is byte-identical. zed-kask's scheduler also carries a lock-order deadlock fix that gpui-fast lacks, so importing gpui-fast's scheduler would be a regression.
- `collections` + `gpui_util`: must move together. `TypeIdHashMap` embeds `gpui_util::TypeIdHashBuilder`; zed-kask's `collections` supplies the same API through `gpui_util::collections`. Adopting gpui-fast's `gpui_util` globally would break 48 zed-kask uses in 45 files because it removes that module.
- `http_client`, `http_client_tls`, `reqwest_client`, `gpui_shared_string`, `refineable`, `derive_refineable`, `gpui_macros`, `util_macros`, `bench_metrics`, `perf`, `ztracing`, and `ztracing_macro`: use the existing workspace versions so types crossing GPUI's public API stay identical. zed-kask's `http_client` is the more explicit manifest (the D99 serde-derive feature).
- `sum_tree`: zed-kask's public API matches; gpui-fast adds tracing instrumentation. The instrumentation is an observability difference to validate, not a reason to fork `sum_tree`.

Do not globally adopt gpui-fast's versions of these crates. Verify the final graph with `cargo metadata` and `cargo tree -d`: exactly one package ID/source for `gpui`, `scheduler`, `collections`, `gpui_util`, `gpui_shared_string`, `http_client`, and the rest of the list; no remaining gpui-fast source for them.

### 3. External versions Ardia's renderer actually needs

Keep the Ardia-specific dependency versions inside the migrated crates unless a workspace consumer requires otherwise:

- `taffy = 0.15.0` (Ardia's GPUI uses it; zed-kask currently pins `0.16.1`, and `crates/gpui` is the only zed-kask consumer, so move the workspace pin).
- `wgpu`/`naga` at Ardia's `cddb2f5d80dc0009b2ef6767635140cacf90a007` (Ardia's `gpui_wgpu` uses it; zed-kask currently pins `31.0.1`). Other Ardia dependencies may resolve to newer compatible versions; verify `async-task`, `web-time`, `http`, `url`, `smol_str`, `heapless`, and `rayon` in the combined lockfile rather than assuming Ardia's lockfile wins.

### 4. Linux first; non-Linux backends are an explicit decision, not silent damage

The measured scope is Linux because the verified engine and browser requirement are Linux-only. Replacing core GPUI also breaks source compatibility for the un-replaced `gpui_apple`, `gpui_macos`, `gpui_windows`, `gpui_d3d11`, `gpui_web`, and `gpui_ios` crates on their targets: `ShapedGlyphs`, `AtlasInvalidationFlag`, and old `RenderImageParams` uses survive there.

The operator must choose before code execution:

1. **Linux-only migration, accepted non-Linux breakage:** register the non-Linux backends as a known unbuildable surface, do not claim cross-platform support, and schedule their port/removal as a named follow-up. This is only acceptable if the existing repository already treats those targets as unsupported.
2. **Migrate the matching Ardia backends too:** add `gpui_apple`, `gpui_macos`, `gpui_windows`, `gpui_web`, and `gpui_ios` from the same Ardia commit to D143's scope and validate each target that has an available toolchain. This increases the measured file surface beyond the current census.
3. **Retire the non-Linux backends from zed-kask** in the same migration if the operator confirms zed-kask is Linux-only, with the D-seam removal recorded. Do not let a Linux-only `cargo check` conceal the choice.

### 5. Preserve only live zed-kask behavior; retire the dead-code delta deliberately

There are 19 files changed from zed-kask's recorded upstream base `7abc5cfe` under the four GPUI paths. Only two are production behavior seams:

- D67: caller-location double-lease panics in `app.rs`, `app/async_context.rs`, `app/context.rs`, `app/entity_map.rs`, `gpui.rs`.
- D127: 32 MiB remote-image cap in `elements/img.rs`.

D141's GPUI hunk is its regression test in `platform_scheduler.rs`; the production fix is in `crates/workspace`.

The other 12 files are test/bench changes or dead-code/cfg cleanup, not live behavior: `app/bench_context.rs`, `profiler.rs`, `app/test_app.rs`, `platform.rs`, `platform/scap_screen_capture.rs`, `platform/threaded_dispatcher.rs`, `queue.rs`, `scene.rs`, `taffy.rs`, `gpui_linux/src/linux/platform.rs`, `gpui_linux/src/linux/x11/window.rs`, and `gpui_wgpu/src/wgpu_renderer.rs`. Do not port these mechanically. Ardia's equivalent code becomes the new baseline; re-run the dead-code ratchet and review any new allowances. If a cleanup still matters, record it under D143 with a pin.

## Re-application map

| Seam | What must survive | Re-application to Ardia GPUI |
|---|---|---|
| D67 | Closure-free `EntityMap::read`/`lease_erased` panic paths and `Location::caller()` in the message; `#[track_caller]` on entity/context entry points; `double_lease_panic_names_the_offending_call_site`. | Re-apply to Ardia's `entity_map.rs` (which currently uses `unwrap_or_else` and omits the caller location), `app.rs`, `app/async_context.rs`, `app/context.rs`, and the `AppContext` declaration in `gpui.rs`. Preserve Ardia's `fast::dependencies::note_update` call in `lease_erased`. Port both direct `Entity::read` and `AppContext::read_with` halves of the test. |
| D127 | 32 MiB remote image read bound and public `MAX_IMAGE_BYTES` gate contract; URL policy remains in agent UI. | Ardia already enforces `MAX_REMOTE_IMAGE_BYTES` with both a `Content-Length` precheck and `.take(max_bytes + 1)`, plus a separate local-file cap. Expose the remote value as public `MAX_IMAGE_BYTES = 32 * 1024 * 1024` (keep Ardia's private name as an alias if needed) and retain/port an oversized-content-length test. Run `check-agent-image-url-policy.sh` and its selftest. |
| D141 | The GPUI test proving an awaited background task completes while the main thread is parked, and a foreground task does not. | Port `block_completes_for_background_spawn_but_times_out_for_foreground_spawn` to Ardia's `platform_scheduler.rs` test surface and run it with the workspace regression. |
| Ardia env hooks | `ARDIA_FRAME_TAP`, `ARDIA_BACKGROUND`, `ARDIA_HOT_RELOAD_SOCKET` arrive with the source. | Audit before accepting the default path: no Ardia telemetry/frame tap/hot reload may activate without an explicit zed-kask setting. Rename or gate them if they would otherwise change editor behavior. |

## Compile-driven API migration

After the source replacement, use `cargo check --workspace --all-targets` as the exhaustive caller census. The following incompatibilities are already known; each needs behavior-preserving adaptation, not a blind signature edit.

### `open_window`: `Task<Result<_>>` → `Result<_>`

Ardia's `App::open_window` and `AsyncApp::open_window` open synchronously. Production call sites that currently await a task need restructuring while preserving error handling and window/tab ordering:

- `crates/workspace/src/workspace.rs:9867,12211`
- `crates/recent_projects/src/remote_connections.rs:239`, `remote_servers.rs:499`
- `crates/git_ui_core/src/worktree_picker.rs:2800`
- `crates/zed/src/main.rs:165`, `zed.rs:1697`, `watcher_debug.rs:54`, `visual_test_runner.rs:133`
- `crates/miniprofiler_ui/src/miniprofiler_ui.rs:171`
- `crates/settings_ui/src/settings_ui.rs:897`
- `crates/editor_benchmarks/src/main.rs:127`
- GPUI's own platform/test/example callers.

`TestAppContext::open_window` is already a synchronous test helper; do not change it as if it had the production signature.

### Painting and layout

- `Window::paint_layer` becomes `paint_layer(bounds, f)` and `Scene::push_layer` gains bounds. Update `crates/editor/src/element.rs` (six calls), `crates/editor/src/element/header.rs:452`, `crates/git_ui/src/git_graph.rs:3816`, and any Ardia-internal callers with the correct coordinate-space bounds. Do not substitute a full-window bound without checking scroll-layer clipping and repaint behavior.
- `ShapedGlyphs` is replaced by `Vec<ShapedGlyph>` in Ardia's text layout. Direct consumers include `crates/editor/src/element.rs:8117,8227`, `crates/gpui_web/src/run_replacements.rs`, `crates/gpui_apple/src/text_system.rs`, and `crates/gpui_windows/src/direct_write.rs`.
- `LineWrapper::truncation_range` is absent; port `crates/editor/src/code_context_menus.rs:2304-2309` to Ardia's text API.
- `Window::render_to_image` takes a scale argument; update visual/headless test callers. Native-view content is excluded from GPUI scene readback, so browser pixels must come from the engine capture path later, not `render_to_image`.
- `RenderImageParams` gains `half_float` and loses `Copy`; update `crates/gpui_platform/benches/atlas_upload.rs`, `crates/gpui_apple`, and `crates/gpui_d3d11` if those targets remain in scope.
- Ardia removes `AtlasInvalidationFlag`; `gpui_apple`/`gpui_d3d11` need porting or retirement.

### Tests, benches, and examples

- zed-kask has 54 core-only files (mostly `crates/gpui/examples`) and six `gpui_platform` benches that Ardia does not ship. Keep them only if they compile against Ardia's API; otherwise port or retire them under D143 with a recorded count. Do not let an unbuildable example set silently expand the migration.
- Ardia's `attached_linux`, `attached_macos`, and `attached_windows` tests are real-window tests (`gpui_platform/Cargo.toml:36-40`). Put them behind a non-default `attached-window-tests` feature and never run them under the headless gate or without explicit operator approval.
- Replace missing test hooks (`previewed_file`, `simulate_accessibility_activation`, `bench_window`, `set_asset_source`, `has_image_frame_atlas_entry`) with their Ardia equivalents or remove the zed-kask caller. The Quick Look path needs a product decision; do not leave a stub.

## Upstream-sync-style mechanics

Ardia is a **replacement upstream baseline**, not a branch to merge. Do not create a synthetic merge, use `-X ours`, or import Ardia's history. The operation is mapped re-application onto a pinned clean Ardia tree, with two-baseline verification: the pre-migration zed-kask tree and Ardia's source at `9bba5d7d`.

### Survival decisions and per-file strategy

These are recommendations for the operator checkpoint at execution; no code is authorized by this table.

| Unit | Constraint force | Strategy | Decision and reason |
|---|---|---|---|
| Whole `crates/gpui`, `gpui_linux`, `gpui_wgpu`, `gpui_platform` trees | Prohibition | `mapped-reapplication` | Replace from Ardia's baseline. A git merge is the wrong tool: 94 common files differ, mandatory `src/fast` trees are new, and the two package identities must not coexist. |
| D67: `app.rs`, `app/async_context.rs`, `app/context.rs`, `app/entity_map.rs`, `gpui.rs` | Prohibition | `mapped-reapplication` | **RETAIN.** Ardia still uses closure-based double-lease panics and omits `Location::caller()`. Re-apply at Ardia's `EntityMap::read`/`lease_erased`/`double_lease_panic`, the `AppContext` declaration, and `Entity`/`WeakEntity` entry points. Preserve `fast::dependencies::note_update`. |
| D127: `elements/img.rs` | Prohibition | `mapped-reapplication` | **SIMPLIFY.** Ardia already enforces a 32 MiB remote cap and a 128 MiB local cap with content-length and streaming checks. Keep that implementation; expose the public `MAX_IMAGE_BYTES` name the gate requires and port the behavior test, rather than replacing Ardia's stronger loader with zed-kask's. |
| D141: `platform_scheduler.rs` | Guardrail | test pin only | **RETAIN the pin.** Production behavior lives in `crates/workspace`; the GPUI hunk is the regression test proving background work completes inside `PlatformScheduler::block`. Re-run it against Ardia's scheduler/host loop. |
| 12 unregistered test/dead-code/cfg files | Evidence or Guideline | **RETIRE** | No live behavior to preserve. Ardia's versions become the baseline; re-run the dead-code and feature-matrix gates and review new allowances. |
| D142 hand-built browser prototype | — | retired already | Do not resurrect or reuse the number. |

### Functional inventory and topological order

Every unit appears once in the order. A Prohibition names its enforcement point; a downstream unit may not start until its prerequisites compile.

| ID | Defines | Uses | Must come after | Enforcement / oracle |
|---|---|---|---|---|
| F1 | One Cargo identity for GPUI and the foundational closure; Ardia-specific `taffy`/`wgpu`/`naga` versions | zed-kask workspace paths, Ardia manifests | none | Prohibition: `cargo metadata` + `cargo tree -d` show one package ID/source and no unexplained duplicates. |
| F2 | Clean Ardia source baseline at the four paths, with allowed manifest edits and real-window tests quarantined | F1 | F1 | Prohibition: source-pin checker and allowed-delta list. |
| F3 | D67 caller-location diagnostics | F2 | F2 | Prohibition: `double_lease_panic_names_the_offending_call_site`; markers name D67. |
| F4 | D127 public `MAX_IMAGE_BYTES` and Ardia's capped loader | F2 | F2 | Prohibition: oversized-content-length test + `check-agent-image-url-policy.sh` and selftest. |
| F5 | D141 GPUI regression pin | F2 | F2 | Guardrail: `block_completes_for_background_spawn`. |
| F6 | Adapted zed-kask callers (`open_window`, paint/layout, text, image, test hooks) | F2, F3, F4 | F3, F4 | Prohibition: `cargo check --workspace --all-targets`; targeted crate tests. |
| F7 | Headless evidence and D143 closeout | F3, F4, F5, F6 | F3, F4, F5, F6 | Evidence: the gate list below; no real-window tests. |

### Markers and two-baseline verification

- Add `// zed-kask: D67`, `// zed-kask: D127`, and `// zed-kask: D141` markers only to the functional hunks that carry those seams. Record `markers_before` and `markers_after` with `grep -c '// zed-kask:' <file>` and compare them with the re-applied unit count. Do not relabel them D143: D143 owns the baseline replacement, not the semantics of the older seams.
- Verify against **both** baselines. Against Ardia, every difference must be on the allowed-delta list (workspace manifest bindings, D67/D127/D141, test quarantine). Against pre-migration zed-kask, every removed file/function/example must be classified: Ardia replacement, registered retirement, or operator-approved removal.
- Do not accept an Ardia file wholesale when its absence would silently drop zed-kask work, and do not accept `-X ours`-style conflict resolution. Compare the final tree to both sources, not just the merge conflict list.
- At closeout, feed measured `cargo check`/test/invariant exits, marker counts, call-site counts, and F1–F7 into the UR-2/UR-3 checks from the `upstream-rebase` skill. Model-typed exits or counts are not evidence. Run `bash kask/scripts/upstream-rebase-preflight.sh --divergence-counts` and require exit 0.

## Execution stages

### Stage 0 — governance and a quiet tree

1. Re-run the census against the execution HEAD and compare with the recorded baseline.
2. Resolve the non-Linux scope decision and the examples/benches decision above. The implementation request must also name the branch/commit cadence; no branch is created by this plan.
3. Confirm no other session is editing the four GPUI directories, root `Cargo.toml`, `Cargo.lock`, or `DIVERGENCE.md`. Preserve all unrelated working-tree changes.
4. Record baseline evidence: `cargo check -p zed`; targeted D67/D127/D141 tests; `cargo test -p scheduler --lib`; dead-code ratchet state.

### Stage 1 — identity-only manifest spike

**Passed on 2026-12-17; no repository source was edited.** Scratch workspaces `/tmp/gpui-identity-ardia`, `/tmp/gpui-identity-platform`, and `/tmp/gpui-identity-zed` bound Ardia's GPUI to zed-kask's local foundational paths through a top-level gpui-fast patch table. Results:

1. `cargo check` in `/tmp/gpui-identity-ardia` exited 0. Metadata showed one local path package for each of `collections`, `derive_refineable`, `gpui_macros`, `gpui_shared_string`, `gpui_util`, `http_client`, `refineable`, `scheduler`, and `sum_tree`, with Ardia's `gpui` at `/tmp/ardia-ref/third_party/gpui/gpui` and zero gpui-fast packages.
2. `cargo check` in `/tmp/gpui-identity-platform` exited 0 for Ardia's `gpui`, `gpui_linux`, `gpui_wgpu`, and `gpui_platform` with `x11`/`wayland`, all against the same local foundational paths. Ardia's upstream warnings were the same missing-doc/unused-import warnings observed in the scratch app build.
3. Positive canaries compiled in each graph: Ardia and zed-kask `Task<u8>` each assign to local `scheduler::Task<u8>`; each `SharedString` assigns to local `gpui_shared_string::SharedString`; and `collections::TypeIdHashMap` assigns to `HashMap<TypeId, _, gpui_util::TypeIdHashBuilder>`.
4. The negative control in `/tmp/gpui-identity-negative` removed the `scheduler` patch and failed with `E0308` (exit 101), explicitly reporting two `scheduler` crate instances. The canary is therefore sensitive to the identity it claims to prove.
5. A cross-GPUI assignment is not a valid canary: two path packages named `gpui 0.2.2` collide in one Cargo lockfile, even under aliases. The final workspace has only one GPUI package, so this is a test-harness constraint, not a runtime design issue.

**Residual all-target finding:** `/tmp/gpui-identity-platform` metadata still resolves gpui-fast `gpui`, `gpui_apple`, `gpui_ios`, and `gpui_web` from non-Linux target sections. The Linux build passes, but Stage 2 must remove or replace those target sections; otherwise the full graph retains a second GPUI identity. This is the manifest half of the Linux-only backend retirement.

Stage 2 may start only after the operator authorizes the source replacement and the branch/quiet-tree step.

### Stage 2 — replace the four crate source trees

1. Replace `crates/gpui`, `crates/gpui_linux`, `crates/gpui_wgpu`, and `crates/gpui_platform` with the Ardia source at the pinned commit, excluding only recorded decisions about zed-kask examples/benches and real-window tests.
2. Apply the manifest bindings from Stage 1. Keep the Ardia source otherwise unchanged.
3. Add an Ardia source pin document and a checker that verifies the allowed-delta list, so later edits cannot silently drift from the pinned baseline.

### Stage 3 — re-apply D67/D127/D141 and adapt callers

1. Re-apply D67 and D127 exactly as mapped above; add their tests in the same change.
2. Port the D141 GPUI regression test and keep the workspace production fix unchanged.
3. Work the compiler census in order: `gpui` internal → `gpui_linux`/`gpui_wgpu`/`gpui_platform` → workspace crates → tests/benches/examples. Adapt `open_window`, paint/layout, text, image and test-hook call sites from the known list.
4. Review every `#[allow(dead_code)]` delta against `kask/scripts/dead-code-allow-baseline.txt`; do not regenerate the baseline just to silence new warnings.
5. Audit Ardia env hooks and remove or gate any default behavior that does not belong in zed-kask.

### Stage 4 — headless verification and DIVERGENCE closeout

1. Run the headless gates below. No real-window test is part of this stage.
2. Update D143 with the actual source delta, measured counts, tests run, non-Linux decision, and any intentionally retired examples/benches/cleanups.
3. Commit only with the operator's requested cadence and pathspec. Record the commit hash; until then the work is uncommitted.
4. Milestone 2's implementation is done only when the editor compiles and the targeted tests pass on Ardia GPUI. Browser panel hosting remains unstarted until milestone 3.

## Headless validation gates

Identity and compilation:

- `cargo metadata --format-version 1` and `cargo tree -d`: one identity for GPUI and every foundational crate, no gpui-fast source for the bound set, no unexplained duplicate external crate instances.
- `cargo check -p gpui -p gpui_linux -p gpui_wgpu -p gpui_platform --all-targets`
- `cargo check -p zed --tests`
- `cargo check --workspace --all-targets` (to expose test/bench/example callers). For a Linux-only migration, run the target-specific checks or record them as unverified; never claim cross-platform success from Linux.

Behavior (with `ZED_HEADLESS=1`; no visible windows):

- `cargo test -p gpui --lib double_lease_panic_names_the_offending_call_site`
- `cargo test -p gpui --lib asset_loader_rejects_oversized_remote_content_length` (or its D127 equivalent) and `bash kask/scripts/check-agent-image-url-policy.sh` + selftest
- `cargo test -p gpui --lib block_completes_for_background_spawn`
- `cargo test -p scheduler --lib` (including zed-kask's off-thread deadlock regression)
- `cargo test -p gpui_platform --lib`, `cargo test -p gpui_linux --lib`, and the relevant `gpui_wgpu` tests; real-window attached tests stay excluded
- Targeted suites for the adapted callers: `editor`, `workspace`, `project_panel`, `git_ui`, `git_ui_core`, `recent_projects`, `settings_ui`, `markdown`, `ui`, `miniprofiler_ui`, and `zed`'s visual test runner in headless mode.
- `bash kask/scripts/check-hkask-no-zed-deps.sh`
- `bash kask/scripts/build/check-zed-isolation.sh`
- `./script/clippy` scoped to the affected crates first, then the workspace gate. Also run `bash kask/scripts/check-agent-image-url-policy-selftest.sh`.

Any visual/editor smoke that would open a window is a separate operator-authorized step.

## Rollback and blast radius

- One logical change per commit; do not mix the GPUI replacement with browser panel or Murmur work.
- If Stage 1 identity fails, stop before copying source. If Stage 3 diverges, keep the tree compilable and return to the last committed stage rather than debugging a mixed tree.
- Restore only the four GPUI directories and their manifest hunks from the named pre-migration commit, using explicit pathspecs. Never use bare stash, `restore .`, `reset --hard`, or `fmt --all` in this shared tree.
- The 12 unregistered cleanup files are superseded by replacement, not preserved as permanent D-seams. D142 is retired, not reused.

## Decisions for execution

1. **Recommended:** retire the non-Linux backend crates and their target-specific manifest sections under D143, keeping zed-kask explicitly Linux-only. If cross-platform support is still required, take Ardia's matching backends into scope instead; do not leave them silently incompatible.
2. **Recommended:** retire zed-kask-only examples and the six zed-kask-specific `gpui_platform` benches unless one is named as an active tool. Retain Ardia's own tests/benches.
3. **Recommended:** after the other session commits or pauses, create a dedicated branch, make one compile-green integration commit for the source replacement and caller adaptation, then a validation/closeout commit. Stage 1 is complete; source replacement and branch creation await the operator's explicit go-ahead.





## Appendix A — Ardia GPUI file census

Generated from zed-kask HEAD `c115ff8231fe7e9eaeec7599089bdc163cb0af4e` and Ardia commit `9bba5d7d248be7a3733acef21f3f3f218c64a5e5`.
Counts are `.rs` files, including tests, benches and examples. `differs` lists added/deleted lines between the two files (`git diff --no-index --numstat`).

### `crates/gpui`

| File | Status | Lines (+/-) |
| `build.rs` | differs | +6 / -14 |
| `src/action.rs` | differs | +8 / -8 |
| `src/app.rs` | differs | +1314 / -598 |
| `src/app/async_context.rs` | differs | +32 / -11 |
| `src/app/bench_context.rs` | differs | +22 / -426 |
| `src/app/context.rs` | differs | +62 / -52 |
| `src/app/entity_map.rs` | differs | +199 / -65 |
| `src/app/headless_app_context.rs` | differs | +25 / -2 |
| `src/app/test_app.rs` | differs | +6 / -9 |
| `src/app/test_context.rs` | differs | +155 / -44 |
| `src/app/visual_test_context.rs` | differs | +3 / -2 |
| `src/arena.rs` | differs | +197 / -39 |
| `src/asset_cache.rs` | differs | +2 / -31 |
| `src/assets.rs` | differs | +496 / -18 |
| `src/bounds_tree.rs` | differs | +611 / -976 |
| `src/color.rs` | differs | +7 / -0 |
| `src/element.rs` | differs | +198 / -40 |
| `src/elements/anchored.rs` | differs | +153 / -73 |
| `src/elements/animation.rs` | differs | +34 / -9 |
| `src/elements/deferred.rs` | differs | +7 / -2 |
| `src/elements/div.rs` | differs | +6223 / -2210 |
| `src/elements/image_cache.rs` | differs | +20 / -13 |
| `src/elements/img.rs` | differs | +1631 / -169 |
| `src/elements/list.rs` | differs | +312 / -145 |
| `src/elements/mod.rs` | differs | +5 / -0 |
| `src/elements/svg.rs` | differs | +15 / -3 |
| `src/elements/text.rs` | differs | +3310 / -511 |
| `src/elements/uniform_list.rs` | differs | +1614 / -109 |
| `src/geometry.rs` | differs | +32 / -3 |
| `src/gestures.rs` | differs | +164 / -141 |
| `src/gpui.rs` | differs | +32 / -2 |
| `src/hot_reload.rs` | differs | +929 / -27 |
| `src/input.rs` | differs | +83 / -16 |
| `src/inspector.rs` | differs | +9 / -12 |
| `src/interactive.rs` | differs | +280 / -5 |
| `src/key_dispatch.rs` | differs | +138 / -77 |
| `src/keymap.rs` | differs | +158 / -26 |
| `src/keymap/binding.rs` | differs | +54 / -3 |
| `src/keymap/context.rs` | differs | +6 / -6 |
| `src/path_builder.rs` | differs | +93 / -2 |
| `src/path_winding.rs` | differs | +196 / -3 |
| `src/platform.rs` | differs | +643 / -268 |
| `src/platform/app_menu.rs` | differs | +21 / -7 |
| `src/platform/keyboard.rs` | differs | +7 / -3 |
| `src/platform/keystroke.rs` | differs | +5 / -0 |
| `src/platform/scap_screen_capture.rs` | differs | +121 / -2 |
| `src/platform/test/platform.rs` | differs | +19 / -11 |
| `src/platform/test/window.rs` | differs | +411 / -60 |
| `src/platform/threaded_dispatcher.rs` | differs | +0 / -3 |
| `src/platform_scheduler.rs` | differs | +3 / -47 |
| `src/profiler.rs` | differs | +36 / -16 |
| `src/profiler/hang/monitor.rs` | differs | +3 / -0 |
| `src/profiler/journal.rs` | differs | +105 / -19 |
| `src/queue.rs` | differs | +4 / -4 |
| `src/randomized_element_tree.rs` | differs | +22 / -21 |
| `src/scene.rs` | differs | +2175 / -172 |
| `src/style.rs` | differs | +2555 / -142 |
| `src/styled.rs` | differs | +159 / -84 |
| `src/subscription.rs` | differs | +6 / -1 |
| `src/svg_renderer.rs` | differs | +264 / -115 |
| `src/tab_stop.rs` | differs | +62 / -17 |
| `src/taffy.rs` | differs | +84 / -4 |
| `src/text_system.rs` | differs | +307 / -275 |
| `src/text_system/line.rs` | differs | +501 / -231 |
| `src/text_system/line_layout.rs` | differs | +349 / -459 |
| `src/text_system/line_wrapper.rs` | differs | +265 / -375 |
| `src/util.rs` | differs | +7 / -10 |
| `src/view.rs` | differs | +36 / -298 |
| `src/window.rs` | differs | +7085 / -2139 |
| `src/window/a11y.rs` | differs | +234 / -23 |
| `src/window/a11y/debug.rs` | differs | +20 / -12 |
| `src/window/native_view.rs` | differs | +2742 / -222 |
| `src/window/prompts.rs` | differs | +75 / -9 |
| `src/_accessibility.rs` | identical | — |
| `src/_ownership_and_data_flow.rs` | identical | — |
| `src/bench.rs` | identical | — |
| `src/colors.rs` | identical | — |
| `src/debug_overlay.rs` | identical | — |
| `src/elements/canvas.rs` | identical | — |
| `src/elements/container_query.rs` | identical | — |
| `src/elements/surface.rs` | identical | — |
| `src/executor.rs` | identical | — |
| `src/global.rs` | identical | — |
| `src/platform/layer_shell.rs` | identical | — |
| `src/platform/platform_info.rs` | identical | — |
| `src/platform/popup.rs` | identical | — |
| `src/platform/test.rs` | identical | — |
| `src/platform/test/dispatcher.rs` | identical | — |
| `src/platform/test/display.rs` | identical | — |
| `src/platform/visual_test.rs` | identical | — |
| `src/prelude.rs` | identical | — |
| `src/profiler/actions.rs` | identical | — |
| `src/profiler/hang.rs` | identical | — |
| `src/seeds.rs` | identical | — |
| `src/shared_uri.rs` | identical | — |
| `src/spring.rs` | identical | — |
| `src/test.rs` | identical | — |
| `src/text_system/font_fallbacks.rs` | identical | — |
| `src/text_system/font_features.rs` | identical | — |
| `tests/action_macros.rs` | identical | — |
| `tests/eq_hash.rs` | identical | — |
| `benches/focus_cleanup.rs` | zed-kask only | 141 |
| `examples/a11y.rs` | zed-kask only | 272 |
| `examples/active_state_bug.rs` | zed-kask only | 47 |
| `examples/anchor.rs` | zed-kask only | 207 |
| `examples/animation.rs` | zed-kask only | 373 |
| `examples/data_table.rs` | zed-kask only | 494 |
| `examples/drag_drop.rs` | zed-kask only | 158 |
| `examples/example_support/fonts.rs` | zed-kask only | 44 |
| `examples/example_support/image_http.rs` | zed-kask only | 90 |
| `examples/focus_visible.rs` | zed-kask only | 235 |
| `examples/gif_viewer.rs` | zed-kask only | 62 |
| `examples/gradient.rs` | zed-kask only | 278 |
| `examples/grid_layout.rs` | zed-kask only | 95 |
| `examples/hello_world.rs` | zed-kask only | 127 |
| `examples/image/image.rs` | zed-kask only | 223 |
| `examples/image_gallery.rs` | zed-kask only | 292 |
| `examples/image_loading.rs` | zed-kask only | 232 |
| `examples/input.rs` | zed-kask only | 917 |
| `examples/layer_shell.rs` | zed-kask only | 101 |
| `examples/list_example.rs` | zed-kask only | 176 |
| `examples/mouse_pressure.rs` | zed-kask only | 87 |
| `examples/move_entity_between_windows.rs` | zed-kask only | 164 |
| `examples/native_view.rs` | zed-kask only | 571 |
| `examples/native_view_appkit_field.rs` | zed-kask only | 226 |
| `examples/on_window_close_quit.rs` | zed-kask only | 104 |
| `examples/opacity.rs` | zed-kask only | 195 |
| `examples/ownership_post.rs` | zed-kask only | 56 |
| `examples/painting.rs` | zed-kask only | 533 |
| `examples/paths_bench.rs` | zed-kask only | 113 |
| `examples/pattern.rs` | zed-kask only | 136 |
| `examples/popover.rs` | zed-kask only | 197 |
| `examples/scrollable.rs` | zed-kask only | 78 |
| `examples/set_menus.rs` | zed-kask only | 134 |
| `examples/shadow.rs` | zed-kask only | 622 |
| `examples/svg/svg.rs` | zed-kask only | 108 |
| `examples/svg_animation.rs` | zed-kask only | 222 |
| `examples/system_notifications.rs` | zed-kask only | 155 |
| `examples/tab_stop.rs` | zed-kask only | 220 |
| `examples/testing.rs` | zed-kask only | 561 |
| `examples/text.rs` | zed-kask only | 434 |
| `examples/text_layout.rs` | zed-kask only | 117 |
| `examples/text_wrapper.rs` | zed-kask only | 144 |
| `examples/toggle_headless.rs` | zed-kask only | 315 |
| `examples/tree.rs` | zed-kask only | 64 |
| `examples/uniform_list.rs` | zed-kask only | 71 |
| `examples/view_example/example_editor.rs` | zed-kask only | 541 |
| `examples/view_example/example_input.rs` | zed-kask only | 121 |
| `examples/view_example/example_tests.rs` | zed-kask only | 131 |
| `examples/view_example/example_text_area.rs` | zed-kask only | 118 |
| `examples/view_example/view_example_main.rs` | zed-kask only | 179 |
| `examples/window.rs` | zed-kask only | 355 |
| `examples/window_movable.rs` | zed-kask only | 131 |
| `examples/window_positioning.rs` | zed-kask only | 247 |
| `examples/window_shadow.rs` | zed-kask only | 252 |
| `src/elements/liquid_glass.rs` | Ardia only | 1342 |
| `src/elements/visual_effect.rs` | Ardia only | 695 |
| `src/fast/a11y.rs` | Ardia only | 734 |
| `src/fast/app_borrow.rs` | Ardia only | 44 |
| `src/fast/beyond_window/bands.rs` | Ardia only | 382 |
| `src/fast/beyond_window/mod.rs` | Ardia only | 731 |
| `src/fast/beyond_window/outside_press.rs` | Ardia only | 101 |
| `src/fast/beyond_window/present.rs` | Ardia only | 583 |
| `src/fast/beyond_window/test_host.rs` | Ardia only | 122 |
| `src/fast/bidi_wrap.rs` | Ardia only | 345 |
| `src/fast/bounds_tree.rs` | Ardia only | 972 |
| `src/fast/clock.rs` | Ardia only | 8 |
| `src/fast/composition.rs` | Ardia only | 2838 |
| `src/fast/dependencies.rs` | Ardia only | 1472 |
| `src/fast/dispatch.rs` | Ardia only | 145 |
| `src/fast/dynamic_textures.rs` | Ardia only | 1134 |
| `src/fast/em_metrics.rs` | Ardia only | 74 |
| `src/fast/global_id.rs` | Ardia only | 137 |
| `src/fast/glyph_transform.rs` | Ardia only | 99 |
| `src/fast/glyphs.rs` | Ardia only | 533 |
| `src/fast/interactive_text.rs` | Ardia only | 246 |
| `src/fast/interactivity.rs` | Ardia only | 151 |
| `src/fast/layers/background.rs` | Ardia only | 145 |
| `src/fast/layers/direct.rs` | Ardia only | 1193 |
| `src/fast/layers/hover_freeze.rs` | Ardia only | 619 |
| `src/fast/layers/input.rs` | Ardia only | 412 |
| `src/fast/layers/invalidate.rs` | Ardia only | 1261 |
| `src/fast/layers/lists.rs` | Ardia only | 3600 |
| `src/fast/layers/mod.rs` | Ardia only | 211 |
| `src/fast/layers/overlay.rs` | Ardia only | 154 |
| `src/fast/layers/paint.rs` | Ardia only | 1207 |
| `src/fast/layers/policy.rs` | Ardia only | 732 |
| `src/fast/layers/record.rs` | Ardia only | 73 |
| `src/fast/layers/reuse.rs` | Ardia only | 436 |
| `src/fast/layers/row_paint.rs` | Ardia only | 1701 |
| `src/fast/layers/scene.rs` | Ardia only | 822 |
| `src/fast/layers/scroll_to_bottom.rs` | Ardia only | 61 |
| `src/fast/layers/tile_cache.rs` | Ardia only | 364 |
| `src/fast/layers/tiles.rs` | Ardia only | 436 |
| `src/fast/layers/verify.rs` | Ardia only | 278 |
| `src/fast/layers/wheel.rs` | Ardia only | 114 |
| `src/fast/layers/work.rs` | Ardia only | 247 |
| `src/fast/layout.rs` | Ardia only | 3050 |
| `src/fast/layout_bounds.rs` | Ardia only | 140 |
| `src/fast/layout_key.rs` | Ardia only | 318 |
| `src/fast/line_break.rs` | Ardia only | 376 |
| `src/fast/list_height_hint.rs` | Ardia only | 39 |
| `src/fast/list_measure.rs` | Ardia only | 406 |
| `src/fast/misc/idle_frame_power.rs` | Ardia only | 37 |
| `src/fast/misc/mod.rs` | Ardia only | 8 |
| `src/fast/misc/nested_task_timing.rs` | Ardia only | 90 |
| `src/fast/misc/reentrant_window.rs` | Ardia only | 321 |
| `src/fast/misc/touch_fling.rs` | Ardia only | 29 |
| `src/fast/mod.rs` | Ardia only | 58 |
| `src/fast/number_shaping.rs` | Ardia only | 313 |
| `src/fast/observers.rs` | Ardia only | 137 |
| `src/fast/path_cache.rs` | Ardia only | 375 |
| `src/fast/pointer.rs` | Ardia only | 43 |
| `src/fast/retained.rs` | Ardia only | 2587 |
| `src/fast/rounded_clip.rs` | Ardia only | 601 |
| `src/fast/rounded_clip_fixtures.rs` | Ardia only | 561 |
| `src/fast/rounded_clip_scene.rs` | Ardia only | 325 |
| `src/fast/scene.rs` | Ardia only | 858 |
| `src/fast/scroll_cull.rs` | Ardia only | 5576 |
| `src/fast/splice.rs` | Ardia only | 2582 |
| `src/fast/stats.rs` | Ardia only | 306 |
| `src/fast/tab_stop.rs` | Ardia only | 654 |
| `src/fast/taffy.rs` | Ardia only | 3008 |
| `src/fast/tests/a11y.rs` | Ardia only | 808 |
| `src/fast/tests/beyond_window.rs` | Ardia only | 1706 |
| `src/fast/tests/cached_layout.rs` | Ardia only | 117 |
| `src/fast/tests/dependencies.rs` | Ardia only | 77 |
| `src/fast/tests/dispatch.rs` | Ardia only | 285 |
| `src/fast/tests/dynamic_textures.rs` | Ardia only | 194 |
| `src/fast/tests/em_metrics.rs` | Ardia only | 147 |
| `src/fast/tests/font_resolution.rs` | Ardia only | 91 |
| `src/fast/tests/global_id.rs` | Ardia only | 213 |
| `src/fast/tests/glyph_transform.rs` | Ardia only | 160 |
| `src/fast/tests/interactive_text.rs` | Ardia only | 764 |
| `src/fast/tests/layers.rs` | Ardia only | 4754 |
| `src/fast/tests/layers_lists.rs` | Ardia only | 5054 |
| `src/fast/tests/layers_oracle.rs` | Ardia only | 1132 |
| `src/fast/tests/layout.rs` | Ardia only | 936 |
| `src/fast/tests/list_height_hint.rs` | Ardia only | 259 |
| `src/fast/tests/list_measure.rs` | Ardia only | 662 |
| `src/fast/tests/misc/idle_frame_power.rs` | Ardia only | 37 |
| `src/fast/tests/misc/image_paint.rs` | Ardia only | 207 |
| `src/fast/tests/misc/mod.rs` | Ardia only | 6 |
| `src/fast/tests/misc/reentrant_window.rs` | Ardia only | 173 |
| `src/fast/tests/misc/touch_fling.rs` | Ardia only | 28 |
| `src/fast/tests/mod.rs` | Ardia only | 38 |
| `src/fast/tests/number_shaping.rs` | Ardia only | 271 |
| `src/fast/tests/observers.rs` | Ardia only | 123 |
| `src/fast/tests/oracle.rs` | Ardia only | 1069 |
| `src/fast/tests/pointer.rs` | Ardia only | 277 |
| `src/fast/tests/retained.rs` | Ardia only | 3406 |
| `src/fast/tests/retained_bench.rs` | Ardia only | 120 |
| `src/fast/tests/scene_order.rs` | Ardia only | 347 |
| `src/fast/tests/scroll_to_bottom.rs` | Ardia only | 101 |
| `src/fast/tests/splice.rs` | Ardia only | 731 |
| `src/fast/tests/splice_late_layout.rs` | Ardia only | 250 |
| `src/fast/tests/support.rs` | Ardia only | 61 |
| `src/fast/tests/tab_stops.rs` | Ardia only | 97 |
| `src/fast/tests/text.rs` | Ardia only | 795 |
| `src/fast/tests/text_shaping.rs` | Ardia only | 318 |
| `src/fast/tests/tooltip.rs` | Ardia only | 118 |
| `src/fast/tests/tracked_entities.rs` | Ardia only | 204 |
| `src/fast/tests/truncation.rs` | Ardia only | 241 |
| `src/fast/tests/wheel_notifies.rs` | Ardia only | 277 |
| `src/fast/text.rs` | Ardia only | 1382 |
| `src/fast/text_style.rs` | Ardia only | 210 |
| `src/fast/tracked_entities.rs` | Ardia only | 48 |
| `src/fast/truncation.rs` | Ardia only | 194 |
| `src/fast/windows_manifest.rs` | Ardia only | 14 |
| `src/frame_tap.rs` | Ardia only | 65 |
| `src/hot_patch.rs` | Ardia only | 247 |
| `src/platform/backdrop.rs` | Ardia only | 788 |
| `src/scene/group.rs` | Ardia only | 3389 |
| `src/scene/paint_effects.rs` | Ardia only | 2107 |
| `src/scene/underlay.rs` | Ardia only | 2031 |
| `src/scene/visual_effect.rs` | Ardia only | 751 |
| `src/text_system/ascii_fast.rs` | Ardia only | 700 |
| `src/view/cache_tests.rs` | Ardia only | 2516 |
| `src/window/catch_panic_tests.rs` | Ardia only | 1074 |
| `src/window/input_frame_tests.rs` | Ardia only | 348 |
| `src/window/liquid_glass.rs` | Ardia only | 464 |
| `src/window/paint_effects_tests.rs` | Ardia only | 773 |
| `src/window/press_style_tests.rs` | Ardia only | 184 |
| `src/window/visual_effect.rs` | Ardia only | 117 |

### `crates/gpui_linux`

| File | Status | Lines (+/-) |
| `src/gpui_linux.rs` | differs | +7 / -1 |
| `src/linux.rs` | differs | +15 / -1 |
| `src/linux/headless/window.rs` | differs | +3 / -1 |
| `src/linux/keyboard.rs` | differs | +172 / -1 |
| `src/linux/platform.rs` | differs | +305 / -18 |
| `src/linux/power.rs` | differs | +2 / -1 |
| `src/linux/system_notifications.rs` | differs | +4 / -4 |
| `src/linux/wayland.rs` | differs | +7 / -1 |
| `src/linux/wayland/client.rs` | differs | +1709 / -249 |
| `src/linux/wayland/serial.rs` | differs | +3 / -3 |
| `src/linux/wayland/window.rs` | differs | +987 / -104 |
| `src/linux/x11.rs` | differs | +4 / -0 |
| `src/linux/x11/client.rs` | differs | +625 / -92 |
| `src/linux/x11/clipboard.rs` | differs | +3 / -4 |
| `src/linux/x11/window.rs` | differs | +496 / -83 |
| `src/linux/dispatcher.rs` | identical | — |
| `src/linux/display_connection.rs` | identical | — |
| `src/linux/headless.rs` | identical | — |
| `src/linux/text_system.rs` | identical | — |
| `src/linux/wayland/clipboard.rs` | identical | — |
| `src/linux/wayland/cursor.rs` | identical | — |
| `src/linux/wayland/display.rs` | identical | — |
| `src/linux/wayland/layer_shell.rs` | identical | — |
| `src/linux/wayland/popup.rs` | identical | — |
| `src/linux/x11/display.rs` | identical | — |
| `src/linux/x11/event.rs` | identical | — |
| `src/linux/x11/xim_handler.rs` | identical | — |
| `src/linux/xdg_desktop_portal.rs` | identical | — |
| `src/fast/click_count.rs` | Ardia only | 73 |
| `src/fast/composition/mod.rs` | Ardia only | 12 |
| `src/fast/composition/occluders.rs` | Ardia only | 252 |
| `src/fast/composition/tests.rs` | Ardia only | 224 |
| `src/fast/composition/wayland.rs` | Ardia only | 896 |
| `src/fast/composition/x11.rs` | Ardia only | 1517 |
| `src/fast/mod.rs` | Ardia only | 32 |
| `src/fast/popup_host/mod.rs` | Ardia only | 8 |
| `src/fast/popup_host/wayland.rs` | Ardia only | 620 |
| `src/fast/popup_host/x11.rs` | Ardia only | 583 |
| `src/fast/wayland_connection.rs` | Ardia only | 114 |
| `src/fast/wayland_viewport.rs` | Ardia only | 60 |
| `src/fast/x11_compositor.rs` | Ardia only | 101 |
| `src/fast/x11_focus.rs` | Ardia only | 14 |
| `src/fast/x11_pointer_exit.rs` | Ardia only | 208 |
| `src/fast/x11_scale.rs` | Ardia only | 46 |
| `src/fast/x11_unseen_presses.rs` | Ardia only | 122 |
| `src/fast/x11_window_move.rs` | Ardia only | 345 |
| `src/fast/xim.rs` | Ardia only | 38 |
| `src/linux/desktop_font.rs` | Ardia only | 764 |
| `src/linux/host_loop.rs` | Ardia only | 83 |
| `src/linux/toplevel_role.rs` | Ardia only | 138 |
| `src/linux/wayland/native_views.rs` | Ardia only | 3001 |
| `src/linux/x11/frame_timer.rs` | Ardia only | 58 |
| `src/linux/x11/kept_above_family.rs` | Ardia only | 88 |
| `src/linux/x11/native_views.rs` | Ardia only | 2025 |
| `tests/shadow_knockout.rs` | Ardia only | 157 |

### `crates/gpui_wgpu`

| File | Status | Lines (+/-) |
| `src/cosmic_text_system.rs` | differs | +623 / -136 |
| `src/gpui_wgpu.rs` | differs | +7 / -1 |
| `src/wgpu_atlas.rs` | differs | +114 / -574 |
| `src/wgpu_context.rs` | differs | +11 / -14 |
| `src/wgpu_renderer.rs` | differs | +371 / -473 |
| `benches/layout_line.rs` | zed-kask only | 104 |
| `src/fast/atlas.rs` | Ardia only | 43 |
| `src/fast/bind_groups.rs` | Ardia only | 102 |
| `src/fast/colr_v1.rs` | Ardia only | 549 |
| `src/fast/composition.rs` | Ardia only | 128 |
| `src/fast/dynamic_textures.rs` | Ardia only | 1126 |
| `src/fast/dynamic_textures/tests.rs` | Ardia only | 630 |
| `src/fast/emoji_fonts.rs` | Ardia only | 60 |
| `src/fast/frame.rs` | Ardia only | 1151 |
| `src/fast/frame/tests.rs` | Ardia only | 113 |
| `src/fast/globals.rs` | Ardia only | 150 |
| `src/fast/layers/composite.rs` | Ardia only | 25 |
| `src/fast/layers/mod.rs` | Ardia only | 13 |
| `src/fast/layers/raster.rs` | Ardia only | 83 |
| `src/fast/layers/rounded_clip_texture_tests.rs` | Ardia only | 73 |
| `src/fast/layers/tests.rs` | Ardia only | 1220 |
| `src/fast/layers/tile_cache.rs` | Ardia only | 105 |
| `src/fast/mod.rs` | Ardia only | 27 |
| `src/fast/pass_state.rs` | Ardia only | 44 |
| `src/fast/rounded_clip.rs` | Ardia only | 668 |
| `src/fast/surface_format.rs` | Ardia only | 64 |
| `src/fast/synthetic_italic.rs` | Ardia only | 249 |
| `src/fast/vertex_storage_probe.rs` | Ardia only | 142 |
| `src/fast/wgpu_context.rs` | Ardia only | 71 |

### `crates/gpui_platform`

| File | Status | Lines (+/-) |
| `src/gpui_platform.rs` | differs | +62 / -13 |
| `benches/atlas_upload.rs` | zed-kask only | 264 |
| `benches/dashboard_table.rs` | zed-kask only | 390 |
| `benches/inspector_render.rs` | zed-kask only | 279 |
| `benches/primitives.rs` | zed-kask only | 443 |
| `benches/randomized_element_tree.rs` | zed-kask only | 1644 |
| `benches/realistic_ui.rs` | zed-kask only | 1860 |
| `benches/awagy_gauntlet.rs` | Ardia only | 2160 |
| `benches/coffee_gauntlet.rs` | Ardia only | 904 |
| `benches/turbo.rs` | Ardia only | 736 |
| `tests/attached_linux.rs` | Ardia only | 2277 |
| `tests/attached_macos.rs` | Ardia only | 6896 |
| `tests/attached_windows.rs` | Ardia only | 1882 |
| `tests/macos/layout_cycle.rs` | Ardia only | 806 |
| `tests/macos/native_hits.rs` | Ardia only | 177 |

