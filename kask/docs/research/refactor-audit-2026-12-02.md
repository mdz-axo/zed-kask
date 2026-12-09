---
title: "Refactor-architecture audit — remediation record (2026-12-02)"
audience: [architects, developers, agents]
last_updated: 2026-12-05
version: "1.1.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [trust, lifecycle]
---

# Refactor-architecture audit — remediation record (2026-12-02)

**2026-12-03 consolidation:** the separate four-component MCP/panel refactor
record (`refactor-architecture-2026-12-02-four-components.md`) is folded into
this document as an appendix; its content is preserved verbatim and the
standalone file is removed.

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

## Appendix: four-component MCP/panel refactor (folded 2026-12-03)

Folded from `refactor-architecture-2026-12-02-four-components.md` (removed 2026-12-03); the run record is preserved verbatim below.

Primary method: `refactor-architecture` (explore → deepen → audit → strangle →
verify) with an embedded `mcp-tool-review` cross-cutting pass per server.
Scope: the scenarios, media, kata-kanban and nostr MCP server crates and the
GPUI panels that consume them. Out of scope: unrelated crates and upstream Zed
code outside the panels' D-seams. No backward-compatibility requirement; every
breaking change landed with its consumers in the same slice.

## Component map (verified paths)

| Component | Server crate(s) | Panel / widget paths | Wire contract | Tools (source = live) |
|---|---|---|---|---|
| scenarios | `kask/mcp-servers/hkask-mcp-scenarios` | `crates/scenarios_panel`, `crates/hkask-graph-widget`, `crates/hkask-scenarios-widget` | `kask/crates/hkask-ipc-wire/src/scenarios_wire.rs` | 29 |
| media | `kask/mcp-servers/hkask-mcp-media` | `crates/media_panel`, `crates/hkask-media-widget`, `crates/hkask-viz-core` | `kask/crates/hkask-media/src/wire.rs` | 91 |
| kata-kanban | `kask/mcp-servers/hkask-mcp-kata-kanban` | `crates/kanban_panel`, `crates/hkask-kanban-widget` | `kask/crates/hkask-kata-kanban/src/wire.rs` | 28 |
| nostr | `kask/mcp-servers/hkask-mcp-nostr-client`, `kask/mcp-servers/hkask-mcp-nostr-relay`, `kask/mcp-servers/hkask-mcp-nostr-blossom` | `crates/nostr_panel` | `kask/crates/hkask-ipc-wire/src/nostr_wire.rs` | 26 + 4 + 3 = 33 |

Supporting domain crates: `kask/crates/hkask-kata-kanban`,
`kask/crates/hkask-media`, `kask/crates/hkask-nostr-core`,
`kask/crates/hkask-nostr-signer`, `kask/crates/hkask-kanban-nostr`,
`kask/crates/hkask-ipc-wire`, `crates/hkask-tool-invoker`,
`crates/hkask-panel-ui`.

Tool inventories were extracted from `#[tool]` declarations and compared to
isolated `tools/list` captures of the built binaries: source names == live
names for every server (29/29, 91/91, 28/28, 33/33). MTR-1 reconciliations are
in the per-server artifacts; `source_live_match` is true for all four.

## Reference-model alignment

### scenarios — named and followed, with two exceptions

Named models: Schwartz, *The Art of the Long View* (1991); Chermack,
*Scenario Planning in Organizations* (2011); the MAIA event-based template;
Tetlock superforecasting. The 12-primitive design model is
`kask/docs/reference/mcp-servers/scenarios.md:98-120`.

Followed in code (evidence):

- FramingDocument — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/math.rs:342`
  (`structure_framing_document`), persisted at
  `kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:1062`.
  Its input is the typed `FramingAnswers` object
  (`kask/mcp-servers/hkask-mcp-scenarios/src/requests.rs:109`), not JSON
  text; the panel sends an object (`crates/scenarios_panel/src/scenarios_panel.rs:674`).
- BinomialEvent — `kask/mcp-servers/hkask-mcp-scenarios/src/types.rs:220-259`
  (`ScenarioEvent`).
- DependencyEdge — `kask/mcp-servers/hkask-mcp-scenarios/src/types.rs:779-790`
  (conditional-table length `2^|parents|`).
- EventTree — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/math.rs:153,188`
  (joint probability).
- Perspective + Synthesis — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:490,506`
  (equal weights, disagreement).
- ForecastRecord + journal — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/store.rs:1-2`
  (append-only journal + snapshot).
- CalibrationObservation — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/assess.rs:579`;
  Wilson intervals at
  `kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:2043-2044`.
- ScenarioProject — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/project.rs:21`.
- MarketBridge — `kask/mcp-servers/hkask-mcp-scenarios/src/superforecast/bridge.rs:135-170`.
- CertaintyTier — now read from the tree marginal in all three read models
  (`kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs:382,606,1397`),
  matching `hkask_forecast::certainty_tier` and the graph widget.

Exceptions / open rulings:

- ImpactMapping is **labeled but not followed as documented**: the design row
  promises per-node DCF deltas over `2^N` paths
  (`kask/docs/reference/mcp-servers/scenarios.md:118`), while the live surface
  carries only `impact_mappings_ref`
  (`kask/mcp-servers/hkask-mcp-scenarios/src/equity_forecast.rs:114`) and
  caller-supplied branch returns. Operator ruling requested (SC-06).
- Narrative/Implications/Indicators is a skill-layer contract; the server also
  stores `EarlyWarningIndicator` rows, but `scenario_assess` does not consume
  them. Boundary recorded, not changed in this pass.

`zk-ref-open` lookup: query "scenario planning reference model Schwartz
Chermack MAIA Tetlock" → `corpus:zk-ref-open::fine:utf8-636865726d61636b2d323031312d636172726965722d77696b6970656469612e68746d6c:96/:97/:93/:4/:114`
(Chermack 2011). `onto_anchor("scenario planning")` → derived
(`scenario_planning`, Schwartz 1991 + Chermack 2011).

### media — named and followed, with the output claim narrowed

Named models: MovieLabs OMC 2.8; the Reduct.video transcript-linked-media
discipline (operator ruling 2026-09-25); the Reduct v3 API reference (cloud
write surface removed 2026-10-22); the crate README's ratified contracts
(`kask/docs/reference/mcp-servers/media.md:780-840`).

Followed in code (evidence):

- OMC mapping is total over the registered surface:
  `kask/crates/hkask-media/src/omc.rs:95-100`, pinned by
  `kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:73-84`.
- OMC reaches output only on media-publishing paths:
  `kask/crates/hkask-media/src/media_block.rs:91-110`
  (`enrich_with_omc_and_provenance`), called from
  `kask/mcp-servers/hkask-mcp-media/src/assets.rs:649`,
  `kask/mcp-servers/hkask-mcp-media/src/tools/jobs.rs:405` and
  `kask/mcp-servers/hkask-mcp-media/src/tools/gallery.rs:1775`. The reference
  now states this distinction instead of claiming every response embeds an
  ontology field (`kask/docs/reference/mcp-servers/media.md:654`).
- Reduct transcript-linked discipline: 22 `educt_*` tools; source words are
  immutable and corrections/realignments are derived layers
  (`kask/docs/reference/mcp-servers/media.md:388,599-605`).

`zk-ref-open` lookup: query "MovieLabs OMC ontology media curation Reduct
transcript" → `corpus:zk-ref-open::fine:utf8-6f6d632d6f6d632e74746c:836/:840/:835`
(OMC) and `corpus:zk-ref-open::fine:utf8-7265647563742d6f6d632d7472616e7363726970742d70726f76656e616e63652e6d64:2/:7`
(Reduct/OMC/transcript provenance). `onto_anchor("media curation")` →
**coarse_anchor** (`core:5w1h_core`); operator ruling requested, no private
definition assigned.

### kata-kanban — named and followed

Named models: the Wekan/Planka/Kan/Kanboard assessment R1–R8
(`kask/docs/research/kanban-board-reference-models.md`); Toyota Kata (Rother
2010); `GOAL_INTERFACE.md` and `kask/docs/research/goal-reference-models.md`;
Anderson (2010) WIP limits; the PKO procedure mapping
(`kask/mcp-servers/hkask-mcp-kata-kanban/src/ontology.rs`).

Followed in code (evidence):

- R1/R6 board identity — `validate_board_name` trims, rejects empty and caps
  at 128 (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:256`);
  `board_rename` uses the same validator and an atomic stable-key update
  (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:640`),
  exposed as `kanban_board_update` and the panel rename form.
- Goal family — MCP exposes create/judge/get/list; closure and correction are
  native agent tools (`crates/agent/src/tools/goal_tools.rs:112-156`), matching
  `GOAL_INTERFACE.md`.
- Kata — `kanban_task_kata_prompt` generates coaching/improvement/practice
  stages from the skill's method; the recorded `kata_state` is read back by
  every prompt (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/kata.rs`).
- WIP limits — `ColumnDef::with_wip_limit` and the `claim_next` admission path
  (`kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1091`).
- `kanban_task_spawn` has no published-model anchor by design; its old D33
  locator is retired and D97 is the surviving surface.

`zk-ref-open` lookup: query "kanban board reference model Wekan Planka
Kanboard Toyota Kata" → `corpus:zk-ref-open::fine:utf8-6b616e62616e2d626f6172642d7265666572656e63652d6d6f64656c732e6d64:0/:19/:3/:23/:1`.
`onto_anchor("kanban")` → derived (Ohno 1988; Anderson 2010).

### nostr — named and followed, with three open contract findings

Named models: the Nostr Implementation Possibilities (NIP-01, 02, 09, 10, 19,
22, 23, 25, 34, 49, 57, 61, 65) and Blossom BUD-01/02/06/11, held in
`zk-ref-open`; D-seams D105/D106/D108/D109.

Followed in code (evidence):

- Read verification — `kask/mcp-servers/hkask-mcp-nostr-client/src/read.rs:530-539`
  drops events failing `event.verify()`.
- NIP-19 — `kask/mcp-servers/hkask-mcp-nostr-client/src/identifiers.rs:74-146`
  decodes bech32 identifiers and refuses secret keys.
- NIP-57 — `kask/mcp-servers/hkask-mcp-nostr-client/src/zaps.rs:279-281`
  verifies BOLT11 `description_hash` and `amount_msat`.
- NIP-34 — one `GitPublishContext` now resolves visibility, session, config
  and target relays for all four git tools
  (`kask/mcp-servers/hkask-mcp-nostr-client/src/server/publish.rs:25-28`,
  call sites at 1532/1581/1639/1727).

Open contract findings (deferred, not silently changed): NS-04 publish
pipeline bypass, NS-05 NIP-02 relay-hint/petname flattening, NS-06 NIP-09
ownership claim, NS-09 repeated `sign_nostr_*` IPC methods.

`zk-ref-open` lookup: query "Nostr Implementation Possibilities NIPs Blossom
BUD protocol" → `corpus:zk-ref-open::fine:utf8-6e6f7374722d6e69702d34372e6d64:66/:0/:2`,
`corpus:zk-ref-open::fine:utf8-6e6f7374722d6e69702d31312e6d64:20`,
`corpus:zk-ref-open::fine:utf8-626c6f73736f6d2d6275642d31312e6d64:0`.
`onto_anchor("nostr")` → derived (NIP-01 and companion NIPs).

## mcp-tool-review artifacts

Per-server artifacts (tool registration citations, findings, measured probes,
MTR-1 reconciliation, citation receipts) live under
`~/Documents/zk-data/skills/mcp-tool-review/2026-12-02-{scenarios,media,kata-kanban,nostr}/`.

| Server | Tools | Deep-reviewed | Findings | Citation check |
|---|---|---|---|---|
| scenarios | 29 | 10 | 8 | 47/47 pass |
| media | 91 | 10 | 8 | 102/102 pass |
| kata-kanban | 28 | 6 | 7 | 38/38 pass |
| nostr (3 servers) | 33 | 11 | 9 | 48/48 pass |

This was a **declared cross-cutting axis-first pass** over every registered
tool (inventory, registration citation, schema capture, scoped dead-surface
grep) plus per-tool semantic review of the named subset. MTR-1
`review_complete` is therefore false by design; `source_live_match` is true.
Routing invariant is true for all four. MTR-2 is true for kata-kanban and
false for scenarios/media/nostr solely because utility status/log tools carry
the pending platform-observability anchor class — an operator decision, not a
silent gap.

Measured probes (isolated stdio, cleared env, temp data/runtime dirs, no
bridge): scenarios `scenario_status` ok and `scenario_quantify` returned child
marginal 0.82 with tier `proximate`; media `gallery_status` ok and
`job_submit` rejected bad params as `invalid_argument`; kata-kanban
`kanban_board_import` replayed the same `board_id` with `replayed=true`;
nostr `nostr_account` ok and `nostr_publish_git_issue` rejected bad
visibility as `invalid_argument`. Schema sizes captured: scenarios 67,022
bytes; media 95,289; kata-kanban 24,645; nostr-client 34,815; nostr-relay
3,825; nostr-blossom 1,454.

## Slices and commits

| Commit | Slice | Files | Added | Deleted |
|---|---|---|---|---|
| `5401567` | kata-kanban: private store, atomic NIP-100 import + idempotency, mermaid policy in domain, panel pin, docs | 15 | 297 | 137 |
| `14c675b` | scenarios: lock-order fix, marginal tiers, panel dispatch helper | 4 | 156 | 140 |
| `99a4083` | media: OMC/output provenance, educt count, clippy | 3 | 3 | 3 |
| `81e44a9` | nostr: GitPublishContext, honest test names, D106 correction, re-anchored citations | 6 | 131 | 189 |
| `712c4fc` | scenarios SC-05: typed `FramingAnswers`, panel sends an object, schema pin | 7 | 201 | 121 |
| `977b398` | scenarios SC-05: default/tolerance boundary tests | 1 | 54 | 0 |
| `68cd008` | scenarios SC-04/07/08: score stored declaration, equity change counter, shared forecast projection | 5 | 105 | 120 |
| `ca78c4d` | kata-kanban KK-06: production-shaped test topology | 1 | 10 | 8 |
| `7975938` | scenarios SC-04: skill/template/reference consumers of the score contract | 4 | 8 | 8 |
| total | | 42 | 965 | 726 |

Report-only commits are excluded from the slice totals.

## Breaking changes and consumer updates

- `KanbanService.store`: `pub` → `pub(super)`. The two MCP adapter
  reach-throughs (mermaid policy patch, NIP-100 task patch) were replaced by
  `board_import` reading the parsed policy and the new atomic
  `board_import_cards`; no other consumers existed.
- `ParsedBoard` gained `done_requires_verification`; its only construction
  site (`mermaid.rs`) and the server import path were updated together.
- `BoardImportNip100Request` gained `idempotency_key`; test literals updated.
  `kanban_board_import_nip100` now builds board + cards + indexes + mode +
  mirror link in one atomic batch and replays the first board for a reused
  key.
- `kanban_board_import` persists the effective Done-gate policy in the same
  batch; the adapter's private header inject/parse helpers were deleted.
- `scenario_frame_document.answers` changed from `AnyJsonValue` JSON text to
  the typed `FramingAnswers` object (SC-05). The panel no longer
  double-encodes; the manual JSON-blob parser is deleted. Defaults and the
  custom closed-vocabulary refusals are preserved, and a non-object answers
  value is refused at the typed boundary with the named JSON-object error.
  Malformed field types (non-string scalars, non-array lists, non-object
  stakeholders) are now refused structurally instead of silently defaulted;
  unknown answer keys remain ignored.
- `scenario_score` (SC-04) takes `forecast_id + outcomes`; `events` and
  `resolver` are removed from the request. The stored declaration is
  authoritative, and the panel sends only the outcome. The
  superforecasting and scenario-planning skills, the superforecasting
  README, and the MCP server reference were updated in the same slice.
  The change counter now includes the equity forecast store (SC-07), and
  `scenario_forecast_list` / `scenario_project_get` share one forecast
  projection (SC-08).
- `test_support::make_server()` (KK-06) now uses the production-shaped
  shared-driver topology; the separate-driver constructor remains for
  isolation tests.
- `scenario_status` lock behavior and dependent-event `certainty_tier` values
  changed (correctness fixes); no request/response shape changed.
- `scenarios_panel` internal dispatch consolidated into `dispatch_mutation`;
  no tool names or arguments changed.
- `GitPublishContext` replaced four copied NIP-34 setup blocks; no tool
  schemas changed.
- Test names `the_only_publishing_verb_is_nostr_publish_note` and
  `the_only_advertised_publishing_tool_is_nostr_publish_note` renamed to
  `only_ruled_writing_tools_are_registered` / `..._are_advertised`.
- Reference docs: kata-kanban tool count 26 → 28; media educt count 16 → 22;
  D106 surface correction appended; shifted citations re-anchored in
  `nostr-client.md` and `kanban-board-reference-models.md`.

## Verification

Preflight baseline (before edits): `cargo check --tests` for the ten
server/panel crates passed; server and panel test suites passed; clippy had
two pre-existing `redundant_clone` errors (kata-kanban test fixture,
media `tools/jobs.rs` test fixture) and one `sort_by` warning. All three were
fixed in-slice.

Post-slice (all affected crates plus supporting domain/widget crates):

- `cargo check --tests`: exit 0.
- `cargo test`: all suites pass (media 474 + 2 ignored; scenarios 61; kata
  server 36; nostr client 17; relay 43; panels 42/142/71/10; domain and
  widget suites green).
- `cargo clippy --all-targets`: no errors and no warnings in touched crates;
  the only warning is the pre-existing `crates/agent/src/tools/spawn_agent_tool.rs`
  large-Err warning outside scope.
- SC-05 follow-up: `cargo test -p hkask-mcp-scenarios -p scenarios_panel`
  green (63 tool-behavior + 21 review-pin + 2 schema + 10 panel tests);
  isolated live probe accepted object answers with the documented defaults
  and refused string answers with the named JSON-object error; the
  tools/list schema now carries `$ref: #/$defs/FramingAnswers`.
- SC-04/07/08 follow-up: `cargo test -p hkask-mcp-scenarios
  -p scenarios_panel` green (64 tool-behavior + 21 review-pin + 2 schema +
  10 panel tests); the score tests now construct `forecast_id + outcomes`
  only, and a new test pins that an equity-forecast mutation advances the
  polled change counter. Isolated live probe: the tools/list schema
  requires only `forecast_id`/`outcomes`, and a score call in that shape
  reached the cutoff check (early outcome refused), proving the
  stored-declaration path.
- KK-06 follow-up: `cargo test -p hkask-mcp-kata-kanban -p hkask-kata-kanban
  -p kanban_panel` green with `make_server()` on the shared-driver
  topology.
- `diagnostics`: clean for every touched source file.
- `check-docs-citations.sh`: 1583 resolved, 0 rotted.
- `check-code-docs-citations.sh`: 142 resolved, 0 rotted.
- `check-rustfmt.sh`: clean.
- `check-mcp-registration.sh`: 11 servers, 0 failed.
- `ontology_literal_guard`: 4 passed.
- `check-docs-citation-drift.sh`: the citations this refactor shifted were
  re-anchored, dropping the gate from 27 failures to 8. The remaining
  failures are all in `kask/docs/loop-register.md` /
  `kask/docs/reference/lisp-eval-dialect.md` citing `hkask-mcp-corpus`;
  a concurrent session's corpus edits later raised the count to 10, still
  entirely corpus-side and outside this scope.
- `check-mcp-readme-counts.sh`: fails only on the curator server (16 vs 18),
  outside this scope; the four reviewed servers' counts reconcile.

Stale-call-site sweep (identifier-aware, repository-wide, excluding `target/`):

| Identifier | Hits | Disposition |
|---|---|---|
| `inject_mermaid_done_gate_header` | 0 | removed |
| `parse_mermaid_done_gate_header` | 0 | removed |
| `the_only_publishing_verb_is_nostr_publish_note` | 2 | historical docs only (`DIVERGENCE.md`, `kask/docs/research/d-seam-audit.md`) |
| `the_only_advertised_publishing_tool_is_nostr_publish_note` | 1 | historical doc only (`DIVERGENCE.md` D108) |
| `service.store` reach-through in kata-kanban server | 0 | removed |
| `GitPublishContext::resolve` | 4 | the four NIP-34 handlers |

## Deferred / operator-ruling queue (filed as cards)

Ongoing Work board:

- `91a51248-8dcd-406b-84ca-0f29c548a0c8` — scenarios SC-04/07/08,
  fixed in `68cd008` (SC-05 fixed in `712c4fc`); card closed.
- `bfa83482-88f8-4c61-b6be-080a29b736d0` — media MF-03/04/06/07/08.
- `1382fcb6-1588-4b3d-8ee4-b861c8e2b4bb` — kata-kanban KK-06 test
  topology, fixed in `ca78c4d`; card closed.
- `d3d3dde0-19dc-47ae-b429-377167d41915` — nostr NS-04/05/06/09.

Open Questions board:

- `65c824c4-a1e5-439e-9488-8cf76a9f54cf` — media curation coarse anchor.
- `10278932-d61d-44ad-84db-467653253ae2` — utility status/log anchor class.
- `748c0773-9a99-4cee-b68c-1124860c597b` — ImpactMapping +
  scenario_score contract.
- `a59c6002-7fef-47e1-aac1-fc89cc5548cb` — delete
  `record_and_transcribe` / `gallery_lineage`.

## Limitations

- The mcp-tool-review pass is cross-cutting plus a deep subset, not a
  181-tool semantic review; `review_complete` is false by design.
- Billed tokens and latency are unmeasured: the stdio harness exposes no
  usage/timing metadata. No efficiency number is asserted without a measured
  instrument.
- Other-session working-tree changes (`.agents/skills/security-audit/`,
  `kask/registry/templates/security-audit/`, `kask/crates/hkask-inference/`,
  `kask/mcp-servers/hkask-mcp-corpus/`, `kask/docs/reference/skills/README.md`)
  were present during the run and were excluded from every commit by
  pathspec; they are not part of this work.
- Rendered GPUI behavior was verified by compile + unit tests, not an
  interactive pass.

## Post-rebuild verification (2026-12-03)

- Source: clean tree at `8f64732`; all four-component commits are ancestors
  of HEAD. The separate report file was folded into this appendix by the
  2026-12-03 docs consolidation (`11ffb8b`).
- Running processes execute the installed binaries: `sha256sum
  /proc/<pid>/exe` matches `~/.local/bin/` for kata-kanban (pid 15764),
  scenarios (15824), media (15853), and nostr-client (15933).
- Fresh tests pass: scenarios 64 tool-behavior + 21 review-pin + 2 schema +
  10 panel; kata-kanban server/domain/panel suites; media and nostr suites
  were exercised by the concurrent refactor's own gates.
- Deployed probes (isolated stdio against `~/.local/bin`): scenarios
  `scenario_frame_document` returns the typed `$ref` schema and persists
  object answers with the documented defaults; `scenario_score` requires
  only `forecast_id`/`outcomes`; kata-kanban `kanban_board_import` replays
  the same `board_id` with `replayed=true`; media `gallery_status` ok;
  nostr `nostr_account` ok.
- The media surface is now 81 tools (was 91 at review time): the concurrent
  refactor retired `layers_search` and `layers_render_edl` among others.
  `record_and_transcribe` and `gallery_lineage` remain present.
- Citation oracles on the current tree: scenarios 47/47 and kata-kanban
  38/38 still pass. Media (91/102) and nostr (45/48) citations are stale
  because the concurrent refactors moved or removed the cited code; those
  artifacts need a refresh, not silent re-anchoring.
- Docs gates pass: `check-docs-citations.sh`,
  `check-code-docs-citations.sh`, `check-rustfmt.sh`,
  `check-mcp-registration.sh`.
- Recommendation: close the four-component refactor thread. Re-scope the
  media and nostr follow-up cards against the current tree, and narrow the
  ImpactMapping/score-contract ruling card to ImpactMapping alone — the
  score contract was resolved by SC-04 (`68cd008`).
## Appendix: Refactor-architecture follow-up (2026-12-03)

Folded from the 2026-12-03 refactor-architecture follow-up during the 2026-12-04 doc-update pass; content preserved verbatim.

# Refactor-architecture follow-up — kask core crates (2026-12-03)

Second pass over the `kask/crates/` core library crates and the MCP tool
surface, after the 2026-12-02 audit/remediation recorded in
[`refactor-audit-2026-12-02.md`](refactor-audit-2026-12-02.md). Baseline:
clean tree at `dd962ea`. Executed changes are commit `da42344`; this record
and the next-steps list are committed separately.

## Scope and anchors

- 24 in-scope crates (25 `kask/crates/` members minus
  `hkask-mcp-test-support`; `dme-harness` and `kask_bridge` included by
  directory membership). Root `crates/hkask-*` integration crates were out
  of scope.
- Reference-model inventory: 24 anchored, 0 internal-spec-only,
  0 unanchored. The 7 formerly internal-spec-only crates now cite their
  external models in their crate roots; the `anchor-crates-2026-12-03`
  revision added NIP-34, Kanbanstr NIP-100, and the Weight-Space
  Programming commentary to `zk-ref-open` (run `78e1e4ee…`, 291,460
  passages). `onto_anchor` receipts: `refactoring` →
  `software_refactoring`; `deep module` → `deep_module` (both derived,
  Fowler 2018 / Ousterhout 2018).
- `patterns` refused all three top candidates: static code structure is not
  a dynamical regime. `logic` LOG-1 passed; D/P routing sent schema/count/
  reachability checks to deterministic tools and redundancy judgments to
  P. `falsifiability` on the `curator_consult` redundancy claim returned
  `untested_remainder` (the missing test is external-client usage).

## Executed (commit `da42344`)

| ID | Change |
|---|---|
| C1 | Deleted `hkask-mcp` dead surface: `ToolInfo`, `McpRuntime::get_tool_info`, `McpTool.server_id`; `health_failure_count` became a `test-fixture` seam so the crash-loop breaker test keeps its assertion path. Scoping tests now read the public `registered_servers()` snapshot. |
| C2 | `ledger_error_kind` uses the typed `InvocationFailed.kind` when present; untyped rmcp deserialization and transport errors keep the historical display classification. |
| C3 | `recall_outcome` is the one recall/fallback path for `curator_semantic_search` and `curator_consult`; both envelopes and degradation counts are unchanged. |
| C4 | `require_sign_grant` / `require_payload` collapse the 13 Nostr `admit_*` prologues; per-kind validation and the compiler-exhaustive dispatch match are untouched. |

Docs whose cited lines moved were re-anchored in the same commit.

## Validation evidence

- `cargo check -p hkask-mcp -p hkask-mcp-curator -p kask_bridge --all-targets`: clean.
- `cargo check -p zed --all-targets`: clean (reverse-dependency proof for
  the `McpTool` field removal).
- `cargo test -p hkask-mcp --lib`: 28 passed.
- `cargo test -p hkask-mcp --features test-fixture --test reconnect_integration -- --test-threads=1`: 18 passed.
- `cargo test -p hkask-mcp-curator`: 93 passed.
- `cargo test -p kask_bridge`: 355 passed.
- Scoped clippy on all three crates: clean (one pre-existing
  `result_large_err` warning in dependency crate `agent`, unrelated).
- Scoped rustfmt: clean.
- Docs gates: `check-docs-citations` 1578 resolved / 0 rotted;
  `check-docs-citation-anchors` 131 matched;
  `check-docs-citation-drift` 0 `@sym` mismatches (469 shifted-region
  warnings, pre-existing audit-hash noise);
  `check-code-docs-citations` 142 resolved / 0 rotted.
- RA-2 `overall_status`: `pass` for C1, C2, C3 and C4.

## Tool-surface deletion (executed 2026-12-03, operator rulings 1 and 2a)

A 30-day `reg.tool` census (6,684 records, 6,552 on the current surface
after excluding retired servers) and a live `tools/list` capture of all 11
servers (252 advertised tools) preceded the ruling. 86 of 252 tools had
zero calls in the window; the removal list was narrowed to what had no
runtime or skill callers.

- **Corpus:** deleted `corpus_cache`, `corpus_cache_work`,
  `corpus_dedup_chunks`, and `corpus_consolidate_chunks`; removed the
  gather module, the consolidation service, the clustering/dedup helpers,
  and their tests. The server is 20 tools.
- **Media:** deleted 10 of the 13 `layers_*` tools, keeping the three the
  media panel calls at runtime (`layers_store`, `layers_transcript`,
  `layers_render_redactions`). The deleted passes' templates, the
  track-stitcher module, the scene-detection/keyframe-range helpers, and
  their tests were removed. The server is 81 tools.
- **Settings:** `tagging_model` / `HKASK_MEDIA_TAGGING_MODEL` and
  `DEFAULT_MEDIA_TAGGING_MODEL` were removed with the grounded tagging
  pass, their only production consumer; the sound-annotation setting stays
  (the speaker pass's audio source still uses it).
- Fleet total is 239 tools. C5 (corpus cache writer) and C6 (media EDL
  plan normalization) are moot: their target tools were deleted.

`curator_consult` was kept: 13 calls in the window and designed callers in
`create-skill` and `story-craft`; its internal recall path was already
shared in C3. `forecast_list` / `scenario_forecast_list` and `job_submit`
remain distinct surfaces.

The success-envelope cost was measured: the body is nested once, and the
`duration_ms` + `usage` wrapper adds a constant 41 bytes (15-byte, 698-byte
and 550,016-byte bodies). No envelope refactor is warranted; the earlier
double-serialization framing was wrong.

## Remaining queue (not executed)

1. **Anchor ingestion (executed 2026-12-03):** the 7 internal-spec-only
   crates now cite external models held in `zk-ref-open`; NIP-34 (public
   domain) and Kanbanstr NIP-100 (MIT, from `vivganes/kanbanstr` — not the
   closed NIPs-repo PR #852) were ingested, plus operator-owned
   Weight-Space Programming commentary. Release upload is deferred; the
   bundle is installed locally and recall-verified.
2. **Adoption watch:** the deleted tools stay deleted — their entry
   points, exclusive pass machinery, and tests are removed from code, not
   feature-flagged. A follow-up pass removed the residual layer-pass
   execution core, the unified-search recording query, and the stale
   `cluster` module name. If a future corpus pipeline needs
   cache/dedup/consolidate stages, reintroduce them as a deliberate
   design, not a compatibility shim.

No further refactor round starts without a new operator instruction.