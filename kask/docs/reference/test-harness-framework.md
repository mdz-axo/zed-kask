---
title: "Shared Test-Harness Framework and Compositional Test Approach"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-18
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [composition, trust]
---

# Shared Test-Harness Framework and Compositional Test Approach

This is the durable reference for the shared test-harness work: the
implemented framework, its composition rules, the scope/divergence coverage
matrix, the pattern-provenance register, the architecture decision, the PDCA
records, and the validation evidence. It extends — does not replace —
`testing-protocol.md` and the MCP testing standard in
`kask/docs/reference/mcp-servers/README.md`.

The implementation was made in the shared working tree on
`ardia-gpui-migration`; other sessions' edits were present and were not
reverted, and the commit is scoped to this thread's paths. No efficacy claim
is made here: these are ordinary regression, contract, and smoke checks, not
an experiment. Any before/after statement below is a PDCA measurement of the
test surface, not causal evidence that a harness improves agent performance.

## 1. Implemented framework

### 1.1 The one shared shape

`kask/crates/hkask-mcp-test-support` is the canonical test-only harness. It
stays a dev-dependency so production builds never link it. Its public
surface composes the parts every MCP contract suite needs:

| Part | Provides | Deliberately does not do |
| --- | --- | --- |
| `invoke_tool!` | Drive one tool through `Parameters<T>` and parse its envelope | Error-path assertions |
| `parse_envelope` | Unwrap the `{"content": ...}` response shape | Interpret tool-specific meaning |
| `contract::Expectation` | Declare `Success { pointer }` or `Failure { kind, message_contains }` | Replace behavior-specific postconditions |
| `contract::check_tool_result` | Oracle for the direct `Result<String, McpToolError>` channel | Guess at other result channels |
| `contract::check_tool_output` | Oracle for raw `{"error", "kind"}` output strings | Treat an unknown future kind as success |
| `contract::assert_json_pointer` | Locate a success-body value with a contract-shaped panic | Assert the value's meaning |
| `contract::run_case` | Give a contract closure its typed server parameter | Execute assertions |
| `contract_tests!` | Generate one `#[tokio::test]` per declared case | Run cases in a loop that hides later failures |
| `schema::{assert_closed_schemas, assert_closed_schemas_at_every_level, enum_values}` | Closed-schema and closed-vocabulary pins, including `$ref`/`anyOf` navigation | Schema generation |
| `fixtures::NoopInferencePort` | A failing boundary double for inference-dependent paths | Silent success |

`crates/hkask-tool-invoker` adds a `test-support` feature (dev-only in this
change) with the GPUI-side complement:

| Part | Provides |
| --- | --- |
| `FakeToolInvoker::with_responses` | Ordered `Result<String, InvokeError>` replies |
| `FakeToolInvoker::with_tasks` | Caller-controlled GPUI tasks, including out-of-order settlement |
| `FakeToolInvoker::with_responder` | A repeated or call-dependent reply, with recorded calls |
| `RecordedCall` / `calls()` | A snapshot of `(server, tool, args)` for assertions |
| `install()` | `ScopedToolInvoker` RAII isolation and restoration |
| `install_task_queue` | Caller-settled task queue plus the RAII invoker guard, shared by panel tests |
| `InvokeExpectation` / `check_invoke_result` | The `InvokeError` channel oracle, distinguishing `Failed { kind: Some(_) }` from transport failures and `kind: None` |

The two harness modules stay in their respective dependency worlds:
`hkask-mcp-test-support` never depends on GPUI, and the panel fake never
depends on the MCP server runtime. This is deliberate: a harness must not
force unlike surfaces into one abstraction.

### 1.2 Three result channels, three oracles

The independent design review's first finding was that a single
`Expectation::Failure` cannot cover the tree's three error shapes. The
implemented contract keeps them separate:

1. **Direct tool methods** return `Result<String, McpToolError>`.
   `check_tool_result` reads `McpToolError.kind`.
2. **Panel dispatch** returns `Result<String, InvokeError>`.
   `check_invoke_result` reads `InvokeError::Failed { kind, .. }` and rejects
   `kind: None` when a typed tool kind is expected.
3. **Raw output strings** may be the serialized
   `{"error": ..., "kind": ...}` envelope. `check_tool_output` uses
   `hkask_types::tool_response::parse_tool_error`; an unknown kind is
   reported as an *unrecognized error envelope*, never as success. The
   corpus document test exercises this oracle against a real
   `McpToolError::to_json_string()` payload, while panel tests exercise the
   same envelope after `ToolInvoker` returns it as `Ok(String)`.

Conflating these channels is the main false-confidence risk the harness
exists to prevent.

### 1.3 Composition rules

1. **One case, one test.** `contract_tests!` expands each declared case to
   its own `#[tokio::test]`. A failure cannot suppress the rest of the
   table, and nextest still provides process-per-test isolation.
2. **Assertions stay with the test.** A `Success` expectation checks only
   that a named pointer exists; the test still asserts domain meaning. A
   `Failure` expectation checks kind and an optional message needle; the test
   still asserts any postcondition (for example, "no board was created").
3. **Postconditions use the oracle directly.** `check_tool_result` returns
   the unwrapped success body; `check_invoke_result` returns a clone of the
   located value. Stateful cases call them directly rather than being forced
   through the macro.
4. **Fixtures are real where the contract is real.** MCP tests use the
   server's public `Parameters<T>` methods over in-memory SQLCipher stores;
   reopen/transport obligations use file-backed stores or real child
   processes (`hkask-mcp/tests/reconnect_integration.rs`). GPUI tests use
   `TestAppContext` and real entity state; only the tool-dispatch boundary is
   faked.
5. **Isolation is explicit.** `ScopedToolInvoker` serializes and restores
   process-global invoker state; the invoker crate's test-only serial mutex
   also covers reads made after a guard drops. `FakeToolInvoker` never
   sleeps: tests settle queued tasks or responses at the exact point they
   need. Temporary directories are held for the whole call (the git-nostr
   contract cases bind the `TempDir` inside the async block).
6. **Failure output names the contract.** Every oracle panic includes the
   case, tool, expected channel/kind, and actual outcome. Queue exhaustion
   names the unscripted tool.
7. **No uniform DSL across surfaces.** MCP tools, panel actions, and pure
   state transitions are tested at their own seams. A shared helper is
   adopted only when it removes measured duplication or enforces an
   invariant.
8. **No live network by default.** Web research in this change was evidence
   gathering, not test execution. Tests use local fakes/transports and
   in-memory stores.

### 1.4 Where unit, integration, contract, and end-to-end checks belong

| Layer | Home in this tree | Why | Cannot establish |
| --- | --- | --- | --- |
| Unit / example | `#[cfg(test)]` modules beside pure code (`model.rs`, `schema.rs`, `request_generation.rs`) | Fast, local, independent expected values | Unseen inputs or wiring |
| Property | `proptest` dev-dependencies where an invariant has a domain (workspace pin) | Generated counterexamples and shrinking | Exhaustiveness |
| Proof | Kani harnesses only for allocation-free pure cores; Lean for finite models | Machine-checked bounded properties | Behavior outside assumptions |
| Contract | `tests/tool_behavior.rs` through `Parameters<T>`; IPC wire round-trips; panel action/state seams | Catches public-surface wiring, error-kind, and serialization defects | Domain invariants |
| Integration | Real in-memory/file stores, real child processes, GPUI `TestAppContext` | Real collaborator behavior at a boundary | Production deployment conditions |
| End-to-end | Only the few paths whose obligation is a real process or UI composition (reconnect integration, zed check) | Highest-fidelity available in CI | Live operator use; external service behavior |

The pyramid is a budget rule, not a naming exercise: lower-level checks carry
edge cases, and a higher-level check exists only for the integration the lower
levels cannot prove.

### Pattern register

Migrated test families carry a `test-pattern:` comment pointing here.

| Label | Code pattern | Testing pattern | Published reference | `zk-ref-open` entity reference |
| --- | --- | --- | --- | --- |
| `mcp-contract-case` | Contract-case macro over a public tool seam | Typed success/failure oracle plus isolated case table | Ham Vocke, *The Practical Test Pyramid* (2018), Contract Tests; MCP spec 2025-06-18 §Tools | `corpus:zk-ref-open::fine:utf8-666f776c65722d746573742d707972616d69642e6d64:1`; `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:34` |
| `postcondition-oracle` | Direct oracle call returning success content for caller assertions | Behavior-specific postconditions after an error-kind assertion; the oracle shape is local design inference over pyramid layering and characterization tests | Ham Vocke, *The Practical Test Pyramid* (2018), layering; Michael Feathers, *Working Effectively with Legacy Code* (2004), characterization tests | `corpus:zk-ref-open::fine:utf8-666f776c65722d746573742d707972616d69642e6d64:1`; `corpus:zk-ref-open::fine:utf8-646572697665642d72656769737472792d7265666572656e63652d6d6f64656c732e6d64:42` |
| `gpui-fake-invoker` | Recorded fake with queued results/tasks/responder | Deterministic panel state/action testing through `TestAppContext` | GPUI `#[gpui::test]` docs (docs.rs gpui 0.3.0); Ardia tree `crates/gpui` is authoritative for this fork | `unanchored_in_zk_ref_open` — see §8.1 |
| `cross-seam-contract` | Real tool adapter preserving typed error kind | Integration test across the `ToolInvoker` seam | MCP spec 2025-06-18 §Tools (tool execution errors); D8/D3 contract in `DIVERGENCE.md` | `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:34` |
| `shared-fixture` | `tests/common.rs` shared module | Share real setup while honoring the repo no-`mod.rs` gate (accepting a zero-test helper binary) | Klabnik & Nichols, *The Rust Programming Language*, ch. 11.3 (integration-test submodules) | `corpus:zk-ref-open::fine:utf8-727573742d626f6f6b2e68746d6c:2834` |

Ontology anchors are a separate evidence axis from corpus references. The
load-bearing anchors resolved through `onto_anchor` are:

| Term | Anchor | Status |
| --- | --- | --- |
| test harness | `derived:test_harness` | resolved |
| test oracle | `derived:test_oracle` | resolved |
| deep module | `derived:deep_module` | resolved |
| unit test | `derived:unit_testing` | resolved |
| falsifiability | `derived:falsifiability` | resolved |
| improvement kata | `derived:improvement_kata` | resolved |
| contract test | unmatched; no ontology concept | operator ruling requested |
| integration test | unmatched; no ontology concept | operator ruling requested |
| test fixture | unmatched; no ontology concept | operator ruling requested |

No private definition or no-match concept is assigned to the three unmatched terms. This document
uses their published senses (Vocke's contract-test guidance; the Rust book's
integration-test organization; a fixture as test setup/state) only as
citations, not as a replacement ontology.

## 2. Coverage matrix

Counts in the `Markers` columns are the 2026-12-18 tree census of
`#[test]`, `#[gpui::test]`, and `#[tokio::test]`, including configured forms
such as `#[tokio::test(start_paused = true)]`; they are not the number of
executed cases (macro-generated and feature-gated tests differ). The
census is over the shared tree at the last update; a concurrent session can
move a row independently of this thread's commits. Commit-specific review
counts are recorded in §7.7.
"Covered" means the existing suite was executed by one of the commands in
§7; "excluded" means a test is not the right instrument, with the reason
named; "open" is an explicit gap.

### 2.1 kask crates

| Crate | Markers | Harness / test surface | Disposition |
|---|---:|---|---|
| `dme-harness` | 107 | DME gate suite and capture paths | Covered by full kask suite; not forced into MCP DSL |
| `hkask-bridge-ontology` | 133 | Anchor resolution, derived registry, term resolution | Covered; ontology evidence stays separate from corpus evidence |
| `hkask-condenser` | 61 | Compression units and round trips | Covered |
| `hkask-experimentation` | 84 | Store, reliability, read model | Covered |
| `hkask-forecast` | 52 | Forecast arithmetic and calibration | Covered |
| `hkask-git-nostr` | 21 | Verified reduction and NIP-34 types | Covered |
| `hkask-inference` | 92 | Provider/model routing, IPC client, media router | Covered |
| `hkask-ipc-wire` | 14 | Wire serialization and Nostr types | Covered |
| `hkask-kanban-nostr` | 8 | NIP-100 mapping | Covered |
| `hkask-kata-kanban` | 105 | Board domain and `test_support` fixtures | Covered |
| `hkask-keystore` | 29 | Keychain lane (nextest process-per-test) | Covered by canonical runner; parallel bare cargo test is unsupported |
| `hkask-lisp` | 111 | Sandboxed evaluator and DME gate | Covered; the declared-case test has an extended nextest timeout |
| `hkask-mcp` | 65 | Runtime dispatch, reconnect, shutdown | Covered, including real-process integration with `test-fixture` |
| `hkask-mcp-server` | 66 | Bootstrap, tool execution, validation, schema pins | Covered |
| `hkask-mcp-test-support` | 20 | Contract oracles, macro, schema pins, noop port | **Changed and covered**; negative controls in `contract.rs` and `schema.rs` |
| `hkask-media` | 109 | Wire/job contracts and media blocks | Covered |
| `hkask-memory` | 159 | Memory store and `test_support` fixtures | Covered |
| `hkask-nostr-core` | 25 | Event ids, verification, zaps | Covered |
| `hkask-nostr-signer` | 38 | NIP-49/key signing | Covered |
| `hkask-regulation` | 236 | Cybernetics loop, alert ledger, telemetry | Covered |
| `hkask-research-rubrics` | 4 | Research rubric fixtures | Covered |
| `hkask-rubric` | 16 | Rubric assessment | Covered |
| `hkask-steer-core` | 9 | Portable steer types | Covered |
| `hkask-storage` | 124 | SQLCipher, leases, vector migration | Covered under `sequential-db-tests` |
| `hkask-types` | 124 | Tool response, error, net guard, IPC types | Covered |
| `hkask-wallet-core` | 25 | Satoshis, spend intents, approval receipts | Covered |
| `hkask-won` | 78 | WoN conditions and settlement | Covered |
| `kask_bridge` | 479 | D8 bridge, MCP env/registration, memory, signing | **Changed and covered**: `RealKanbanInvoker` preserves `Some(error.kind)`; new cross-seam pin |
| `wa-read` | 12 | Read-only WhatsApp artifact reader | Covered |

### 2.2 Built-in MCP servers

| Server (tools) | Markers | Harness / coverage | Disposition |
|---|---:|---|---|
| `hkask-mcp-corpus` (20) | 344 | In-crate `Parameters` tests, `NoopInferencePort`, schema pins, retrieval/OCR fixtures | Covered; no macro migration because its suite is in-crate and already exercises the same seam |
| `hkask-mcp-curator` (18) | 202 | `contract_tests!` for typed rejection cases; memory/regulation behavior suites | **Changed and covered** |
| `hkask-mcp-experimentation` (10) | 53 | `contract_tests!` for stateless rejections; `check_tool_result` for stateful fitness records; full protocol | **Changed and covered** |
| `hkask-mcp-git-nostr` (24) | 33 | `tests/common.rs` fixture; `contract_tests!`; real-Git/object-store and loopback Nostr suites | **Changed and covered**, including the `TempDir` lifetime fix |
| `hkask-mcp-kata-kanban` (29) | 98 | `contract_tests!`; postcondition oracle for import/Done gates; idempotency, goal lifecycle, NIP-100 | **Changed and covered** |
| `hkask-mcp-media` (81) | 455 | In-crate tool-behavior tests, gallery/transcript/redaction suites, `NoopInferencePort` | Covered; specialized fakes remain local because the shared fake does not express their media-specific assertions |
| `hkask-mcp-nostr-blossom` (3) | 25 | Tool-behavior and loopback HTTP tests | Covered |
| `hkask-mcp-nostr-client` (31) | 132 | Read/publish/relay/local-relay suites | Covered |
| `hkask-mcp-nostr-relay` (6) | 85 | Tool-behavior, admission, relay integration | Covered |
| `hkask-mcp-research` (11) | 281 | Tool-behavior, research-run ledger, fixed-vector embedding fake | Covered |
| `hkask-mcp-scenarios` (28) | 131 | Tool-behavior, review pins, equity-forecast port | Covered |
| `hkask-mcp-wallet` (11) | 46 | Tool-behavior, WoN settlement, native approval | Covered |

Tool-surface counts and exact `TOOL_NAMES` are independently pinned by
`tool_surface_pin!`; `check-mcp-registration.sh` and
`check-mcp-servers.sh` passed (12 servers, 0 failures). The macro did not
move invocation into a helper: the literal `Parameters(` remains in every
migrated test file, so `check-mcp-tool-tests.sh` still sees the real seam.

### 2.3 Bridge, panels, and zed-side support crates

| Surface | Markers | Harness / test surface | Disposition |
|---|---:|---|---|
| `kask_bridge` | 479 | D8 bridge; `test_support::MockKeychain`; real kanban adapter | **Changed and covered** |
| `kanban_panel` | 48 | Pure state/action tests; `FakeToolInvoker::with_tasks`; shared task-queue helper | **Changed and covered** |
| `media_panel` | 154 | Viewer layout/transcript/redaction; specialized local fakes | Covered; no migration — its fakes encode media-specific argument assertions |
| `scenarios_panel` | 38 | Pure projection model; `FakeToolInvoker`; shared task-queue helper; stale-response tests; one case per top-level test | **Changed and covered** |
| `nostr_panel` | 109 | Event model, composer, relay, zap tests; local fakes | Covered |
| `composition_panel` | 39 | Pure parsers, malformed-input fuzz, source-path confinement | Covered |
| `hkask-panel-ui` | 3 | `PanelToggleButton`, request generation | Covered |
| `hkask-tool-invoker` | 16 | `test_support` fake and oracle, scoped global restoration, raw-error success controls | **Changed and covered** |
| `hkask-viz-core` | 9 | D18 block registry and fence dispatch | Covered |
| `hkask-media-widget` | 104 | Media block rendering and gallery behavior | Covered |
| `hkask-graph-widget` | 42 | Graph block/state rendering | Covered |
| `hkask-kanban-widget` | 61 | Kanban block rendering | Covered |
| `hkask-scenarios-widget` | 21 | Scenario block rendering | Covered |
| `hkask-steer` | 8 | GPUI steer lifecycle and prompt tests | Covered |
| `remote_server_download` | 4 | Version/download path | Covered |
| `ardia_browser` | 2 | Browser host adapter | Covered |
| `zed_ardia_host` | 0 | cdylib ABI host | Excluded from unit testing: the deliverable is the exported ABI/staging contract; `cargo check -p zed` covers compilation |

`kask_bridge::Recorder` in `src/gemba_walk_board.rs` is intentionally retained:
it is a board-specific adapter whose replies are `Value`s, not raw strings.
The generic fake can express it, but migration would be a separate slice; no
coverage was removed.

### 2.4 DIVERGENCE.md register

Evidence codes:

- **K** — passed in the final full kask run (`bash kask/scripts/test`).
- **Z1** — passed in the zed-side seam run of 4,127 tests (agent, agent_ui,
  language models, terminal, workspace, project, git_ui, markdown,
  buffer_diff, client, viz widgets, remote_server_download, and others).
- **Z2** — passed in the second zed-side run of 990 tests (zed, title_bar,
  settings_ui, eval_cli, provider protocol crates, prompt_store,
  agent_skills, feature_flags, zed_credentials_provider, fs,
  html_to_markdown, gpui_tokio, remote_connection, composition_panel,
  hkask-steer, and others).
- **P** — passed in the post-review panel run of 368 tests recorded in
  §7.7.
- **G** — passed in a static gate run in this session (`check-banned-crates.sh`,
  `check-zed-isolation.sh`, `check-hkask-no-zed-deps.sh`, `cargo check -p zed`,
  clippy/rustfmt, or the duplication ratchet).
- **U** — not executed in this session; the existing pin/check is named and
  remains an explicit open gap, not a pass.
- **R** — retired entry. No test is fabricated. The removal is covered by
  the named absence gate, `cargo check -p zed`, or the equivalent surviving
  pin; a retired number is never reused.

#### Live and removal-record entries (D1–D144)

| D | Surface (abbreviated) | Evidence |
|---|---|---|
| D1 | Skill execution | Z1 (`agent` prompt/tool tests); K (`hkask-lisp`, `kask_bridge`) |
| D2 | Curator agent | Z1 (`agent`, `agent_ui`); Z2 (`hkask-steer`); K |
| D3 | Governed MCP runtime | K (`hkask-mcp`, `kask_bridge`); Z2 (`zed`) |
| D5 | Keychain access | K (`hkask-keystore`, `kask_bridge`) |
| D6 | Thread → memory | Z1; K (`kask_bridge`, `hkask-memory`) |
| D7 | App identity | Z2 (`paths`, `cli`, `title_bar`, `zed`) |
| D8 | Bridge + adapters | K (`kask_bridge`); Z1; **new cross-seam kind pin** |
| D9 | Settings + credentials | K; Z1; Z2 |
| D14 | Streaming reveal interval | Z1 (`acp_thread`) |
| D16 | App menu rename/updater | Z2 (`zed`, `title_bar`); `cargo check -p zed` |
| D18 | Viz block renderer | Z1 (`markdown`, `agent_ui`); P (widgets); Z2 (`zed`) |
| D23 | Sibling host / worktree spawn | Z1; K (`kask_bridge`) |
| D25 | Truncation vs cancellation | Z1 (`agent`, `acp_thread`) |
| D26 | Tool-use warnings | Z1 (`agent`) |
| D28 | Artifact storage | K; Z1; Z2 |
| D29 | RunPod provider | Z1 (`language_models`, `open_ai`); K (`hkask-inference`) |
| D31 | wasmtime ResourceTable leak | U for the extension-host pin; `cargo check -p zed` passes |
| D32 | No-op settings write | Z1 (`settings`, `language_models`) |
| D35 | Media MCP / MediaRouter / OMC | K; P (`media_panel`); Z2 (`zed`) |
| D36 | Tool-call truncation classification | Z1 (`language_model_core`, `agent`, `open_router`) |
| D37 | Commit-message reasoning | Z1 (`git_ui`, `agent`) |
| D39 | PaymentRequired provider attribution | Z1 (`agent_ui`) |
| D41 | Directory-anchored config watch | Z1 (`settings`) |
| D42 | Uncapped reasoning | Z1 (`open_router`, `language_models`); Z2 (`anthropic`, `language_models_cloud`) |
| D43 | Turn-limit diagnostics / compaction | Z1; K (`kask_bridge`) |
| D44 | Full tool surface + `list_mcp_tools` | Z1 (`agent`) |
| D45 | Managed MCP settings UI | Z2 (`settings_ui`, `zed`); Z1 (`agent`) |
| D46 | Build profile / self-observing install | G (clippy, rustfmt, zed check); `check-build-profile.sh` run in final gate set |
| D51 | Managed MCP shutdown | K (`hkask-mcp`); Z2 (`zed`) |
| D52 | Dev-profile clippy | G (`./script/clippy`, `check-clippy.sh`) |
| D54 | `onto_anchor` | Z1 (`agent`); K (`hkask-bridge-ontology`) |
| D56 | Workspace-version readers | Z2 (`remote_server`, `eval_cli` build tests); U for `check-remote-server-version.sh` |
| D58 | Goal closure/assessment | K (`kask_bridge`, kata-kanban); Z1; Z2 |
| D59 | Feedback history | K; Z1; Z2 |
| D60 | Regulation namespace query | K (`hkask-storage`, curator) |
| D61 | Process-global test isolation | Z1 (`agent`); the new `ScopedToolInvoker` use follows the same RAII discipline |
| D63 | Telemetry coalescing | K (`hkask-regulation`) |
| D64 | Recent-first algedonic log | K |
| D65 | Algedonic emission/board retry | K |
| D67 | Double-lease caller location | G (`gpui` suite; its pin passed; the separate GPUI failure is the profiler test, not D67) |
| D68 | Calling actor captured at construction | Z1 (`agent`) |
| D69 | Provider pre-seeding | Z1; Z2 (`open_ai`) |
| D70 | Native command submission | Z1 (`agent_ui`) |
| D72 | Retired eval scenarios | Z1/Z2 (`agent`, `edit_prediction`); U for the `unit-eval` feature-specific command |
| D74 | Approved Lean check | Z1 (`agent`); no Lean proof is claimed by this change |
| D75 | Prospective expectation prompt | Z1 (`agent`) |
| D76 | Model discovery lifecycle | Z1 (`language_models`); Z2 (`open_ai`) |
| D77 | Repository agent instructions | Z2 (`prompt_store`); `.rules`/`AGENTS.md` unchanged |
| D78 | Failed multi-edit rollback | Z1 (`agent`) |
| D79 | Curator status separation | K; Z1; Z2 |
| D80 | Eval/remote feature pairing | Z2 (`eval_cli`, `remote_connection`); U for the exact combined clippy invocation |
| D81 | Wrong-root path warning | Z1 (`agent`) |
| D82 | Diff point clipping | Z1 (`buffer_diff`) |
| D83 | Truthful output caps | Z1; Z2 (`anthropic`, `open_ai`, `language_models_cloud`) |
| D86 | Experimentation MCP | K (`hkask-mcp-experimentation`, `kask_bridge`, `hkask-experimentation`) |
| D87 | Experimentation health source | K; Z2 (`zed`) |
| D89 | Hang-incident record | Z2 (`hang_telemetry`, `zed`) |
| D90 | Collab/call stack removed | R: G (`check-banned-crates.sh`, `check-zed-isolation.sh`, `cargo check -p zed`) |
| D91 | Dependency licenses | U (`script/generate-licenses` not run in this session) |
| D92 | FIBO rung removed | K (`hkask-bridge-ontology`, scenarios); G absence checks |
| D93 | Cloud test credential seam | Z1 (`language_models`) |
| D94 | Instrument affordance | K (`kask_bridge`); Z1 (`agent`) |
| D95 | Terminal PTY release | Z1 (`terminal`) |
| D96 | Keymap degradation | Z1 (`settings`, `zed` keymap tests); Z2 (`zed`) |
| D97 | Kanban panel | P (`kanban_panel`); Z2 (`zed`); **fake migrated** |
| D98 | Media panel | P (`media_panel`); Z2 (`zed`) |
| D99 | http_client serde derive | G (`check-http-client-derive.sh` in final gate set) |
| D100 | Private-thread routing | K; Z1; Z2 |
| D101 | Exact edit matching | Z1 (`agent`) |
| D102 | Skill version control | Z2 (`prompt_store`); `git ls-files .agents/skills` census; `check-skill-crossrefs.sh` passes after the `direct-model-edit` reference repair |
| D103 | `unfold_plan` / `context_path` | Z1 (`agent`); `check-template-contracts.sh` in final gate set |
| D105 | Nostr relay server | K; Z2 (`settings_ui`, `zed`) |
| D106 | Nostr client server | K; P (`nostr_panel`); Z2 |
| D107 | Local-model budget / harness | K; Z1; Z2 |
| D108 | Nostr panel | P (`nostr_panel`); Z2 (`zed`) |
| D109 | Blossom sidecar | K; P; Z2 |
| D110 | Wallet / zaps | K; Z2 (`settings_ui`, `zed`); P |
| D111 | Deferred refresh on unsaved worktree | Z1 (`worktree`) |
| D112 | Git-on-Nostr core | K (`hkask-git-nostr`, `kask_bridge`); Z1 (`git_ui`); P (`nostr_panel`) |
| D113 | NIP-34 IPC / Git transport | K; Z1; P |
| D114 | repl/journal removed | R: G (`check-banned-crates.sh`, `cargo check -p zed`) |
| D115 | Scenarios panel | P (`scenarios_panel`); Z2 (`zed`); **fake migrated** |
| D116 | ai_onboarding/feedback removed | R: G |
| D117 | copilot/codestral removed | R: G |
| D118 | Bedrock stack removed | R: G |
| D119 | Closed providers removed; open frameworks restored by D133 | R/G for the removed closed crates; Z1/Z2 for restored `mistral`, `deepseek`, `opencode` |
| D120 | Sentry/minidump removed | R: G |
| D121 | Cloud web-search provider removed | R: G |
| D122 | Inert telemetry sink | Z1 (`client`) |
| D123 | Onboarding/promos removed | R: G |
| D124 | Banned-crate gate | G (`check-banned-crates.sh`) |
| D125 | Prompt variants / memory isolation | Z1 (`agent`) |
| D126 | Branch-tracked remote URL | Z1 (`project`, `git_ui`); U for editor call sites |
| D127 | Remote image policy | Z1 (`agent_ui`); `check-agent-image-url-policy.sh` in final gate set |
| D128 | IFC provenance prototype | K (`hkask-types`, `kask_bridge`); Z1 (`agent`) |
| D129 | External agent infrastructure removed | R: G; Z2 (`agent_ui`, `zed`) |
| D130 | No implicit model defaults | Z1 (`language_models`, `open_router`); Z2 (`open_ai`, `settings_ui`) |
| D131 | Closed direct gateways removed | R: G; Z1/Z2 (`language_models`, settings) |
| D132 | Closed-agent connectors removed | R: G; Z2 (`settings_ui`, `edit_prediction`) |
| D133 | Open frameworks + Mercury restored | Z1/Z2 (`mistral`, `deepseek`, `opencode`, `edit_prediction`) |
| D134 | Explicit eval model / closed judges removed | Z2 (Rust `eval_cli` tests); U for the Python pin — not run because this project forbids Python in agent-authored work |
| D135 | Durable delegation approval | K; Z1 (`agent`) |
| D136 | Per-turn model-request budget | Z1 (`agent`) |
| D137 | Bounded tool-output display | Z1 (`acp_thread`) |
| D138 | Lossless thread compression | Z1 (`agent`); U for the offline `compact_threads` live-DB command |
| D139 | Murmur sanitizer | Z2 (`html_to_markdown`); no share surface ships |
| D140 | Inline terminal row floor | Z1 (`terminal_view`) |
| D141 | Quit serialization on background executor | Z1 (`workspace`); U for live quit smoke (Linux evidence only) |
| D143 | Ardia GPUI migration | G (`gpui` 1,834 passed; one pre-existing profiler failure — see §7.3); `cargo check -p zed` |
| D144 | Ardia browser host | `cargo nextest -p ardia_browser --lib` (2 passed); `cargo check -p zed`; U for engine-hosted page load / persistence / Murmur insertion |

#### Retired entries (numbers are never reused)

| D | Disposition | Evidence |
|---|---|---|
| D4 | Guard layer removed | R: no test; `cargo check -p zed` and kask build pass without `hkask-guard` |
| D33 | Swarm retired | R: G (`check-banned-crates.sh`, `check-zed-isolation.sh`); K confirms surviving kata-kanban behavior |
| D10 | Kask panel retired | R: `cargo check -p zed`; D18 widgets are the surviving surface |
| D12 | Credential env-name path retired | R: K (`kask_bridge`); Z2 (`zed`) |
| D17 | Retired in kask-seam-audit | R: no dedicated test; build and absence checks |
| D19 | Retired in kask-seam-audit | R: no dedicated test; build and absence checks |
| D30 | Local skill marketplace retired | R: Z2 (`settings_ui`); `git ls-files .agents/skills` census; no importer restoration |
| D38 | Folded into D37 | R: Z1 (`git_ui`, `agent`) |
| D49 | Folded into D42 | R: Z1 (`open_router`, `language_models`) |
| D50 | Folded into D46 | R: build-profile gate in final set |
| D53 | Folded into D54 | R: K (`hkask-bridge-ontology`); Z1 (`agent`) |
| D47 | Tool-schema annotation stripping retired | R: Z1 (`agent` tool-schema tests) |
| D11 | `time` deprecation allow retired | R: Z1 (`git_ui`); no local allow restoration |
| D13 | Model-derived output budgets retired | R: Z1 (`language_models`, `agent`) |
| D15 | Cursor-blink timer divergence retired | R: no test; upstream-byte state is the evidence |
| D22 | Compile-only pins folded into D3/D8 | R: K (`kask_bridge` wiring symbols); Z2 (`zed`) |
| D48 | Folded into D76 | R: Z1 (`language_models`, `open_ai`) |
| D62 | Advice queue retired | R: K (board-backed delivery); Z1 (`agent`) |
| D21 | Widget→agent compose-back deleted | R: `cargo check -p zed`; no injector restoration |
| D34 | Provider-batch API bridge retired | R: build and absence checks |
| D88 | Boot-time sign-in gate reverted | R: Z2 (`zed`); no unrequested gate |
| D66 | Shorter-first parse tie-break retired onto upstream | R: Z1 (`markdown`) |
| D27 | Sandboxed-shell condition retired onto upstream | R: Z1 (`terminal`, `settings`) |
| D40 | Division-of-responsibilities contract retired | R: Z1 (`agent` `test_system_prompt_template` absence pin) |
| D85 | mimalloc default retired | R: launcher/upstream parity; no code divergence |
| D24 | Kask edit-prediction port retired | R: Z2 (`edit_prediction`); no KaskCompletionPort |
| D20 | Observed USD cost fields retired | R: K (`kask_bridge`, inference IPC); Z1/Z2 (no cost fields) |
| D57 | Rollout-impact acknowledgment retired | R: K (`hkask-regulation`); no submitter restoration |
| D71 | Sidebar draft-only observation retired | R: no test; upstream-byte state |
| D104 | Shared `api_key_url` slot retired | R: Z1 (`language_models`); Together/key mapping removed |
| D55 | Deterministic test-profile load retired | R: Z1 (`agent` profile tests) |
| D73 | Offscreen entry deferral retired | R: Z1 (`agent`); upstream deferral is the surviving behavior |
| D84 | Idle-thread retention override retired | R: Z1 (`agent`); upstream default accepted |
| D142 | Hand-built WebKitGTK browser prototype retired | R: G (`cargo check -p zed`, absence checks); D144 is the replacement, not a test of the deleted prototype |

## 3. Published and retrieved reference register

### 3.1 Published evidence used

| Claim used in the design | Source | Verification |
|---|---|---|
| Fagan separates detection, rework, and follow-up; follow-up verifies fixes | M. E. Fagan, “Design and Code Inspections to Reduce Errors in Program Development,” *IBM Systems Journal* 15(3), 1976, pp. 182–211 | DOI `10.1147/sj.153.0182` resolved via Crossref/OpenAlex; SQRBOK process page extracted |
| Test suites need granularity layers; higher-level tests stay few; avoid duplication | Ham Vocke, “The Practical Test Pyramid,” martinfowler.com, 2018-02-26 | Page extracted in full; `zk-ref-open` has definitional commentary, not the publisher text |
| Deep modules hide complexity behind a small interface; pass-throughs fail the deletion test | J. Ousterhout, *A Philosophy of Software Design*, 2nd ed., Yaknyam Press, 2021 (ISBN 978-1-73210221-7) | Bibliographic record checked; Stanford extract was unreachable, so claims are tied to the book's chapter titles and the retrieved `zk-ref-open` commentary |
| Characterization tests and seams make legacy change safe | M. Feathers, *Working Effectively with Legacy Code*, 2004 | Retrieved `zk-ref-open` derived-registry model; `refactor-architecture` skill |
| The oracle is the mechanism deciding whether observed behavior is acceptable | Barr et al., “The Oracle Problem in Software Testing: A Survey,” *IEEE TSE* 41(5), 2015, pp. 507–525 | DOI `10.1109/TSE.2014.2372785` resolved; full paper present in `zk-ref-open` |
| MCP tools have `inputSchema`/`outputSchema`, structured content, and two error channels | Model Context Protocol specification, 2025-06-18, §Tools | Page extracted; `zk-ref-open` `mcp-spec.html` chunks retrieved |
| Unit tests sit in `src`, integration tests in `tests`; the book recommends `tests/common/mod.rs` to avoid a helper test binary, but this repo's `check-no-mod-rs.sh` gate requires `tests/common.rs` instead | Klabnik & Nichols, *The Rust Programming Language*, ch. 11.3; `kask/scripts/check-no-mod-rs.sh` | Page extracted; `zk-ref-open` carries the book text at `:2834` (verified 2026-12-19 UTC); the repo-specific tradeoff is documented in `tests/common.rs` |
| GPUI tests can request `TestAppContext`, seeded `StdRng`, iterations, and failure hooks | `#[gpui::test]` attribute docs, docs.rs gpui 0.3.0 | Page extracted; the fork's Ardia `crates/gpui` source is the authoritative API for this tree |
| LLM-generated tests can fail to compile, have invalid oracles, or reproduce buggy behavior; compilation/execution checks do not establish oracle correctness | Chu et al., “Large Language Models for Unit Test Generation: Achievements, Challenges, and Opportunities,” arXiv:2511.21382v3, 2026 | Full survey extracted (178-paper systematic review); Rust-specific RUG/PALM included |
| Public coding benchmarks can be contaminated and tests can reject correct solutions; evaluation needs held-out/private tasks and human review | Deng et al., “SWE-Bench Pro,” arXiv:2509.16941v2, 2025; OpenAI, “Why SWE-bench Verified no longer measures frontier coding capabilities,” 2026-02-23 | Both pages extracted; OpenAI audit reports 59.4% of 138 audited problems with material test/description issues |
| Agent performance is limited by tool use, context management, cost, and environment nondeterminism | Deng et al., SWE-Bench Pro §§5–6 (failure-mode tables); SWE-agent, NeurIPS 2024 | SWE-Bench Pro extracted; SWE-agent is a search-result/corroborating reference only. Used as a limit on claims about model-generated tests, not as a test result. |

### 3.2 Exact `zk-ref-open` entity references retrieved

The following were returned by `curator_federated_search` with
`source_id == "zk-ref-open"` and `source_kind == "corpus"` in this session.
They are corpus references, not ontology anchors. Suffixes are chunk
positions and may move on a corpus rebuild. The web evidence for the same
pass is recorded in research run `e7774decf3c41728` (completed), whose
server-observed sources were annotated after extraction. The 2026-12-19 UTC
revalidation of the Rust-book and Feathers mappings returned run
`f6b5bee93e0f62960e372aa078eee888eab54f32bd67022ca2c3160a9e1238e0`.

| Reference model | Exact entity ref | Use |
|---|---|---|
| Fagan inspection (carrier) | `corpus:zk-ref-open::fine:utf8-666167616e2d313937362d636172726965722d77696b6970656469612e68746d6c:17` | Follow-up definition; primary paper verified separately by DOI |
| Test pyramid commentary | `corpus:zk-ref-open::fine:utf8-666f776c65722d746573742d707972616d69642e6d64:0`, `:1`, `:3` | Layering and avoiding duplicate high-level tests |
| Deep modules commentary | `corpus:zk-ref-open::fine:utf8-6f7573746572686f75742d706f73642d646565702d6d6f64756c65732e6d64:0`, `:6` | Deletion test / depth |
| Feathers legacy-code derived model | `corpus:zk-ref-open::fine:utf8-646572697665642d72656769737472792d7265666572656e63652d6d6f64656c732e6d64:42` | Characterization tests |
| TDD seam commentary | `corpus:zk-ref-open::fine:utf8-6d617474706f636b2d7464642d736b696c6c2e6d64:5` | Public seam discipline |
| Oracle problem survey | `corpus:zk-ref-open::fine:utf8-626172722d6f7261636c652d70726f626c656d2d323031352e706466:0` | Oracle taxonomy and failure modes |
| MCP specification | `corpus:zk-ref-open::fine:utf8-6d63702d737065632e68746d6c:16`, `:34` | Tool schema and error channels |
| Rust API Guidelines | `corpus:zk-ref-open::fine:utf8-727573742d6170692d67756964656c696e65732e68746d6c:1` | API surface discipline |
| Rust book (Klabnik & Nichols) | `corpus:zk-ref-open::fine:utf8-727573742d626f6f6b2e68746d6c:2834` | Integration-test submodule organization |
| Microsoft Pragmatic Rust Guidelines | `corpus:zk-ref-open::fine:utf8-6d6963726f736f66742d727573742d67756964656c696e65732e68746d6c:595` | Rust design guidance |
| nextest design/output | `corpus:zk-ref-open::fine:utf8-6e6578746573742e68746d6c:5`, `:108` | Process-per-test runner and machine output |
| Mutation testing (Jia & Harman) | `corpus:zk-ref-open::fine:utf8-6a69612d6861726d616e2d323031312d636172726965722d61727869762d323130322e31313337382e706466:72` | Negative-control / fault-detection framing |

`unanchored_in_zk_ref_open` is deliberate for: the GPUI test macro (the
corpus has only unrelated kanban/GPUI references), the
LLM-test-generation survey, SWE-Bench Pro, and the OpenAI contamination
analysis. These are research evidence only; the GPUI pattern is local
design inference anchored in the fork's own source, not in the corpus. The
Rust book anchor is recorded above. The operator ruling requested for the
three unmatched ontology terms is separate from these corpus gaps.

### 3.3 Sourced facts, inferences, and recommendations

- **Sourced:** the DOI-resolved Fagan and Barr references; the Vocke,
  MCP, Rust, GPUI, and LLM/agent-evaluation pages listed above; the
  `zk-ref-open` rows actually returned by retrieval.
- **Inference:** the three-channel oracle split; the choice to generate one
  test per case; the decision to keep panel fakes separate from the MCP
  harness. These are design judgments grounded in the tree and the
  independent review, not published facts.
- **Recommendation:** adopt alternative A, keep `test-support` as the single
  MCP harness home, and migrate only where a shared primitive removes
  duplication or enforces a contract. This is an operator decision point,
  not a claim that the alternatives are objectively inferior.
- **Unverified:** that the harness improves agent performance. No
  controlled experiment was run; the experimentation MCP was deliberately
  not invoked because no efficacy claim is made.

## 4. Architecture decision

### 4.1 Alternatives and MCDA

Three alternatives were scored through `mcda_weight_score` with swing
weighting on six criteria (1–10 each; cost criteria pre-inverted so 10 is
best):

| Criterion (weight) | A: extend existing harness | B: one unified DSL crate | C: manifest-generated tests |
|---|---:|---:|---:|
| Defect-detection value (9) | 8 | 6 | 7 |
| Determinism / hermeticity (9) | 8 | 6 | 8 |
| Composability (8) | 9 | 4 | 4 |
| Maintenance cost (7) | 8 | 4 | 3 |
| Execution cost (6) | 9 | 4 | 4 |
| Agent legibility (8) | 8 | 6 | 7 |

`lisp_eval` normalized the weights and computed composites, ranks,
`MCDA-2`, and `min_flip`:

- Normalized weights: `[0.19149, 0.19149, 0.17021, 0.14894, 0.12766, 0.17021]`.
- Composites: **A 0.82979**, **C 0.57021**, **B 0.51064**.
- Ranks: A 1, C 2, B 3. Top = A.
- `MCDA-2` masked criteria: `[]`.
- `min_flip`: `"none"` — no ±1/2/3/5/10% single-weight perturbation
  changes the top choice.
- Combined perturbations of the correlated pairs (defect value +
  determinism; composability + maintenance; execution + legibility) at
  ±10% also leave A on top.
- Convergence gate: `robust`.

**Selected target condition:** keep `hkask-mcp-test-support` as the single
MCP harness home; add per-channel oracles, the isolated case macro, and the
GPUI fake; migrate only proven slices; remove superseded helpers. Rejected:
B (a generic trait would be a pass-through over unlike surfaces) and C (a
manifest/codegen layer would create a second source of truth and generated
churn).

**Values check.** The choice was checked against the values charter
(retrieved `corpus:zk-ref-open::fine:utf8-6d61676e69666963612d68756d616e697461732e6d64:24`,
V6 "Augment, Don't De-Skill"). The harness keeps test intent, postconditions,
and acceptance with the human/author rather than auto-generating assertions
from the implementation (V6); makes failures and provenance visible (V2,
V3); and leaves each surface's maintainers their own seams (V4). It does not
claim to replace human judgment about what a test should mean.

### 4.2 Refactor/module-depth review

`refactor-architecture` (`ra-deepen`) and `deep-module` were applied to the
harness:

- **Deletion test, `hkask-mcp-test-support`: `EXTRACT` (DM-1).** Deleting it
  would re-create envelope parsing, `$ref`/`anyOf` schema navigation, typed
  error assertions, and noop inference fakes across the server suites; the
  shared behavior would be lost.
- **Deletion test, `hkask-tool-invoker::test_support`: `EXTRACT` (DM-1).**
  Deleting it would re-create the response fake, result queue, task queue,
  and call recorder in kanban, scenarios, the invoker's own tests, and the
  bridge oracle; the typed `InvokeError` oracle would be lost. Media and
  nostr are prospective consumers only, not current ones.
- **Migration shape:** strangler-fig, one vertical slice at a time. The new
  helpers were added before old tests were removed; each migrated suite was
  run; superseded local fakes were deleted in the same change. No production
  behavior was refactored.
- **Interface cap:** `FakeToolInvoker` has five constructor/accessor
  methods; `Expectation`/`InvokeExpectation` are the only public enums; the
  per-channel oracles are one function each. The interface is intentionally
  small, and no `ScratchDir` wrapper is shipped because `tempfile::TempDir`
  is already the deep fixture.

### 4.3 Independent grill findings (separate examiner session)

The design was examined by a separate `spawn_agent` session using
`grill-me`. It returned **SOUND_WITH_CHANGES** and caused these changes
before implementation:

1. Separate the `McpToolError`, `InvokeError`, and raw-string error channels
   instead of one envelope oracle.
2. Generate one test per case instead of a loop that suppresses failures.
3. Preserve postcondition hooks and use the direct oracle for stateful cases.
4. Drop the shallow `ScratchDir`; parameterize fakes rather than moving a
   single consumer's copy.
5. Prove the fake covers call recording, responder behavior, result queues,
   and externally settled GPUI task queues.
6. Fix the real kanban adapter's erased `kind`.
7. Add panel-specific validation commands and a CI seam entry; `kask/scripts/test`
   does not select the panels.
8. Add negative controls and a named coverage-matrix path.

The examiner's unresolved items (MCDA not independently re-run, no compilation
at the time) were addressed by the subsequent `lisp_eval` MCDA checks, the
compiled implementation, the validation commands in §7, and this matrix.

### 4.4 Independent code-review (separate reviewer session)

A second, read-only reviewer examined the actual diff. It found no blockers
and no silently weakened assertions. Two findings were accepted and fixed:

- **Should-fix:** git-nostr contract closures did not capture the `TempDir`,
  so it dropped before the awaited call. Each case now binds
  `let _keepalive = dir;` inside the async block.
- **Nit:** `check_tool_output` mislabeled an unknown-kind error envelope as
  success. It now reports "unrecognized error kind/envelope" and has
  negative controls for both the failure and success expectations.

CR-2 over the adjudicated findings (with both fixes) returned:
`severity_counts {blockers: 0, should_fix: 1, nit: 1, fyi: 0}`,
`blocker_delta: 0`, `prediction_gap: [0, 0]`, `open_blockers: []`,
`verdict: "Approve"`, `converged_clean: true`.

The reviewer also noted production-looking edits outside the stated file
bound (`kask_bridge/src/affordance.rs`, media, regulation, storage). Those
are other sessions' working-tree changes; they were not reviewed, not
reverted, and are not claimed by this work.

## 5. PDCA ledger

Cadence: `kata-improvement` (direction → current condition → target →
PDCA). No kanban task existed for this work, so kata state is recorded here
rather than on a board. `KI-3` was run for each pass's focus metric.
`self-improvement` was loaded; no scaffold/skill proposal was filed because
no skill or control-logic change was made and no efficacy experiment was
run.

### PDCA 1 — prove the vertical slice

- **Target condition:** a shared contract oracle and an isolated case macro
  exist, with the test-support suite growing from 4 to at least 12 tests,
  and the experimentation suite green.
- **Current measured condition:** baseline test-support had 4 tests;
  `invoke_tool!`, envelope parsing, and schema checks existed; typed
  failure assertions were inconsistent across servers.
- **Focus obstacle:** `error(...)` could not be captured as one token tree,
  and bare closure calls could not infer the server type.
- **Next step:** implement `Expectation`, per-channel oracles, `run_case`,
  and the token-stream `contract_tests!` parser; migrate experimentation.
- **Prediction:** the macro would compile on the first attempt and add
  typed cases without changing behavior.
- **Evidence observed:** **prediction refuted.** The first macro captured
  only the `error` ident; the second iteration still needed `run_case` for
  closure parameter inference. After both fixes,
  `bash kask/scripts/test -p hkask-mcp-test-support` ran 12 tests, all
  passed, and `bash kask/scripts/test -p hkask-mcp-experimentation` ran 63
  tests, all passed. `KI-3`: baseline 4, target 12, observed 18
  (`target_attained`; later negative controls grew the suite).
- **Act:** **Revise, then standardize.** Keep the macro, but only with the
  token-stream parser and the typed `run_case` helper.

### PDCA 2 — propagate by vertical slices

- **Target condition:** at least six surfaces adopt the proven primitives,
  including MCP servers, panels, and the bridge; no assertion lost.
- **Current measured condition:** only experimentation was migrated; panel
  fakes were repeated three shapes per suite; `RealKanbanInvoker` erased
  `McpToolError.kind`.
- **Focus obstacle:** result-channel and fake-response semantics differ per
  surface, so a naive shared fake can silently change behavior.
- **Next step:** migrate git-nostr, kata-kanban, curator, kanban_panel,
  scenarios_panel, and the bridge; remove local fakes; use a responder for
  repeated responses and a queue only where order matters.
- **Prediction:** replacing local fakes with `FakeToolInvoker` would be
  behavior-identical.
- **Evidence observed:** **prediction partially refuted.** Kata-kanban's
  `task-missing` was an `invalid_argument` ID parse failure, not
  `not_found`; the oracle caught the wrong premise before the test was
  corrected to a well-formed absent UUID. The first scenarios migration
  failed 2 of 31 tests because the old fake replayed one response while
  `with_responses` consumed a queue; switching repeated-response cases to
  `with_responder` restored 31/31. Kanban 48/48, git-nostr 60/60,
  kata-kanban 103/103, curator 209/209, and kask_bridge 475/475 passed.
  `KI-3`: 0 → 6 target surfaces, 7 observed (`target_attained`).
- **Act:** **Standardize with per-surface adapters.** The queue/responder
  distinction is part of the harness contract.

### PDCA 3 — harden and consolidate

- **Target condition:** full kask + panel + zed-seam validation, negative
  controls for every oracle, duplication at or below 4240, and no open
  Blocker from independent review.
- **Current measured condition:** the duplication ratchet read 4243 after
  propagation; no independent review of the actual diff; panel tests were
  outside PR CI.
- **Focus obstacle:** newly shared helpers and test setups introduced clone
  clusters, while fixture lifetime and unknown-kind diagnostics were latent
  defects.
- **Next step:** add negative controls; extract git-nostr's
  `tests/common.rs`; extract panel task-queue helpers; combine the macro
  error arms; fix the review findings; run canonical gates and independent
  review.
- **Prediction:** removing duplicate setup and macro arms would return the
  ratchet to baseline without weakening coverage.
- **Evidence observed:** **supported.** Duplication fell 4243 → **4236**
  (baseline 4240; reproducible). Full kask: **4712 passed**, 5 skipped;
  panels: **358 passed**; zed seams: **4127 passed** and **990 passed**;
  `cargo check -p zed`, scoped clippy, `check-clippy.sh`, rustfmt, MCP
  gates, and isolation gates passed. Independent review returned 0 blockers
  and two fixed findings; CR-2 `converged_clean: true`. `KI-3`: baseline
  4243, target ≤4240, observed 4236 (`target_attained`).
- **Act:** **Standardize.** One unrelated pre-existing GPUI profiler test
  failure remains outside this change; see §7.3.

## 6. Changed/deleted file manifest and net lines

The manifest below is limited to this change; other sessions' modified files
(including `kask/crates/hkask-storage`, `kask/crates/hkask-media`,
`kask/crates/kask_bridge/src/inference_embedding.rs`, `crates/ardia_browser`,
and `kask/scripts/build/check-build-profile.sh`) are excluded and were
preserved.

| Path | Change |
|---|---|
| `kask/crates/hkask-mcp-test-support/src/contract.rs` | **Added** — `Expectation`, `check_tool_result`, `check_tool_output`, `assert_json_pointer`, `run_case`, negative controls |
| `kask/crates/hkask-mcp-test-support/src/lib.rs` | **Changed** — `contract` module, exports, `contract_tests!` |
| `kask/crates/hkask-mcp-test-support/src/schema.rs` | **Changed** — `$ref`/`anyOf` enum, exception, and open-schema controls |
| `kask/crates/hkask-mcp-test-support/Cargo.toml` | **Changed** — `hkask-mcp-server` dev-facing dependency |
| `kask/mcp-servers/hkask-mcp-experimentation/tests/tool_behavior.rs` | **Changed** — typed macro cases and stateful `check_tool_result` |
| `kask/mcp-servers/hkask-mcp-git-nostr/tests/tool_behavior.rs` | **Changed** — macro cases; `TempDir` keepalive |
| `kask/mcp-servers/hkask-mcp-git-nostr/tests/common.rs` | **Added** — shared engine/store fixture |
| `kask/mcp-servers/hkask-mcp-git-nostr/tests/operations.rs` | **Changed** — uses shared fixture |
| `kask/mcp-servers/hkask-mcp-kata-kanban/tests/tool_behavior.rs` | **Changed** — macro cases |
| `kask/mcp-servers/hkask-mcp-kata-kanban/tests/board_import_done_gate.rs` | **Changed** — direct typed oracle with postconditions preserved |
| `kask/mcp-servers/hkask-mcp-curator/tests/tool_behavior.rs` | **Changed** — macro cases |
| `crates/hkask-tool-invoker/Cargo.toml` | **Changed** — `test-support` feature |
| `crates/hkask-tool-invoker/src/hkask_tool_invoker.rs` | **Changed** — `test_support` module, fake and oracle |
| `crates/kanban_panel/Cargo.toml`, `src/tests.rs` | **Changed** — dev feature; **deleted** local `QueuedTaskInvoker`; shared task-queue helper |
| `crates/scenarios_panel/Cargo.toml`, `src/tests.rs` | **Changed** — dev feature; **deleted** local `FakeInvoker`, `QueuedInvoker`, `QueuedTaskInvoker`; shared helpers |
| `kask/crates/kask_bridge/Cargo.toml` | **Changed** — dev feature for `hkask_tool_invoker` |
| `kask/crates/kask_bridge/src/gemba_walk_board_real_tests.rs` | **Changed** — shared server fixture; `Some(error.kind)`; new cross-seam pin |
| `.github/workflows/kask-invariants.yml` | **Changed** — panel and invoker packages added to the main-only zed-check seam test |
| `kask/docs/reference/test-harness-framework.md` | **Added** — this document |
| `kask/docs/reference/testing-protocol.md` | **Changed** — links this framework |
| `kask/docs/README.md` | **Changed** — corpus count 68 (67 Markdown + YAML), required by the docs count gate |
| `Cargo.lock` | **Changed by cargo** — test-support dependency graph |

Superseded local fakes were removed, not copied. Net line count and the
final changed/deleted tally are reported in §7.4.

## 7. Validation evidence

### 7.1 Baseline before editing

| Command | Observed result |
|---|---|
| `bash kask/scripts/test -p hkask-mcp-test-support -p hkask-mcp-curator -p hkask-mcp-experimentation` | 272 passed, 2 skipped |
| `bash kask/scripts/test -p kask_bridge` | 474 passed |
| `cargo nextest run ... panels ... --lib` (initial panel set) | 353 passed |
| `bash kask/scripts/test --summary-json /tmp/zk-baseline-all.json` | **4672 passed**, 5 skipped, exit 0 |

The baseline expectation "other sessions' uncommitted edits may make the
baseline red" was falsified: these suites were green. The expectation that
shared contract composition was the gap was supported by direct inspection
of the repeated server and panel fakes.

### 7.2 Final validation

| Command | Observed result |
|---|---|
| `bash kask/scripts/test --summary-json /tmp/zk-final3-all.json` | **4712 passed**, 5 skipped, exit 0 |
| `bash kask/scripts/cargo-test-nonzero.sh --locked -p hkask-mcp --features test-fixture --test reconnect_integration -- --test-threads=1` | **19 passed**, real child-process reconnect/shutdown suite |
| `bash kask/scripts/test -p kask_bridge` | 475 passed |
| `bash kask/scripts/test -p hkask-mcp-test-support -p hkask-mcp-git-nostr` | 60 passed (includes macro self-tests and negative controls) |
| `cargo nextest run -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel -p hkask-tool-invoker -p hkask-panel-ui --lib --all-features` | **358 passed** |
| `ZED_HEADLESS=1 cargo nextest run ... 23 zed-side packages ... --lib` (Z1) | **4127 passed**, 15 skipped |
| `ZED_HEADLESS=1 cargo nextest run ... 28 zed-side packages ... --lib` (Z2) | **990 passed**, 3 skipped |
| `cargo check -p zed` | exit 0 |
| `./script/clippy -p <all changed kask/panel crates>` | exit 0 (includes `cargo machete`, unused deps, buf lint/format) |
| `bash kask/scripts/check-clippy.sh` | exit 0 |
| `bash kask/scripts/check-rustfmt.sh` | exit 0 |
| `bash kask/scripts/check-mcp-tool-tests.sh` | 0 violations, 0 allowlisted gaps |
| `bash kask/scripts/check-mcp-registration.sh` | 12 servers, 0 failures |
| `bash kask/scripts/check-mcp-servers.sh` | roster matches |
| `bash kask/scripts/check-mcp-readme-counts.sh`, `check-mcp-config-env.sh`, `check-security-boundaries.sh`, `check-untrusted-content-label.sh` | pass (12 README surfaces; 4 config env; security/trust labels) |
| `bash kask/scripts/check-duplication-ratchet.sh` | **4236 ≤ 4240** |
| `bash kask/scripts/check-test-contract-freshness.sh` | 5 contracts fresh |
| `bash kask/scripts/check-no-mod-rs.sh` | pass (`tests/common.rs` is the repo-conforming fixture path) |
| `bash kask/scripts/check-hkask-no-zed-deps.sh` | §13.1 holds |
| `bash kask/scripts/check-banned-crates.sh` | 24 banned crates absent |
| `bash kask/scripts/build/check-zed-isolation.sh` | pass |
| `bash kask/scripts/build/check-build-profile.sh` | pass |
| `bash kask/scripts/check-http-client-derive.sh` | pass |
| `bash kask/scripts/check-agent-image-url-policy.sh` | pass |
| `bash kask/scripts/check-template-contracts.sh` | 259 checked, 0 flagged |
| `bash kask/scripts/check-docs-count-gate.sh` | pass after updating `kask/docs/README.md` to 68 files |
| `bash kask/scripts/check-docs-frontmatter.sh`, `check-docs-citations.sh`, `check-docs-citation-anchors.sh`, `check-code-docs-citations.sh` | pass (67 frontmatter; 1685 citations resolved; 129 anchors; 168 code→docs citations) |
| `bash kask/scripts/check-docs-citation-drift.sh` | **FAIL — concurrent bridge-env drift:** 4 `@sym` mismatches for `filter_config_env_for_server` in `kask_bridge/src/mcp_servers/env.rs`; re-anchor separately from this test-harness change |
| `bash kask/scripts/check-skill-crossrefs.sh` | pass after the `listen` → `listening` repair; see §7.3 |

The Z1 and Z2 package lists are recorded in the run evidence artifact:
`/home/mdz-axolotl/Documents/zk-data/skills/kata-improvement/2026-12-18-test-harness/validation.json`.

### 7.3 Introduced failures vs baseline failures

- **Introduced during work (all fixed):** macro token capture and closure
  inference; kata-kanban's wrong test premise; panel fake response-queue
  semantics; unused imports; git-nostr `TempDir` lifetime; unknown-kind
  diagnostic. Each has a red observation in the PDCA ledger.
- **GPUI profiler test, resolved in the mini-review:** in the earlier
  1,835-test GPUI run,
  `profiler::hang::tests::slow_views_are_journaled_with_their_own_time`
  failed at `crates/gpui/src/profiler/hang.rs:1729`
  (`request_layout >= SLOW_PARENT_RENDER + SLOW_CHILD_RENDER`). The
  minimizing probe found two draws: the slow 6.126ms draw carried the 5.58ms
  request-layout phase, while a later 28.904µs clean-frame draw carried zero
  phases. The test was selecting the later draw. The fix selects the draw
  containing the measured parent/child interval; `crates/gpui` is now an
  intentional, test-only part of the diff. The targeted test passes and the
  follow-up full GPUI run passed 1503/1503 (one earlier full run also exposed
  the independent intermittent action-timing test described in §7.6).
- **Pre-existing skill reference, repaired in `a885a96ae3`:**
  `.agents/skills/direct-model-edit/SKILL.md` referenced the deleted
  `listen` skill. The commit points it at the installed `listening` skill;
  `check-skill-crossrefs.sh` now passes.
- **Unrun checks:** live application-quit smoke (D141), Ardia
  engine-hosted page load and persistence (D144), D134's Python pin,
  `script/generate-licenses`, `check-remote-server-version.sh`, the exact
  D80 combined clippy invocation, `compact_threads` against a copied live
  DB, and editor-specific permalink call sites. These are labeled open
  rather than counted as passes.

### 7.4 Final manifest tally and net lines

For commit `a885a96ae3`, `git diff --numstat` over the scoped paths plus
`wc -l` for the new files (`contract.rs` 409 lines, `tests/common.rs` 48
lines, this document 1007 lines at that commit) and the single owned
`Cargo.lock` hunk gives:

| Scope | Added | Deleted | Net |
|---|---:|---:|---:|
| Code, tests, and linked docs | 1,464 | 503 | **+961** |
| This document | 1,007 | 0 | **+1,007** |
| **Total** | **2,471** | **503** | **+1,968** |

Only the one-line `hkask-mcp-server` dependency hunk in `Cargo.lock` belongs
to this change. The `url` and Ardia lockfile hunks are concurrent edits and
are excluded from the commit. The change deletes the superseded local fakes
(kanban `QueuedTaskInvoker`; scenarios `FakeInvoker`/`QueuedInvoker`/
`QueuedTaskInvoker`) and adds the shared replacements; the duplication
ratchet is lower than baseline.

**Scope variance from the CG-1 plan.** The gated implementation plan named
the core files. Five additions were required by the checks rather than by
preference: `schema.rs` (negative controls), the git-nostr
`tests/common.rs` plus `operations.rs` (duplication ratchet),
`board_import_done_gate.rs` (preserve postconditions while using the typed
oracle), the zed-check CI line (panel blind spot), and
`kask/docs/README.md` (docs count gate). No unrelated production refactor
is included.

### 7.5 Claim provenance and verification method

This table is the `grounding-verify` record. It is a record of checks, not
a "verified" label. Strength-2 claims were matched mechanically in this
session; derived values were computed by `lisp_eval` or shell oracles; the
remaining items are explicitly judgment or inference.

| Claim | Provenance | Check / evidence |
|---|---|---|
| Final kask suite passed 4,712 tests | `tool_verified` | `/tmp/zk-final3-all.json` (`status: passed`, `exit_code: 0`) and nextest summary |
| Real-process reconnect/shutdown suite passed 19 tests | `tool_verified` | `/tmp/zk-final3-reconnect.log` (`cargo-test-nonzero` reports 19 executed) |
| Final panel suite passed 358 tests | `tool_verified` | `/tmp/zk-final2-panels.log` summary |
| kask_bridge passed 475 tests | `tool_verified` | `/tmp/zk-pdca2-bridge3.log` summary |
| D-seam suites passed 4,127 and 990 tests | `tool_verified` | `/tmp/zk-pdca3-zedseams.log`, `/tmp/zk-pdca3-zedseams2.log` summaries |
| GPUI profiler test fails without a `crates/gpui` diff | inference from direct measurement | `/tmp/zk-pdca3-gpui.log` and two isolated `--all-features` reruns; `git diff --name-only` shows no gpui path. A pre-edit GPUI baseline was **not** captured, so this is not a tool-verified pre-existing baseline. |
| MCDA ranking A > C > B and `min_flip = "none"` | `platform_derived` | `mcda_weight_score` output + `lisp_eval` composites/ranks/perturbation forms |
| Three PDCA target conditions attained | `platform_derived` | `KI-3` forms with observed metrics |
| Routing plan completed as planned | `platform_derived` | `RR-1` at intake and `RR-2` at close (`ratio: 1.0`) |
| Review has no open Blocker | `platform_derived` from a decoupled reviewer assessment | Reviewer report + local fixes + CR-2 (`open_blockers: []`, `converged_clean: true`); the reviewer's judgment is not treated as machine proof |
| Negative controls cover the claimed oracle behavior | `platform_derived` | `FAL-1` admissibility (`true`); `FAL-2` over three hypotheses and three observations returned `nothing_eliminated`, 3/3 corroborated, 0 untested. Corroborated is not proof of completeness. |
| Coverage matrix includes every scoped package and D-entry | `tool_verified` | Shell census over `kask/crates/*/Cargo.toml`, `kask/mcp-servers/*/Cargo.toml`; `comm` over DIVERGENCE D-numbers; 144 D-rows present (110 live/removal + 34 retired) |
| No assertion was weakened | reviewer assessment + test evidence | Reviewer's read-only inspection plus migrated tests passing with typed kinds and preserved postconditions; not a proof that no semantic loss exists |
| Commit packaging is scoped to this thread's paths | check at handoff | Explicit pathspec staging, `git diff --cached --name-only`, the commit hash/numstat, and preservation of concurrent edits |

### 7.6 Mini-review follow-up (PDCA 4)

- **Target condition:** no open Blocker, no misleading oracle/diagnostic,
  every shared helper exercised at a real seam, and the commit limited to
  this thread's paths plus explicitly identified pre-existing repairs.
- **Measured condition at entry:** three independent read-only reviews
  found eight actionable items (five Should-fix, two Nit, one FYI) and no
  Blocker. The full GPUI suite had exposed a draw-selection defect; the
  shared raw-envelope oracle had no production-path consumer.
- **Focus obstacle:** a harness can report success while testing the wrong
  object — a later clean draw, one constant error kind, a synthetic-only
  oracle, or a malformed payload mislabeled as success.
- **Next step / prediction:** bind each oracle to the intended object and
  add the smallest negative control; predict that the same tests would then
  distinguish the regression without changing production behavior.
- **Observed evidence:** all eight items were repaired and re-run through
  their own seams. The independent reviewers' behavioral findings were
  preserved; the in-thread author pass is a self-check, not independent
  proof.
- **Act:** standardize the interval-bound draw selection, two-kind bridge
  oracle, serialized `McpToolError` consumer, explicit JSON-state
  diagnostics, and the strangler/deletion plan in §8.3. Keep the unrelated
  flaky action-timing test under observation rather than rewriting its
  assertion without a root cause.

| Finding | Severity | Resolution |
|---|---|---|
| GPUI test selected a later 28.904µs zero-phase clean draw instead of the 6.126ms draw containing the slow views | Should-fix | Select the draw whose interval contains parent/child timings; remove temporary instrumentation |
| `RealKanbanInvoker` proved only `InvalidArgument`, admitting a constant-kind regression | Should-fix | Exercise malformed id → `InvalidArgument` and well-formed absent id → `NotFound`, including message origin |
| The existing real-board expectation comment was attached to the new error-kind test | Nit | Restore it to the alert/recovery test and give the error-kind test its own contract |
| `global_invoker_is_unwired_until_set_and_replaceable` bypassed `SCOPED_INVOKER_LOCK` while sibling tests used it | Should-fix | Hold `ScopedToolInvoker::install(None)` for the whole test; remove the stale “only test” comment |
| `check_tool_output` had no consumer outside its own synthetic tests | Should-fix | Exercise it against a real `McpToolError::to_json_string()` payload in the corpus document test |
| Failure-path malformed JSON was reported as “success” | Nit | Parse once, distinguish malformed JSON/ordinary success/known/unknown error envelopes, and add a failure-path negative control |
| Pattern-register links and documentation counts drifted | Should-fix | Use the actual `pattern-register` heading anchor; refresh corpus, marker, and validation counts |
| `direct-model-edit` referenced deleted skill `listen` | FYI | Point to installed `listening`; `check-skill-crossrefs.sh` now passes |

The CR-2 aggregation over the adjudicated findings returned
`severity_counts {blockers: 0, should_fix: 5, nit: 2, fyi: 1}`,
`open_blockers: []`, and `converged_clean: true`. This is reviewer judgment
backed by the checks below, not proof of complete coverage.

| Command | Observed result |
|---|---|
| `bash kask/scripts/test --summary-json /tmp/zk-mini-final2-all.json` | **4728 passed**, 5 skipped, exit 0 |
| `ZED_HEADLESS=1 cargo nextest run -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel -p hkask-tool-invoker -p hkask-panel-ui --lib --all-features` | **358 passed** |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features` (final rerun) | **1503 passed**, 7 skipped |
| Same GPUI command, first post-review run | 1502 passed, 1 failed: `a_disabled_journal_allocates_nothing_and_keeps_action_timings`; isolated rerun passed and the final full rerun passed, so its root cause remains unverified |
| `cargo test --locked -p hkask-mcp-test-support --lib` | 20 passed |
| `bash kask/scripts/cargo-test-nonzero.sh --locked -p kask_bridge real_kanban_invoker_preserves_the_tool_error_kind` | 1 passed, 476 filtered |
| `bash kask/scripts/cargo-test-nonzero.sh --locked -p hkask-mcp-corpus pdf_raw_order_rejects_forced_ocr_before_output` | 1 passed, 348 filtered |
| `./script/clippy` over every changed Rust package | exit 0; `cargo machete` and the nightly unused-dependency check passed |
| `bash kask/scripts/check-rustfmt.sh` | pass |
| `bash kask/scripts/check-mcp-tool-tests.sh` | 0 violations, 0 allowlisted gaps |
| `bash kask/scripts/check-duplication-ratchet.sh` | **4234 ≤ 4240** |
| `bash kask/scripts/check-skill-crossrefs.sh` | pass after the `listen` → `listening` repair |
| Documentation gates | count 68, frontmatter 67, citations 1685/0 rotted, anchors 129, code→docs 168/0 rotted; `check-docs-citation-drift.sh` remains red on four `filter_config_env_for_server` anchors owned by concurrent bridge-env edits |

### 7.7 Decoupled Mistral 5 Flash critic follow-up (PDCA 5)

The author's `spawn_agent` call for this session named
`openrouter/mistralai/mistral-5-flash`, set `isolate_memory: true`, and
passed a read-only prompt; the returned child session was
`f66b5f68-f440-4f16-a2b9-3f310e9a1324`. Because memory isolation was
requested, the child's turns are not in curator memory; the parent tool
record is the receipt. The child then worked directly with read-only
tools; its report is static review evidence, not runtime proof. CR-0 measured 3,019 changed lines (`too_large`); the
critic pre-registered 4 findings/1 Blocker and returned 13 findings/2
Blockers. The author verified each finding rather than accepting it
wholesale. Successive follow-up passes narrowed the residual set to three
Should-fix items and one Nit; the author addressed them, and the final pass
found only this provenance wording and a transient lockfile-staging gap.
The child left `F01` registration unconfirmed; the author's
`cargo nextest list -p scenarios_panel --all-features` confirmed the moved
and split tests as independently registered top-level cases. The child did
not independently rerun the runtime tests.

| Finding | Disposition in this pass |
|---|---|
| F01 nested GPUI test | Moved `delete_event_confirmation_refuses_a_different_project` to module scope; nextest now lists it and it passes independently |
| F02 silent no-invoker mutation | Mutation and linked-task paths set visible `mutation_error`/`fetch_error`, clear `submitting`, and notify; the regression test requires `NOT_WIRED_MESSAGE` |
| F03 bundled independent cases | Split scenarios effects into six top-level tests and experimentation fitness cases into two; the bridge split is present in the concurrent `gemba_walk_board_real_tests.rs` rename, and the kata split shares a concurrent file (neither is claimed by this commit) |
| F04 success oracle accepted a raw error | `InvokeExpectation::Success` rejects known and unknown error envelopes before unwrap; three synthetic controls plus a real panel-fake success consumer cover it |
| F05 duplicated task-queue fixture | `install_task_queue` lives once in `hkask_tool_invoker::test_support`; panel copies and their now-unused `futures` dev-dependencies are removed, with `futures` optional behind `test-support` |
| F06 tests mirrored policy | Kanban retry and stale-selection tests call production `should_retry_mutation` and `selection_is_stale` directly |
| F07 GPUI had no PR lane | `panel-tests` runs a separate `gpui --lib --all-features` step; `actionlint` passes |
| F08 stale crossref status | §7.2/§7.3 now record the committed `listen` → `listening` repair, not a red gate |
| F09 author/chunk drift | Ham Vocke is credited; Feathers uses `:42`; the postcondition shape is labeled local design inference |
| F10 false Rust-book gap | Exact `:2834` corpus anchor recorded in the pattern register and §3.2; the gap list is corrected |
| F11 unsupported deletion claim | Deletion test names only actual `test_support` consumers; media/nostr are prospective |
| F12 line count | Historical manifest names `contract.rs` 409 lines and the 1,007-line document at `a885a96ae3` |
| F13 push wording | “main-branch pushes and pull requests” matches the workflow trigger |

Targeted evidence on the resulting owned code:

| Command | Observed result |
|---|---|
| `cargo test --locked -p scenarios_panel --lib` | **38 passed**, including the independently listed former nested case and the real success-oracle consumer |
| `cargo test --locked -p kanban_panel --lib` | 48 passed |
| `cargo test --locked -p hkask-tool-invoker --lib` | 16 passed |
| `cargo test --locked -p hkask-mcp-experimentation --test tool_behavior` | 45 passed |
| `cargo test --locked -p hkask-mcp-kata-kanban --test board_import_done_gate` | 4 passed in the shared tree (includes concurrent gemba-walk edits) |
| `cargo nextest list -p scenarios_panel --all-features` | `delete_event_confirmation_refuses_a_different_project` and the six split effect tests are independently listed |
| `GITHUB_ACTIONS=1 ./script/clippy -p hkask-tool-invoker` | exit 0 |
| `GITHUB_ACTIONS=1 ./script/clippy -p kanban_panel -p scenarios_panel -p hkask-mcp-experimentation` | exit 0 |
| Targeted `rustfmt --check`, `actionlint`, `check-actions-pinned.sh`, `git diff --check` | pass |

The combined panel and GPUI runs were then executed successfully:

| Command | Observed result |
|---|---|
| `ZED_HEADLESS=1 cargo nextest run -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel -p hkask-tool-invoker -p hkask-panel-ui --lib --all-features --no-fail-fast --no-tests auto` | **368 passed**, 0 skipped |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features --no-fail-fast --no-tests auto` | **1503 passed**, 7 skipped |
| `bash kask/scripts/test --summary-json /tmp/zk-mistral-final-kask-last.json` | **4758 passed** (1 leaky), 5 skipped, exit 0 |

Earlier full-kask attempts stopped in compilation because concurrent
`hkask-mcp-curator` edits left the tree inconsistent — first
constant/partial-move errors, then `McpToolError::kind()` calls after the
error API changed. Those edits settled before the final run above; they
were never modified by this thread. The bridge test was concurrently
renamed to `gemba_walk_board_real_tests.rs`; its split cases are present in
the shared tree but are not in this thread's commit. The documentation
gates remain affected by the concurrent new document and kask-bridge
rename, so their final full-tree state is recorded separately rather than
claimed from this thread's subset.

### 7.8 Residual follow-up: GPUI load, media strangler, and shared-tree gates

- **GPUI heavy oracles.** The scroll-layer oracle family now has a
  300-second per-test nextest override in `.config/nextest.toml` with the
  measured runtimes (33.946s frames, 47.177s accessibility, 50.709s list
  frames, 54.938s incremental frames) and the 60-second timeouts observed
  under parallel load. Coverage is unchanged. Three full GPUI runs then
  passed 1503/1503 with 7 skipped.
- **GPUI action timing.** The retry loop stopped on any sample and then
  asserted its duration, so a short sample ended the retry before the
  assertion. It now retries until a timing of at least `SLOW_ACTION`
  appears; three short samples still fail. The targeted test passed 100/100
  isolated runs, and the three full GPUI runs above passed. Temporary
  `ACTION_TRACE` instrumentation used during diagnosis was accidentally
  swept into concurrent commit `93aad93f0f`; this change removes it.
- **Media strangler slice.** `JobListInvoker` is deleted. The test uses
  `FakeToolInvoker::with_responder`, preserving the server/tool/argument
  assertions, with a fresh `ScopedToolInvoker` per request (the first
  attempt deadlocked by nesting a non-reentrant guard). `media_panel`
  passed 154/154 and scoped clippy; the combined panel lane passed 368/368.
- **Duplication ratchet.** A controlled scan replacing this thread's `.rs`
  paths with their pre-thread blobs also read 4244 clusters against
  baseline 4240, so the breach is not attributed to this thread and the
  baseline was not bumped. The shared tree must be re-measured when the
  concurrent changes settle.
- **Docs and reference gaps.** Full documentation gates remain affected by
  concurrent new documents and the kask-bridge rename. `contract test`,
  `integration test`, and `test fixture` remain unmatched with no ontology
  concept and require operator rulings. GPUI test-macro and
  LLM-evaluation corpus gaps remain explicit; no private source was
  substituted.

Validation commands for this follow-up:

| Command | Observed result |
|---|---|
| `ZED_HEADLESS=1 cargo nextest run -p media_panel --lib --all-features` | **154 passed** |
| `GITHUB_ACTIONS=1 ./script/clippy -p media_panel` | exit 0 |
| Combined panel nextest command in §7.6 | **368 passed** |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features` (three runs) | **1503 passed**, 7 skipped each |
| Isolated action-timing test, 100 runs | 100/100 passed |

### 7.9 Post-merge continuation: CI lane and media strangler completion

`main` is at `208924e64ff6330e1dad2c084ee2598c0691a761`, which contains
all five thread commits. GitHub Actions run 50516534727 completed the
`panel-tests` job successfully; the same run's `check`, `gate-selftests`,
and `kask-tests` jobs failed on unrelated gate/test issues, so the whole
workflow is not claimed green.

The media strangler slice is complete: `JobListInvoker`, `GalleryPageInvoker`,
and `ScriptedInvoker` are deleted, no direct `set_tool_invoker` remains in
the media test module, and the shared fake preserves each fake's
server/tool/argument assertions. `INVOKER_TEST_LOCK` remains because it
serializes ambient cross-test calls beyond the invoker overrides.

| Command | Observed result |
|---|---|
| `ZED_HEADLESS=1 cargo nextest run -p media_panel --lib --all-features --no-fail-fast --no-tests auto` | **154 passed** |
| `GITHUB_ACTIONS=1 ./script/clippy -p media_panel` | exit 0 |
| Combined panel nextest command | **368 passed** |
| GitHub `panel-tests` job, run 50516534727 | **success** |

Remaining CI failures on that run were: `check` (test-contract freshness,
cargo-deny advisories, duplication ratchet), `gate-selftests` (Lean
toolchain, primitives, skill-review instruments), and `kask-tests`
(`pinned_gate_forms_resolve_every_symbol` and
`foreground_stall_does_not_suspend_visible_playback`). They are outside
the thread's media/harness edits and are not hidden by the successful
panel lane.

### 7.10 Gate repair and push boundary

The remaining gate failures were reduced to three mechanical repairs:
`skill-maintenance` now declares an inline env schema the pinned-form parser
can bind, the curated retirement record includes `algedonic-review` after
the Gemba Walk rename, and the Lean installer selftest removes both plain
and guarded call-site spellings while matching the gate's current failure
text. `pinned_gate_forms_resolve_every_symbol`,
`check-primitives-selftest.sh`, `check-skill-review-instruments-selftest.sh`,
`check-lean-toolchain-selftest.sh`, `check-test-contract-freshness.sh`,
`check-skill-crossrefs.sh`, and the docs gates pass locally. The curator
contract hash was refreshed only after matching the historical source blob
and confirming that the sole change was a rename comment.

GitHub Actions run 50523745697 on `main` completed `panel-tests`,
`zed-check`, and `lean-spec-pins` successfully; the overall run still fails
`check` (cargo-deny advisories and the 4251-cluster duplication baseline),
`gate-selftests`, and two kask tests that pass locally after the repairs
above. The duplication count with this thread's `.rs` paths replaced by
pre-thread blobs was 4261, so the 4251 breach is attributed to concurrent
files and the baseline was not bumped.

The normal push then reached only one blocker: the pre-push hook evaluates
an export of the commit, and 14 `@sym` citations in
`skills-and-composition.md` and `loop-register.md` resolve against the
working tree's uncommitted `crates/zed/src/main.rs` but not against the
committed export. The local gate passes because those concurrent edits are
present; the export cannot see them. The two docs and `crates/zed/src/main.rs`
are left for their owning session. The operator choices are to wait for
that work to commit and push normally, or explicitly authorize `--no-verify`
for this known concurrent-only drift.

Validation after the repairs:

| Command | Observed result |
|---|---|
| `bash kask/scripts/test --summary-json /tmp/zk-residual2-kask-final.json` | **4773 passed**, 5 skipped, exit 0 |
| Combined panel nextest command | **368 passed** |
| `check-primitives-selftest.sh`, `check-skill-review-instruments-selftest.sh`, `check-lean-toolchain-selftest.sh`, `check-test-contract-freshness.sh`, `check-skill-crossrefs.sh` | pass |
| Docs gates (`check-docs-count-gate.sh`, citations, drift, anchors) | pass in the working tree |
| `pinned_gate_forms_resolve_every_symbol` | 1 passed |
| GitHub run 50523745697 `panel-tests`, `zed-check`, `lean-spec-pins` | success |

### 7.11 Parallel hardening: gate evidence, timing identity, and audio serialization

- **Gate evidence.** `kask/scripts/gate-result.sh` runs one gate and
  appends `{gate, command, status, exit_code, duration_ms, recorded_at}`
  to a JSONL file without changing the gate's exit status. Attribution
  failures are surfaced but never replace that status. The selftest pins
  pass/fail propagation, exit 42, argument preservation, JSONL validity,
  and jq/append failure. The `check` job now invokes the wrapper for every
  gate, writes a step summary, and uploads `kask-gate-results.jsonl`;
  `actionlint` and `check-actions-pinned.sh` pass. This is the first slice
  of per-gate attribution, not a claim that the workflow is green.
- **Action timing identity.** `ActionStatistics` no longer keeps one global
  `running` slot. `WindowProfiler` passes its `WindowId`, and the profiler
  stores/removes in-flight `(window, action, start)` tuples, so nested and
  cross-window interleavings keep their own timings. Four deterministic
  unit tests cover nested actions, interleaved windows, `take()`
  preserving in-flight entries, and per-window cancellation. Dropping a
  window purges its abandoned in-flight entries so a panic cannot leave
  phantom hang timings. The action-timing regression test now retries only
  for a sample meeting its assertion. The full GPUI suite passed
  1507/1507 (7 skipped), and the targeted action test passed 100/100 in an
  earlier isolated run.
- **Audio-device serialization.** The remaining kask failure was
  `playback_clock_freezes_when_audio_queue_starves`: nextest runs tests in
  separate processes, so the in-process `GLOBAL_TEST_LOCK` cannot serialize
  access to the output device. Both nextest profiles now assign
  `hkask-media-widget`, `media_panel`, and `nostr_panel` to the
  single-threaded `audio-device-tests` group. The stall test controls the
  heartbeat age and delayed tick directly, delivers a real window draw,
  and uses a bounded relative-progress assertion instead of fixed sleeps.
  The full kask suite passed 4777/4777 (5 skipped).
- **Duplication disposition.** The ratchet remains red at 4254 clusters
  against baseline 4240. A baseline scan of `ff59dff52a` over the same
  scan-set shape read 4239; the pair-count diff is +26/-11 file-pair clone
  counts. Replacing this thread's `.rs` paths with their pre-thread blobs
  read 4261, so this thread is net -7 in the controlled comparison. The
  baseline was **not** refreshed; the remaining pairs belong to concurrent
  Ardia/media/memory/skill work and need their owners' consolidation or an
  operator-approved baseline decision.

Validation commands for this follow-up:

| Command | Observed result |
|---|---|
| `bash kask/scripts/check-gate-result-selftest.sh` | pass, including exit 42 and attribution-failure cases |
| `actionlint .github/workflows/kask-invariants.yml`; `check-actions-pinned.sh` | pass; 24 SHA-pinned actions |
| `cargo check -p gpui`; `cargo test -p gpui --lib --no-run` | pass; non-`profiler` build and test compile |
| `cargo test -p gpui --lib --all-features profiler::actions::tests` | 4 passed |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features --no-fail-fast --no-tests auto` | **1507 passed**, 7 skipped |
| Isolated action-timing test, 100 runs | 100/100 passed |
| `ZED_HEADLESS=1 cargo test -p hkask-media-widget --lib --all-features` | **115 passed**, 1 ignored |
| `cargo test -p hkask-media-widget --lib --no-default-features --no-run` | compiles; two pre-existing dead-code warnings |
| `ZED_HEADLESS=1 cargo nextest run -p kanban_panel -p scenarios_panel -p media_panel -p nostr_panel -p hkask-tool-invoker -p hkask-panel-ui --lib --all-features --no-fail-fast --no-tests auto` | **368 passed** |
| `bash kask/scripts/test --summary-json /tmp/zk-review-kask.json` | **4777 passed**, 5 skipped |
| `bash kask/scripts/check-duplication-ratchet.sh` | **FAIL — 4254 > 4240**, attribution recorded above; baseline unchanged |

### 7.12 Decoupled review: findings adjudicated and repaired

A read-only decoupled review ran through `spawn_agent` with the explicit
`openrouter/mistralai/mistral-5-flash` model override. It returned 2
Blockers, 7 Should-fix findings, 1 Nit, and 1 FYI. Each finding was then
checked against source and the compiler; static claims were not treated as
runtime evidence. The review was cross-model and decoupled, but it did not
run cargo or playback, so the dispositions below carry their own oracles.

| Finding | Disposition |
|---|---|
| Non-`profiler` GPUI build could not resolve `WindowId` | Confirmed with `cargo check -p gpui`. `WindowId` is now unconditional, non-`profiler` method arities match the new API, and the profiler-only tests are cfg-gated. Both the default build and test compile pass. |
| The audio pump target moved with the live consumed counter | Fixed by computing the high-water mark once per `pump_until` call. `pump_target_is_fixed_for_one_snapshot` pins the arithmetic. An end-to-end fast-sink playback reproduction was not run; the test is arithmetic evidence, not a playback benchmark. |
| Video-only tests failed the no-`video` test build | `clock_rebase_preserves_and_clears_wall_debt`, the starvation test, and the `AudioClock` test now carry `#[cfg(feature = "video")]`. The no-default-features test build compiles; two pre-existing dead-code warnings remain. |
| JSONL attribution failure replaced the gate status | The wrapper now warns, emits a GitHub error annotation under Actions, and exits with the gate's original status. The selftest covers exit 42, a fake failing `jq`, and an append target that is a directory. |
| The audio-device group omitted panel packages that can seek media | The default and kask profiles now include `hkask-media-widget`, `media_panel`, and `nostr_panel` in `audio-device-tests`. The combined panel lane passes 368/368. |
| Abandoned action entries could outlive a panicked handler | `ActionStatistics::cancel_running_actions` purges a window's entries, and `WindowProfiler::drop` calls it. A unit test pins per-window cancellation. A caught panic that leaves the same window alive can still leave an entry until teardown; this is residual risk. |
| Presentation surfaces could exceed known duration | `VideoPlayer::presentation_position` bounds snapshots, transport state, benchmark snapshots, labels, and trim marks when duration is known; decode keeps the raw clock. Unknown duration remains unbounded. A unit test pins both branches. |
| The stall test used fixed 400ms/500ms sleeps | The test now sets heartbeat age and delayed-tick delta explicitly, asserts the real draw refreshed the heartbeat, and waits on bounded relative progress. Real worker/audio timing remains in that progress wait; deterministic device timing is not claimed. |
| Starvation samples were taken at different times | The queue sample is taken before the position baseline and no pump runs between them, keeping the bound conservative. The real-device dependency remains explicit. |
| A profiler comment described the removed single slot | Updated to describe window-keyed in-flight entries. |

The first CI run of the landed change (run 50548902913) exposed a bad
test premise rather than a clock defect. The ALSA null sink can consume
ahead of wall time, so after the queue drains the lower candidate may
advance while wall catches up by the audio lead before freezing. The
previous assertion required the advance to fit the measured queue, which
was zero, and failed at 291ms. The starvation test now bounds catch-up by
`AUDIO_LEAD + 100ms` inside a 500ms starvation window; a free-running wall
clock still exceeds that bound. The same run passed `gate-selftests`,
`lean-spec-pins`, `zed-check`, and `panel-tests`; `check` failed on the
known duplication ratchet. The follow-up run 50568551820 passed the
corrected canonical `kask-tests` runner step; the job was then cancelled
at its 60-minute cap during the later registry-checks step, after clippy
and the 4777-test suite had passed. Its `gate-selftests` job failed one
unrelated memory-invariants selftest that passes locally. Its `check` job
again failed only the duplication gate: the 55-row gate-result artifact
records `Duplication ratchet` as the sole failing gate. `panel-tests`,
`zed-check`, and `lean-spec-pins` passed again.

Validation evidence for this review pass:

| Command | Observed result |
|---|---|
| `cargo check -p gpui`; `cargo test -p gpui --lib --no-run` | pass; default non-`profiler` configurations |
| `cargo test -p gpui --lib --all-features profiler::actions::tests` | **4 passed** |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features --no-fail-fast --no-tests auto` | **1507 passed**, 7 skipped |
| `cargo test -p hkask-media-widget --lib --all-features clock` | **9 passed**, including the starvation test |
| `cargo test -p hkask-media-widget --lib --all-features pump_target` | **1 passed** |
| `cargo test -p hkask-media-widget --lib --all-features presentation_position` | **1 passed** |
| `ZED_HEADLESS=1 cargo test -q -p hkask-media-widget --lib --all-features foreground_stall_does_not_suspend_visible_playback` | **1 passed** |
| `ALSA_CONFIG_PATH=/tmp/zk-asound-null.conf ZED_HEADLESS=1 cargo test -q -p hkask-media-widget --lib --all-features playback_clock_freezes_when_audio_queue_starves` (5 runs) | **5/5 passed** under the CI null-sink configuration |
| Same starvation test without `ALSA_CONFIG_PATH` (3 runs) | **3/3 passed** |
| `ZED_HEADLESS=1 cargo test -p hkask-media-widget --lib --all-features` | **115 passed**, 1 ignored |
| `cargo test -p hkask-media-widget --lib --no-default-features --no-run` | compiles; two pre-existing dead-code warnings |
| `bash kask/scripts/check-gate-result-selftest.sh`; `shellcheck kask/scripts/gate-result.sh kask/scripts/check-gate-result-selftest.sh` | pass |
| `GITHUB_ACTIONS=1 ./script/clippy -p hkask-media-widget`; `./script/clippy -p nostr_panel` | exit 0 |
| `GITHUB_ACTIONS=1 ./script/clippy -p gpui` | **FAIL — 118 pre-existing warnings** under `--all-targets --all-features`; no diagnostic names a changed hunk except `profiler.rs:280`, whose `let_and_return` predates this change |
| `bash kask/scripts/test --summary-json /tmp/zk-review-kask.json` | **4777 passed**, 5 skipped (first run; one later CI null-sink assertion failure corrected as described above) |
| `bash kask/scripts/test --summary-json /tmp/zk-review-kask-2.json` | **4777 passed**, 5 skipped after the starvation-test correction |
| GitHub run 50568551820 `kask-tests` canonical runner step | **4777 passed**, 5 skipped; job later cancelled at the 60-minute cap in registry checks |
| GitHub run 50568551820 gate-result artifact | 55 rows; sole failure `Duplication ratchet` exit 1 |
| Combined panel nextest command | **368 passed** |
| `bash kask/scripts/check-duplication-ratchet.sh` | **FAIL — 4254 > 4240**; baseline unchanged |

### 7.13 Kanban-widget migration and PR lane observations

The kanban-widget strangler slice is implemented on branch
`test/kanban-widget-strangler` (PR #2): the three local invokers,
`InvokerGuard`, and `GLOBAL_TEST_LOCK` are deleted. `FakeToolInvoker` now
supplies the responder, response queue, and task queue; `ScopedToolInvoker`
supplies serialization and restoration. The widget suite passes 61/61 and
scoped clippy exits 0. The migration is net −95 lines.

PR run 50575353744 supplied the first `pull_request`-triggered observation:
the panel state/action/render lane passed 368/368, but the GPUI step timed
out `incremental_accessibility_trees_match_trees_built_from_scratch` at
60s. That oracle is distinct from the already-covered
`accessibility_trees_built_through_scroll_layers_match_trees_built_without`
and measured 25.040s locally. It is now in the 300s override and passed a
fresh isolated run in 41.127s. The same PR run's `check` job still failed
only the duplication gate; its `kask-tests` job was cancelled when the
superseding branch push replaced it, not by the 60-minute cap. The
`kask-tests` timeout is now 90 minutes because a cold-cache run's clippy +
canonical suite + registry checks exceeded 60 minutes after the tests had
passed. PR run 50577059711 then verified both changes: `panel-tests` passed
368/368 and 1507/1507 (the incremental accessibility oracle in 28.495s),
`gate-selftests` passed, and `kask-tests` passed in 73 minutes after the
90-minute cap allowed the registry tail to finish. Its `check` job failed
only the duplication gate at 4252 clusters against baseline 4240, and the
baseline is not bumped without owner consolidation or an operator ruling.

| Command | Observed result |
|---|---|
| `ZED_HEADLESS=1 cargo nextest run -p hkask-kanban-widget --lib --all-features --no-fail-fast --no-tests auto` | **61 passed** |
| `GITHUB_ACTIONS=1 ./script/clippy -p hkask-kanban-widget` | exit 0 |
| `ZED_HEADLESS=1 cargo nextest run -p gpui --lib --all-features -E 'test(incremental_accessibility_trees_match_trees_built_from_scratch)'` | **1 passed**, 41.127s under the 300s override |
| PR run 50575353744 panel state/action/render lane | **368 passed** |
| PR run 50575353744 GPUI step | 1506 passed, **1 timed out** at 60s; oracle added to the 300s override |
| PR run 50575353744 gate-result artifact | 55 rows; sole failure `Duplication ratchet` |
| PR run 50577059711 `panel-tests` | **368 passed** panel; **1507 passed**, 7 skipped GPUI |
| PR run 50577059711 `kask-tests` | **success in 73 min**: clippy, 4777-test suite, registry checks, MCP pins/reconnect, test evidence, principle constraints, primitive registry |
| PR run 50577059711 `gate-selftests`, `lean-spec-pins` | success |
| PR run 50577059711 `check` | **FAIL — 4252 > 4240**, sole failing gate; artifact has 55 rows |

### 7.14 Duplication-ratchet consolidation

The ratchet was 4252 on the merged PR branch and 4254 on `main` against
baseline 4240. The consolidation stayed inside this thread's test files
and did not touch concurrent dirty work:

- `hkask-kanban-widget/src/view.rs`: local widget/body/stage/confirm/detail
  helpers removed all 14 self-clones while preserving the 61 tests.
- `nostr_panel/src/nostr_viewer/tests.rs`: shared settings/theme setup,
  `ViewerHost`, the photo fixture, relay reads, tracker fixtures, and the
  publish-action dispatcher removed all 13 self-clones while preserving
  the 109 tests.
- `media_panel/src/media_viewer/viewer_layout_tests.rs`: shared transcript
  state/words/events fixtures and interaction setup reduced 25
  self-clones to 11 while preserving the 154 tests.

Local jscpd runs over the shared working tree read 4278 before and 4225
after. That tree carries concurrent edits, so those raw numbers are not
the gate reading; the attributable reduction is 37 clone pairs in the
three owned files (14 kanban, 9 nostr, 14 media-panel). CI first measured
**4220**, but that low reading did not reproduce on the next commit;
run 50586463343 measured **4247**. The additional media-panel consolidation followed that run. PR run
50588607816 then measured **4225** on the clean tree and the `check` job
passed, including the repaired pin gate. The baseline stays 4240; it was
not bumped to manufacture the pass, and the below-baseline margin is left
as regression headroom.

That run also exposed a pin-gate defect: it treated the fork's own PR
merge as an upstream sync and demanded a scan base on the fork's branch,
which would have collapsed the scan set to `kask/`. `check-duplication-pin.sh`
now skips GitHub PR merges whose first parent is an ancestor of their
second parent — the fork-local topology — while custom-message merges stay
fail-closed. The selftest covers both. The pin remains the real upstream
base `7abc5cfe5b`; the scan set and baseline are unchanged.

| Command | Observed result |
|---|---|
| `ZED_HEADLESS=1 cargo nextest run -p hkask-kanban-widget --lib --all-features --no-fail-fast --no-tests auto` | **61 passed** |
| `ZED_HEADLESS=1 cargo nextest run -p nostr_panel --lib --all-features --no-fail-fast --no-tests auto` | **109 passed** |
| `GITHUB_ACTIONS=1 ./script/clippy -p hkask-kanban-widget -p nostr_panel` | exit 0 |
| Combined panel nextest command | **368 passed** |
| Local jscpd 5.4.0, shared working tree, before/after | 4278 → 4225; concurrent edits present, not the clean gate reading |
| PR run 50585320122 duplication ratchet | **4220 clusters**; did not reproduce on the next head |
| PR run 50586463343 duplication ratchet | **4247 clusters**; pin gate passed after the fork-merge fix |
| PR run 50588607816 `check` job | **success**; ratchet **4225 clusters** against baseline 4240, pin current |
| `bash kask/scripts/check-duplication-pin-selftest.sh` | 9 cases pass, including fork-local PR skip and custom-merge fail-closed |
| `shellcheck kask/scripts/check-duplication-pin.sh kask/scripts/check-duplication-pin-selftest.sh` | pass |
| `ZED_HEADLESS=1 cargo nextest run -p media_panel --lib --all-features --no-fail-fast --no-tests auto` | **154 passed** |
| `GITHUB_ACTIONS=1 ./script/clippy -p media_panel` | exit 0 |

## 8. Residual gaps, operator decisions, and next action

### 8.1 Reference-model and ontology rulings requested

1. `onto_anchor("contract test")`, `onto_anchor("integration test")`, and
   `onto_anchor("test fixture")` are unmatched under the current resolver.
   Request derived-registry rulings with the published identities/authorities
   (Vocke for contract-test guidance; Rust book for integration test; xUnit
   test-fixture terminology for fixture). No private definition or no-match
   concept is used in the meantime.
2. `zk-ref-open` did not yield direct models for the GPUI test macro, the
   LLM test-generation survey, SWE-Bench Pro, or the OpenAI contamination
   analysis. These are marked `unanchored_in_zk_ref_open` and are research
   evidence only. Request corpus additions before promoting any of them to
   a shared standard. The Rust book's integration-test organization is now
   anchored at `:2834` and is no longer a gap.
3. The Fagan corpus row is a Wikipedia carrier, not the primary paper. The
   primary DOI was resolved independently; a corpus replacement would
   remove the carrier dependency.

### 8.2 Remaining test/CI gaps

1. **PR-visible panel/GPUI lanes — implemented and measured.**
   `panel-tests` runs on main-branch pushes and pull requests with a
   60-minute budget, the `script/linux` dependency set, the panel command,
   and a separate `gpui` step. GitHub Actions run 50516534727 (main push)
   completed `panel-tests` successfully. PR #2 produced the first
   `pull_request`-triggered observations (runs 50575353744 and
   50577059711): the panel state/action/render lane passed, and the second
   run passed the GPUI step after the incremental-accessibility oracle
   override. The five panel-only packages were removed from the
   main-only `zed-check` command so they are not run twice; `media_panel`
   remains in its original zed-seam lane as well as the comprehensive panel
   lane. `actionlint` and `check-actions-pinned.sh` pass locally.
2. **Unmigrated MCP suites.** Media, corpus, nostr-client, research, and
   scenarios have substantial in-crate or specialized suites. They were
   deliberately not rewritten; migrate only when the shared primitive
   removes a real duplication.
3. **`kask_bridge::Recorder`.** Retained as a board-specific adapter. A
   future slice may express it through `FakeToolInvoker` if its JSON reply
   semantics can be preserved without an adapter.
4. **Unrun operator checkpoints.** D141 live quit, D144 engine-hosted page
   load/persistence, and D138's offline compactor command remain operator
   checkpoints, not claimed passes.
5. **CI job capacity.** The `kask-tests` 60-minute cap cancelled the job
   after clippy and the canonical suite had passed but before the registry
   tail finished. The cap is now 90 minutes; PR run 50577059711 completed
   the job successfully in 73 minutes. The prior `gate-selftests` MI-9
   failure did not reproduce locally or on the rerun PR job.

### 8.3 Strangler-fig and dead-code retirement plan

The shared harness is now the default for new contract tests. Retirement is
a separate, bounded migration: keep the old helper until the replacement
slice is green, then delete the old code and any dependency that existed only
for it in that same slice. Do not leave a compatibility wrapper without a
consumer.

| Slice | Current local code | Replacement and deletion step | Gate before deleting |
|---|---|---|---|
| Media-panel invokers — complete | `JobListInvoker`, `GalleryPageInvoker`, and `ScriptedInvoker` are deleted; no `ToolInvoker` impl or direct `set_tool_invoker` remains in `crates/media_panel/src/media_viewer/tests.rs` | All three use `FakeToolInvoker` responders that preserve their server/tool/argument assertions. `install_scripted_invoker` now returns a `ScopedToolInvoker`; tests that install more than once scope each guard so the non-reentrant lock drops between installs. `INVOKER_TEST_LOCK` remains for the suite's ambient cross-test serialization. | `cargo nextest run -p media_panel --lib --all-features` — 154 passed; scoped clippy; combined panel lane — 368 passed |
| Nostr-panel invokers — complete | `FakePublishInvoker`, `FakeToolRouter`, and `RecordingNutzapInvoker` are deleted; no direct `set_tool_invoker` remains in the nostr-panel tests | All three use `FakeToolInvoker::with_responder` with RAII `install()`: publish receipts still mutate per action, cache/fetch/ingest routing keeps tool/argument assertions, nutzap settlement stays `Interrupted` with the retry idempotency-key assertion, and the reentrancy test still asserts zero calls. A `test-support` dev-dependency enables the shared fake. | `cargo nextest run -p nostr_panel --lib --all-features` — 109 passed; scoped clippy exit 0; combined panel lane — 368 passed |
| Kanban widget invokers — complete | `MockToolInvoker`, `ScriptedMoveInvoker`, `PendingInvoker`, `InvokerGuard`, and `GLOBAL_TEST_LOCK` are deleted; no local `ToolInvoker` impl or direct `set_tool_invoker` remains in `crates/hkask-kanban-widget/src/view.rs` | `empty_responder()` uses `FakeToolInvoker::with_responder`, `wire_move_responses` uses `with_responses`, and the never-resolving dispatch uses `with_tasks`. `ScopedToolInvoker` supplies serialization and restoration. Move-controller call ordering, server/tool/argument assertions, and stale-response tests remain. | `cargo nextest run -p hkask-kanban-widget --lib --all-features` — 61 passed; scoped clippy exit 0; combined panel lane — 368 passed |
| Bridge board recorder | `kask/crates/kask_bridge/src/gemba_walk_board.rs::tests::Recorder` | If the board tests can express their JSON replies as `FakeToolInvoker` responses without losing `names()`/call assertions, migrate them and delete `Recorder`; otherwise retain the adapter with this reason recorded. Do not force the migration. | `bash kask/scripts/test -p kask_bridge`; `RealKanbanInvoker` typed-kind test remains green |
| MCP specialized fakes | In-crate fakes in media, corpus, research, nostr-client, and scenarios suites | Audit for duplicated response-only behavior. Migrate only a slice whose domain assertions remain local; leave media/OCR/network fakes local when the generic fake would erase their meaning. Remove their old helper only in the same green slice. | Affected server suite, `check-mcp-tool-tests.sh`, `check-duplication-ratchet.sh`, and clippy |
| Shared harness surface | `hkask-mcp-test-support` and `hkask-tool-invoker::test_support` | After each migration, search every public helper and test-only feature. Remove unused helpers, `test-support` feature edges, and dev-dependencies; keep the negative controls that make the shared oracle falsifiable. | `rg` consumer census, `./script/clippy` on consumers, `cargo machete`, and the affected suites |

For every slice, record the current marker count, the assertions/postconditions
being carried forward, the exact command evidence, and the deleted symbols in
the PDCA ledger. A migration that cannot preserve an assertion is `revise` or
`revert`, not permission to weaken it. A slice whose replacement is green but
whose old helper remains is incomplete under P5.5.

### 8.4 Skill-improvement proposals

No skill or control-logic proposal is filed. The work produced no measured
scaffold experiment and changed no skill. One candidate for a future
`skill-maintenance`/`self-improvement` cycle is to teach
`kask/scripts/check-mcp-tool-tests.sh` about generated contract tests so the
`Parameters(` heuristic can eventually be retired; this is unnecessary
while migrated call sites still carry the literal token, and no efficacy
claim is made for it.

### 8.5 Next bounded action

The `panel-tests` job passed on the `main` push (run 50516534727) and on
PR #2 (run 50577059711), which also passed `kask-tests` in 73 minutes.
The media-panel, nostr-panel, and kanban-widget strangler slices are
complete: `JobListInvoker`, `GalleryPageInvoker`, `ScriptedInvoker`,
`FakePublishInvoker`, `FakeToolRouter`, `RecordingNutzapInvoker`,
`MockToolInvoker`, `ScriptedMoveInvoker`, `PendingInvoker`,
`InvokerGuard`, and `GLOBAL_TEST_LOCK` are deleted. PR #2 is merged at
`db493b65ac0d2c95e14f40f55abd72c2e4488096`.

The duplication ratchet now measures 4225 on PR #3, below the unchanged
baseline 4240, and the `check` job passes with the real upstream scan
base. The 4220 reading on an earlier PR head did not reproduce and is not
the claimed result. PR #3 carries the ratchet consolidation and awaits
its final docs run and merge decision. Next audit the bridge recorder and
MCP specialized fakes, or pause here if the operator prefers the
remaining CI work first.
