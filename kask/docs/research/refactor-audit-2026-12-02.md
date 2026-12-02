# Refactor-architecture audit — remediation record (2026-12-02)

Audit of the kask-scoped crates (core `kask/crates/`, `kask/mcp-servers/`,
and the GPUI panels/widgets in `crates/hkask-*`, `crates/{kanban,scenarios,media,nostr}_panel`),
followed by remediation. Read-only audit first; fixes landed only in the
commits listed below. Audit artifacts (sub-agent reports) live at
`/tmp/audit/*.md` and are ephemeral; this file is the durable record.

## Baseline and scope

- Baseline before any edit: `cargo check --workspace` exit 0
  (`/tmp/audit-check-baseline.log`). The tree was *not* pristine at session
  start (see Limitations).
- In scope: 26 core crates, 11 MCP server crates, 13 GPUI panel/widget
  crates, plus the composition roots that wire them.
- Out of scope (untouched): all upstream Zed crates; no D-seam register
  entries were edited except the D108 annotation added with operator approval.
- Method: `refactor-architecture` skill (explore → audit), three parallel
  read-only audit passes (core crates / MCP servers / GPUI panels) with
  `cargo metadata --no-deps` for the dependency graph; pin-test and
  reachability reasoning for the stale-test axis; `hkask_ipc_wire`,
  `hkask_types`, `hkask_steer_core`, and `hkask_mcp_test_support` as the
  consolidation targets.

## Commit sequence

| Commit | Contents |
|---|---|
| `d34be4c` | Phase 1 — wire constants single-sourced (`MAX_IPC_LINE_BYTES` → `hkask-ipc-wire`), kanban board-name constant from `hkask-ipc-wire`, schema-pin helpers into `hkask-mcp-test-support`, media/corpus/media envelope parsing unified on `parse_envelope`, `sanitize_for_prompt` into `hkask-steer-core`, `INVOKER_NOT_WIRED_MSG` → shared `NOT_WIRED_MESSAGE`, panel `serializable_item_registration_is_pinned` for kanban/scenarios, scenarios advertised-set containment check. |
| `efceccd` | Phase 2 — shared `loopback` scaffold (`bind_loopback`, `is_transient_accept_error`, `MAX_PENDING_CONNECTIONS`); kata-kanban test constructors collapsed to two named topologies in `test_support`; `decision_common` for EQM/MCDA; `render_probe` moved to `hkask-types` (dropped `hkask-tool-invoker` from scenarios-widget); `hkask-storage` crate docs name the three DB-error vocabularies; panel-ui wiring pin test. |
| `861dd79` | S-05 — `hkask_types::similarity`: one cosine implementation (f64, degenerate-safe) behind two contracts (`cosine_similarity` signed, `cosine_distance` on [0,2]); corpus retrieval keeps its historical `[0,1]` clamp at the score layer pending operator ruling. K-008 — `POOL_CONNECT_TIMEOUT` / `READ_ONLY_BUSY_TIMEOUT_MS` named. |
| `ac46384` | P-001 — `hkask-steer::center_panel`: `SteerPanel` trait + `steering_thread_picker` + `center_pane_panel_impls!` macro; four panels lose ~470 lines of duplicated scaffold; telemetry stays opt-in. |
| `ed9ba47` | K-001 — documented why `hkask-types → hkask-bridge-ontology` is forced (pinned registry resolver; cannot move to a leaf). |
| `e3f0d79` | D108 amended (operator-approved 2026-12-02): `nostr_panel` may link `kask_bridge` for `KaskSettings` + the `nostr_dm` SQLCipher store; other panels stay bridge-free; a second needing panel graduates the shared piece to a leaf. |
| `e89039b` | A-phase — dispatch literals in kanban/scenarios panels pinned to wire `TOOL_NAMES` (new tests); `INFERENCE_PROVIDERS` ↔ `InferenceConfig` defaults pinned (`registry_and_config_defaults_agree_on_provider_origins`); Blossom timeouts named (`PUBLIC_FETCH_TIMEOUT`/`LOCAL_SIDECAR_TIMEOUT`/`PUBLIC_MIRROR_FETCH_TIMEOUT`); SerpApi timeout decoupled from asset-download budget (`SERPAPI_SEARCH_TIMEOUT`); corpus `origin.json` sidecar validation merged into `read_origin_sidecar_object`; `AnyJsonValue` re-export documented as deliberate. |

## Findings disposition (all findings from the three audit passes)

Legend: **fixed** = code changed & verified; **ruled** = operator decision
recorded; **kept, recorded** = confirmed deliberate, left as-is; **open** = not done.

| ID | Sev | Disposition |
|---|---|---|
| K-001 | low | fixed (docs, `ed9ba47`) |
| K-002 | low | kept, recorded — documented as deliberate single import site (`e89039b`) |
| K-003 | low | fixed (`d34be4c`) |
| K-004 | low | fixed (`d34be4c`) |
| K-005 | low | fixed (`d34be4c`) |
| K-006 | low | fixed (`e89039b`) |
| K-007 | low | kept, recorded — three vocabularies named in `hkask-storage` docs (`efceccd`) |
| K-008 | low | fixed (named consts); asymmetry kept by operator ruling |
| K-009 | low | fixed (`d34be4c`) |
| S-01 | info | no action (verified clean: no zed deps in 11 servers) |
| S-02 | low | no action (test-only cross-server edge, documented) |
| S-03 | low | no action (watch item) |
| S-04 | med | fixed (`efceccd`) |
| S-05 | med | fixed single-source; clamp semantics kept pending ruling |
| S-06 | med | fixed (`efceccd`) |
| S-07 | med | fixed (`efceccd`) |
| S-08 | low | fixed (`d34be4c`) |
| S-09 | low | fixed (`d34be4c`) |
| S-10 | low | open — third SerpApi consumer absent; both copies now documented |
| S-11 | low | fixed (`e89039b`) |
| S-12 | low | fixed (`d34be4c`) |
| S-13 | low | fixed (`e89039b`) |
| S-14 | low | fixed (`e89039b`) |
| S-15 | info | no action |
| S-16 | info | no action; see Limitations (no full `--list` run) |
| S-17 | info | no action (media crate size noted) |
| P-001 | med | fixed (`ac46384`) |
| P-002 | med | fixed (`e89039b`) |
| P-003 | med | **open — needs operator UX ruling** (13 silent `return` sites in scenarios_panel when invoker is None) |
| P-004 | low | fixed (`d34be4c`) |
| P-005 | low | open — two request-lifecycle implementations (media `RequestLifecycle`, nostr `Request`) |
| P-006 | low | fixed (`d34be4c`) |
| P-007 | low | open — graph-widget hex colors, magic 0.4/4.0 offsets, unnamed 15s literal, `REFRESH_INTERVAL` duplication |
| P-008 | low | ruled (D108) (`e3f0d79`) |
| P-009 | low | open — viz-core media-widget edge + parallel LRU caches |
| P-010 | info | fixed (`efceccd`) |
| P-011 | low | fixed (`d34be4c`) |
| P-012 | low | fixed (`d34be4c`) |
| P-013 | info | kept — no stale tests found (verification-limited) |
| P-014 | low | open — `nostr_panel` pulls vendored-ffmpeg-capable media-widget (build hygiene only) |
| P-015 | low | fixed (`efceccd`) |
| P-016 | low | open — refresh-cadence asymmetry across the four panels (unconditional 10s vs quiescence vs opt-in) |

Stale-test axis: no unreachable/dead tests found anywhere in scope (static
pass only). Magic-constant axis: items fixed except P-007 (open).

## Open items needing operator input

1. **P-003** — should a missing invoker surface a toast/notice in scenarios_panel? (13 call sites; kanban already does this.)
2. **P-016** — unify panel refresh cadence (one policy) or document the 10 s blind poll / quiescence / opt-in divergence as intentional?
3. **S-05 clamp** — keep `[0,1]` clamp on corpus retrieval (current, unmeasured) or measure signed cosine on a QA-pair eval and decide from data?
4. **K-008 asymmetry** — keep 5 s writable / 120 s read-only busy_timeout (current) — no change requested; noted for the record.
5. **P-014** — drop `vendored` ffmpeg default for the media widget?
6. **P-009 / P-005 / P-007** — small refactors; say the word and they land as small commits.

## Verification record

- `cargo check --workspace --tests`: exit 0 (after every phase).
- `cargo test --workspace --no-fail-fast` (full run, 2026-12-02 after rebuild+restart):
  363 test binaries, **15,993 passed, 4 failed**. The four failures are all
  outside this audit's changes and are reproducible standalone:
  - `crates/extensions_ui --lib :: extension_suggestions::test_suggestion_returns_after_failed_install` — upstream test, `outstanding_operations().len()` still 1 after `run_until_parked`; no relation to any kask crate; fails 4/4 repeat runs in this environment.
  - `remote_server --test command :: test_remote_command_inherits_shell_environment` — fails because this machine's `sh` is a sandbox wrapper (`bash: no job control`, security violation on `shell-only-printenv`); environment-specific.
  - `sandbox --lib :: tests::network_events_report_denied_hosts` — expects a denied-host network event; this VM does not produce it (sandbox semantics differ).
  - `zed --bin zed-kask :: tests::test_action_namespaces` — the upstream-merged expected-namespace list still contains `bedrock`, `copilot`, `copilot_edit_predictions` (reintroduced by upstream merge d2a4fb6) although the fork removed those providers (D117 etc.); the kask panels' namespaces are all present and correct in the expected list.
  None of the four touch code modified by this audit (the kask bins/panels/servers all pass; hkask-mcp-server `bootstrap` integration test still requires `--all-features` as before).
- `cargo test --workspace -- --list` for the S-16 `#[ignore]` census: not run.
- Clippy/rustfmt not run workspace-wide (pre-existing repo state unknown);
  edited files were kept rustfmt-clean.

## Post-rebuild verification (2026-12-02, after operator rebuild+restart)

- `.zed-kask-build-info`: `commit=480ace3`, `built_at_utc=2026-12-02T10:38:05Z`, profile `release-fast`; all 11 `hkask-mcp-*` binaries and `zed-kask` share that mtime.
- `HEAD == origin/main == 480ace3`; the working tree was clean at rebuild time.
- Running instances (zed-kask PID 437548; MCP children started 02:38:35) are the rebuilt artifacts.
- Fresh checks against the rebuilt tree: `cargo check --workspace --tests` exit 0; targeted suites re-run green (hkask-ipc-wire 11, hkask-types 96+1, hkask-mcp-corpus 303, hkask-mcp-media 636, hkask-mcp-kata-kanban 97, hkask-inference 80).
- Live probe: `hkask-mcp-nostr-relay` over stdio answered `initialize` and `tools/list` (relay/query/log tools, correct schemas). The relay binds its loopback listener through the shared `hkask_mcp_server::loopback` path introduced by this audit.
- Full `cargo test --workspace` was started after the rebuild; result recorded in the session log. Rendered-UI behaviour of the panel refactor is verified only by compile + unit tests — no interactive GPUI pass was run.

## Limitations

- Audit began on a dirty tree (another session's in-flight edits); those
  files were excluded from every commit by pathspec. Two foreign edits
  appeared mid-audit (`hkask-bridge-ontology/src/term_resolution.rs`, later
  committed by the other session as `21927b6`; initially `derived.rs`);
  neither was touched or reverted by this work.
- The baseline green build was against a contaminated tree; errors would
  have been visible but none attributed.
- Reference-model anchors: GPUI panels are unanchored (no pinned model in
  zk-ref-open — operator ruling carried as "D-seams are the working
  reference"); scaffold consolidation rests on repo-internal convention,
  not an external reference. Corpus clippy/CI parity not verified.
- `nostr_panel` carries ~15.5k LOC and remains the least-audited panel
  (route-level, not function-level).
