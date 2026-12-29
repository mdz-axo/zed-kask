---
title: "MCP Server Registry — Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "0.50.3"
status: "Active"
domain: "Composition"
mds_categories: [composition, domain]
---

# MCP Server Registry

**Diataxis type:** Reference · **Status:** Active (v0.50.3)

| Need | Section |
| --- | --- |
| 13 workspace servers + 279 tool counts | [Server Catalog](#server-catalog) |
| External Ardia browser server & installer contract | [External built-in executables](#external-built-in-executables) |
| Native (non-MCP) debugger, proof, and anchoring instruments | [Native agent instruments](#native-agent-instruments) |
| Per-server `tool_surface_pin!` sites | [Count verification](#count-verification-unified-2026-10-05-re-verified-2026-12-26) |
| Shared bootstrap, identity, dispatch, and governance patterns | [Common Patterns](#common-patterns) |
| Mandatory `Parameters<T>` contract-test standard | [Testing standard](#testing-standard) |
| Superforecasting / `hkask-forecast` / Scenarios stack | [The Forecasting Stack](#the-forecasting-stack-three-layer-architecture) |

> Built-in MCP servers shipped with hKask and launched by the in-process governed
> `McpRuntime` as child processes over stdio (D3 — single spawn authority since 2026-08-29; kask
> servers are not registered with zed's per-project `ContextServerStore`). Each server is a thin surface over domain crates. The binary
> entrypoint (`src/main.rs`) is a one-line `#[tokio::main]` wrapper around `<crate>::run()`; the
> library root exposes `pub async fn run()` that calls `hkask_mcp_server::run_server(name,
> version, factory, credentials)`, where `factory` receives a `ServerContext` and constructs the
> server struct. (The `McpRuntime` that dispatches and meters tool calls runs
> in-process; the MCP servers themselves are child processes over stdio.)
>
> **Hosting note (v0.32.2):** hKask runs in-process inside zed-kask. The standalone `kask mcp start
> <id>` and `kask serve` CLI surfaces have been **deleted**. The `BUILT_IN_MCP_SERVERS` constant in
> `kask/crates/kask_bridge/src/mcp_servers/catalog.rs` enumerates 14 built-ins: 13 workspace-built servers and one externally packaged executable (`ardia`).

## Server Catalog

13 workspace-built MCP servers carry **279 registered tools** across those servers (all rows reconciled against the live `tool_surface_pin!` tests — every workspace server pins its exact count and generated tool-name set; unified by `ede1ba0ca8`, CI-gated by `kask/scripts/check-mcp-registration.sh`). One additional external built-in is listed below; its tool surface is discovered at runtime rather than counted in the workspace total. `KaskMcpSettings::default()` sets `load_default: true`, so the 13 workspace built-ins auto-load unless the operator disables the fleet or an individual server. External Ardia is a separate 14th built-in, not a workspace member, and also loads by default: `kask.mcp.overrides["ardia"] = false` turns it off, and `load_default: false` disables the whole fleet (`kask/crates/kask_bridge/src/settings.rs`, `KaskMcpSettings::server_loaded`; 14-entry `BUILT_IN_MCP_SERVERS` at `kask/crates/kask_bridge/src/mcp_servers/catalog.rs`; external roster at `kask/scripts/build/mcp-servers-external.txt`).

| Server | Crate | Purpose | Tools |
|--------|-------|---------|------:|
| [Corpus](corpus.md) | `kask/mcp-servers/hkask-mcp-corpus` | Corpus gathering, document processing, QA generation, style replicas | 20 |
| [Curator](curator.md) | `kask/mcp-servers/hkask-mcp-curator` | Curator agent metacognition (memory, regulation query, algedonic signals, skill-use issue reporting) | 19 |
| [Experimentation](experimentation.md) | `kask/mcp-servers/hkask-mcp-experimentation` | Experiment registry for the sharded experimentation program: registered experiments with pre-registered predictions, variant lineages, fitness records (caller-asserted report references), selection fossils | 10 |
| [Kata Kanban](kata-kanban.md) | `kask/mcp-servers/hkask-mcp-kata-kanban` | Toyota Kata task boards (including offline NIP-100 export/import behind a privacy/path leak gate and service-seam `ReadOnlyMirror` guard) and retained canonical goals with separate human closure | 29 |
| [Media](media.md) | `kask/mcp-servers/hkask-mcp-media` | Research evidence ingestion, annotation, transcription, source-linked excerpts, content-addressed reading-image fetch, and time-keyed media layers | 81 |
| [Nostr Blossom](../../README.md#nostr-blossom-mcp-server-reference) | `kask/mcp-servers/hkask-mcp-nostr-blossom` | Local Blossom media sidecar (`BUD-01`/`BUD-02`/`BUD-06`/`BUD-11`) storing allowlisted authors' content-addressed blobs with reference-counted deletes and announcing its loopback HTTP listener at `mcp/nostr-blossom/listener.json`: status, stored-blob listing, and decision log. Holds no key; refused on private threads | 3 |
| [Nostr Client](nostr-client.md) | `kask/mcp-servers/hkask-mcp-nostr-client` | Reads Nostr for the identity configured in `kask.nostr` across the local relay and up to 8 `wss://` seed relays (account/relay probes, events with `#e` references, NIP-50 `search`, and opt-in NIP-65 `use_outbox`, NIP-10/NIP-22 conversations, profiles with opt-in NIP-05 verification, NIP-65 relay lists, notifications, NIP-19 decoding), plus editor-signed IPC steps (`nostr_publish_note` with optional Blossom `media_paths` and NIP-10 quote target, `nostr_publish_article`, `nostr_publish_profile`, `nostr_publish_highlight`, `nostr_publish_kanban` for NIP-100 `30301`/`30302`, `nostr_publish_won` for WoN `39101`/`39102`/`4601`/`39103`/`4602`/`4603`, `nostr_resolve_git_repository`, `nostr_publish_git_announcement`, `nostr_publish_git_issue`, `nostr_publish_git_patch`, `nostr_publish_git_pull_request`, `nostr_publish_git_pull_request_update`, `nostr_publish_git_state`, and `nostr_publish_git_status` for NIP-34 `30617`/`30618`/`1617`–`1619`/`1621`/`1630–1633`, `nostr_publish_list` for NIP-51/NIP-65/NIP-17/NIP-61 replaceable lists, `nostr_publish_reaction`, `nostr_publish_reply`, `nostr_publish_repost`, `nostr_publish_follows`, `nostr_publish_deletion`, `nostr_blossom_archive`, `nostr_blossom_mirror`, `nostr_prepare_zap`, `nostr_publish_nutzap`). Holds no key and does not sign; refused on private threads. NIP-34 Git transport is Rust-native: the editor resolves verified announcements and runs ordinary Git against the advertised object store, with no external helper or Go toolchain | 31 |
| [Git Nostr](../../README.md#git-nostr-mcp-server-reference) | `kask/mcp-servers/hkask-mcp-git-nostr` | Managed Rust-native Git-on-Nostr operation service: durable queued/running/succeeded/failed/cancelled/reconciling lifecycle, per-repository serialization, idempotent retry, editor-gated NIP-34 signing, panel-visible receipts, and independent object-store backup/restore. Holds no Nostr key and passes none to Git children | 24 |
| [Nostr Relay](nostr-relay.md) | `kask/mcp-servers/hkask-mcp-nostr-relay` | Loopback Nostr relay archiving allowlisted authors' public events over LMDB: status, archive query, pull-only sync from public relays, admission log, and a separate disposable Following cache (verified ingest + retention-bounded query). Announces its listener address at `mcp/nostr-relay/listener.json` under the data dir so the client server can read it as a redundant copy. Holds no key; refused on private threads. The relay does not install or spawn Git transport processes | 6 |
| [Research](research.md) | `kask/mcp-servers/hkask-mcp-research` | Web search, extraction, evidence scoring, APA citation, research-run ledger, paper identity | 11 |
| [Scenarios](scenarios.md) | `kask/mcp-servers/hkask-mcp-scenarios` | Event-tree forecasting (Tetlock/Schwartz/Chermack) with prospective declaration, equity persistence, raw loss, EQM rationale scoring, and MCDA weighting | 28 |
| [Wallet](wallet.md) | `kask/mcp-servers/hkask-mcp-wallet` | Cashu e-cash (CDK SQLCipher, NUT-04/05/07/08/09/11/12/13/19) + Lightning (editor-side NIP-47 NWC) with mandatory native GPUI spend approval, hard editor caps, and append-only audit ledger. Includes WoN settlement verification and approval. Refused on private threads | 11 |
| [Zotero](zotero.md) | `kask/mcp-servers/hkask-mcp-zotero` | Zotero Data Service (Local API v3 + Web API v3): library/group search, PDF annotations/notes, citation export, partitioned `?since=` delta syncs, and D10-safe `zk-ref-open` manifest publishing | 6 |

### External built-in executables

| Server | Executable and launch | Purpose | Tool-surface evidence |
|--------|----------------------|---------|-----------------------|
| Ardia | `ardia` on `PATH`, launched as `ardia mcp` (loads by default like every other built-in; `kask.mcp.overrides.ardia = false` turns it off); `ARDIA_DATA_DIR` targets the shared embedded profile. Under global `Allow`, destructive curator memory tools (`memory_resolve_contradiction`, `curator_memory_prune`, `curator_memory_dedup`) default to `Confirm` with actual tool input rendered before dispatch (`crates/agent/src/tool_permissions.rs:62-72`, `crates/agent/src/tools/context_server_registry.rs:763-773`). Ardia ships no per-tool entry: browser tools follow the ordinary permission decision — allowed under global `allow`, prompted under `confirm`, blocked under `deny`, with an explicit per-tool rule winning (`crates/agent/src/tool_permissions.rs:1010-1070`) | Browser profiles, persistent JavaScript REPL, and structured browse commands through Ardia's own browse daemon | The pinned upstream [`tools.ts`](https://github.com/ardia-browser/plugins/blob/207ff94264c81a9145e9fd9db26fc831aca06d38/plugins/cli/ts/src/mcp/tools.ts) defines `browser_profiles`, `browser_repl`, and `browser_act`; its separate `--read-only` variant substitutes `browser_read`. Installed-version parity, live discovery, and every recipe are **NOT RUN** in this change |

#### Ardia plugin staging, startup handoff, and data-root precedence

- **Installer staging:** The installer downloads Ardia's catalog-pinned official `cli-plugin` archive, verifies its checksum record and digest, requires the `cli/` layout, and stages it in the shared embedded profile. Public custom version/SHA overrides are refused; offline URL overrides must serve bytes matching the bundled catalog pin. The installer does not extract or execute the archive, create `current`, edit shell profiles, refresh skills, or run `ardia computer refresh`.
- **Startup handoff:** At editor startup, the host passes each non-current stage to Ardia's `install_official_archive` before removing it. Ardia's manager owns manifest validation, receipts, approval, leases, `ProgramsV3` reconciliation, adoption, and program linking. A verified current copy returns before manager mutation and leaves the stage untouched (explicitly not validated or consumed).
- **Control approval:** When the program is already current, the installer records control approval for every executable in the program folder (Ardia sees `bin/ardia-core`, not the `ardia` launcher). Editor startup records the same entries after Ardia links a fresh profile.
- **Data-root precedence and fail-closed launch:** Installer, host, and MCP share `HKASK_ARDIA_DATA_DIR`, then `ARDIA_DATA_DIR`. Relative overrides resolve under the default zed-kask data root, Rust warns when a custom root is active, and the default profile is unchanged. Catalog-driven environment composition refuses a missing, empty, or non-UTF-8 resolved `ARDIA_DATA_DIR`; `ardia mcp` is never launched against the user's personal browser profile by silent fallback (`kask/crates/kask_bridge/src/mcp_servers/env.rs:93-118`).
- **Verification scope:** Fresh-profile headless evidence covers non-current copy verification (without running plugins or program links) and current-copy no-op preservation—not enabled-plugin runtime, grants, or control-socket state. Verification reports artifact presence; the control-approval probe is opt-in (`HKASK_ARDIA_CONTROL_PROBE=true`, reporting `approved`, `waiting`, `denied`, or `absent`). The MCP handshake itself is always labelled **NOT RUN**. Other external executables are verified on `PATH`. `kask/scripts/build/mcp-servers-external.txt` reconciles this inventory with `BUILT_IN_MCP_SERVERS`, while workspace tool-count arithmetic below covers only the 13 Rust workspace servers.

## Native agent instruments

These built-in instruments run in the editor process; they are not MCP servers
and do not add to the 279-tool workspace count.

| Instrument | Contract and verification home |
|---|---|
| `debug_inspect` | Read-only DAP session summaries, bounded stack/variable reads, and redacted output (`crates/agent/src/tools/debug_inspect_tool.rs`; D148). |
| `debug_breakpoints` | Agent-owned breakpoint/logpoint lifecycle over `BreakpointStore`; `clear` never touches user gutter breakpoints (`crates/agent/src/tools/debug_breakpoints_tool.rs`; D148). |
| `debug_session` | Headless DAP launch/control/terminate. Launch, thread inspection, stepping, and termination share a caller-bounded 1–120 s timeout, user cancellation, and session cleanup (`crates/agent/src/tools/debug_session_tool.rs:22-25,283-294,333-345,393-421,467-478,522-545`; D148). |
| `lean_check` | Saved-file Lean/Lake checking with a two-check bulkhead and 15 s admission bound; success without an axiom audit is reported as `checked_not_axiom_audited` (`crates/agent/src/tools/lean_check_tool.rs:197-205,316-327`). |
| `onto_anchor` | Exact published/derived term resolution, optional typed relation traversal, and explicit `resolution: null` for unmatched terms (`crates/agent/src/tools/onto_anchor_tool.rs`; D54). |

The `diagnose` and `bug-hunt` skills compose the three debugger tools for live
DAP investigation; `DIVERGENCE.md` D148 is their canonical divergence record.

### Count verification (unified 2026-10-05; re-verified 2026-12-29)

Every workspace server pins its exact tool count and generated `TOOL_NAMES` set with `tool_surface_pin!` (`ede1ba0ca8`), so additions, drops, and same-count renames fail CI. `kask/scripts/check-mcp-registration.sh` gates on the pin's presence for every server in `kask/scripts/build/mcp-servers.txt` (CI: `.github/workflows/kask-invariants.yml`).

Live pin sites (parsed by `kask/scripts/check-mcp-readme-counts.sh`):

- corpus 20 (`hkask_mcp_corpus.rs` → `tool_surface_is_exactly_20_registered_tools`)
- curator 19 (`hkask_mcp_curator.rs` → `tool_surface_is_exactly_19_registered_tools`)
- experimentation 10 (`hkask_mcp_experimentation.rs` → `tool_surface_is_exactly_10_registered_tools`)
- git-nostr 24 (`hkask_mcp_git_nostr.rs` → `tool_surface_is_exactly_24_registered_tools`)
- kata-kanban 29 (`hkask_mcp_kata_kanban.rs` → `tool_surface_is_exactly_29_registered_tools`)
- media 81 (`tool_surface_tests.rs` → `tool_surface_is_exactly_81_registered_tools`)
- nostr-blossom 3 (`hkask_mcp_nostr_blossom.rs` → `tool_surface_is_exactly_3_registered_tools`)
- nostr-client 31 (`hkask_mcp_nostr_client.rs` → `tool_surface_is_exactly_31_registered_tools`)
- nostr-relay 6 (`hkask_mcp_nostr_relay.rs` → `tool_surface_is_exactly_6_registered_tools`)
- research 11 (`hkask_mcp_research.rs` → `tool_surface_is_exactly_11_registered_tools`)
- scenarios 28 (`hkask_mcp_scenarios.rs` → `tool_surface_is_exactly_28_registered_tools`)
- wallet 11 (`hkask_mcp_wallet.rs` → `tool_surface_is_exactly_11_registered_tools`)
- zotero 6 (`hkask_mcp_zotero.rs` → `tool_surface_is_exactly_6_registered_tools`)

Per-server specifics that survive the unification: the curator pin additionally asserts the removed escalation/advice-review tools stay unregistered (`curator_escalations`, `curator_escalation_resolve`, `curator_escalation_dismiss`, `curator_escalation_dismiss_by_pattern`, `curator_advice_mark_applied`, `curator_advice_reviews`); the experimentation tool-behavior suite drives every tool end-to-end over the real engine actor (`tests/tool_behavior.rs`).

Arithmetic: `20 + 19 + 10 + 24 + 29 + 81 + 3 + 31 + 6 + 11 + 28 + 11 + 6 = 279`.

## Common Patterns

All workspace-built servers follow these patterns (the external Ardia executable keeps its own upstream implementation and is launched through the same governed `McpRuntime`):

1. **Bootstrap:** `main.rs` calls `<crate>::run()`, which calls `hkask_mcp_server::run_server(name, version, factory, credentials)`. The `factory: FnOnce(ServerContext) -> Result<S, McpError>` closure receives a `ServerContext` (no ambient authority — all deps injected) and constructs the server struct. There is no separate `bootstrap_mcp_server` / `MCPBootstrap` step; that API was removed along with the `HKASK_MCP_HOST` / userpod identity concept.
2. **Identity:** `ServerContext.webid: WebID` is the sole agent-identity source, resolved in transport from `HKASK_WEBID` (or an anonymous fallback). The `mcp_server!` macro generates a struct with `pub webid: WebID` plus the caller's custom domain fields — and nothing else (no `userpod`, no `daemon` field; the daemon was deleted in the 2026-07-25 cleanup and `DaemonClient` / `record_via_daemon` / `RealMemoryPort` are no longer part of the server contract).
3. **Tool dispatch:** wrap each tool body in `execute_tool(self, "tool_name", async { ... })`. It emits the `reg.tool` span and serializes errors; ontology concepts belong in structured tool output, not span tags (`kask/crates/hkask-mcp-server/src/server.rs`). Thread-level memory is the richer narrative path; per-tool debug logging remains available at the call site.
4. **Tool routing:** use rmcp's `#[tool(description = "...")]` on tool methods and `#[tool_router(...)]` on the impl blocks that generate routers. Servers with multiple tool impls sum those sub-routers and wire the result with `#[tool_handler(router = Self::combined_router())]`; single-router servers may use `#[tool_router(server_handler)]` directly. Current examples are Scenarios (`kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs`, which sums `scenario_router` + `equity_forecast_router`) and Research (`kask/mcp-servers/hkask-mcp-research/src/hkask_mcp_research.rs:179`).
5. **Error type:** `McpToolError` for tool-level errors, domain `Error` enums (via `thiserror`) for computation errors.
6. **Governance:** `McpRuntime::invoke` (`kask/crates/hkask-mcp/src/runtime.rs`) **meters and dispatches; it does not authorize.** Every dispatch path first validates arguments against the tool's discovered input schema and returns `invalid_argument` before any side effect (`kask/crates/hkask-mcp/src/runtime.rs:2005-2006`). The pipeline then charges one call against the agent's per-window runaway ceiling → dispatch → emit the `reg.tool` span. Its fourth argument, `agent: WebID`, is an accounting identity, not a credential. The only authorization-related pre-dispatch refusal is `EnergyBudgetExceeded` (the runaway-loop breaker; the cap refills on its own monotonic window, independent of regulation ticks); schema validation is a separate binding rung. Tool authority is enforced at boundaries whose list the caller does not choose: the per-request `tool_allowlist` on the inference IPC `CreateWorktreeThread` dispatch (`kask/crates/kask_bridge/src/inference_ipc_server.rs`, fail-closed on missing narrowing) and the per-server MCP env/credential allowlists. The composition root passes the `Arc<McpRuntime>` directly wherever the runtime is needed (no adapter).

## Testing standard

Every workspace-built MCP server MUST include **tool-behavior contract tests** that invoke tools through their public `Parameters<T>` seam (e.g. `server.fs_read(Parameters(FsReadRequest { ... }))`), covering at minimum: the happy path, invalid input, boundary/edge cases, and error-specificity. Helper-seam-only tests (testing `sandbox_path`/services/infrastructure in isolation) are necessary but **not sufficient** — a helper-seam-only suite cannot catch tool-contract bugs (slice-index panics on bad input, canonicalize-on-non-existent, silent no-ops, error-swallowing). The kata-kanban contract test suite is the exemplar pattern.

Externally packaged executables do not have a local Rust `Parameters<T>` seam. For Ardia, zed-kask pins the catalog entry, argv/env delivery, and fake-process launch/reconnect behavior; upstream owns the browser-tool implementation. Live Ardia discovery and tool-behavior acceptance remain **NOT RUN** rather than being claimed from those static checks.

**Visibility step when adding a suite.** The `mcp_server!` macro generates `pub struct Server { pub field: Type, ... }` and `pub fn new(...)`, but a server's field types are `pub(crate)` by default — they are internal state, not composition surface (cross-crate composition is via library modules and the MCP tool surface, not via constructing `Server::new` in another crate). To construct the server in an external `tests/` crate, widen the field types (and any transitively-required types) to `pub`; narrow any `pub` method that would then expose a `pub(crate)` type to `pub(crate)`. This is the per-server enablement step already done for kata-kanban, scenarios, curator, and research; apply the same when bringing a new server onto the standard (the ramp-up allowlist emptied 2026-08-26 — `check-mcp-tool-tests.sh` now fails an untested server instead of allowlisting it).

## The Forecasting Stack: Three-Layer Architecture

> Folded from the deleted `explanation/forecasting-and-scenarios.md` (2026-08-28). This section
> explains how the [scenarios](scenarios.md) server layers with the superforecasting skill and the
> `hkask-forecast` library. (`hkask-mcp-prediction-markets` was retired 2026-11-28, Option B; its EQM and MCDA tools were re-homed into `hkask-mcp-scenarios`.)

Forecasting in hKask appears in three places — a natural-language skill, a pure-math Rust
library, and the scenarios MCP server — all describing the same Tetlock methodology at
different resolutions. The scenarios MCP server additionally integrates Schwartz's scenario planning
and Chermack's assessment framework.[^tetlock][^schwartz][^chermack]

### Three methodologies, one pipeline

The scenarios server implements three methodologies as an integrated pipeline:

- **Tetlock — forecast accuracy** (Tetlock & Gardner, 2015): the calibration engine —
  triage (well_specified/goldilocks/needs_refinement specification-quality
  classification), Fermi decomposition alongside sourced historical frequencies,
  Bayesian updating, dragonfly-eye synthesis
  (explicit equal weights; unmatched raw loss is not reliability), Brier scoring, calibration tracking.
- **Schwartz — scenario imagination** (Schwartz, 1991): the construction approach —
  focal question, STEEP driving forces, 2×2 axis matrix, implications. In the scenarios
  server this is the framing/brainstorming surface (`scenario_frame`, `scenario_frame_document`,
  `scenario_brainstorm`).
- **Chermack — project assessment** (Chermack, 2011): the five-phase evaluation framework
  (Preparation, Exploration, Development, Implementation, Project Assessment); the
  `scenario_assess` tool evaluates a project across all five phases.

The pipeline flows from imagination (Schwartz: `scenario_frame`, `scenario_brainstorm`,
`scenario_build`) through computation (Tetlock: `scenario_quantify`, `scenario_calibrate`,
`scenario_update`, `scenario_synthesize`, `scenario_declare`, `scenario_score`, `scenario_calibration`) to
evaluation (Chermack: `scenario_assess`).

### Event-tree model (MAIA)

The scenarios server uses a binomial event-tree model (MAIA methodology):[^bayesian-forecasting]
each event is a yes/no question with a deadline; events can depend on other events via
conditional probability tables; marginal probabilities are computed via full joint-table
marginalization under parent independence; the "all events occur" path probability is the
product of all-node-occur conditionals. The validation-and-marginalization contract is
machine-checked in `kask/lean/event_tree_marginalization.lean` (see the scenarios
reference's Formal specification section).

### The layer diagram

The separation of skill, canonical-math, and domain-server layers follows the deep-module
discipline: each module has a narrow interface and deep implementation, and domain logic
stays where it is entangled with domain types and I/O.[^ousterhout-deep]

```mermaid
flowchart TD
    Skill["Superforecasting skill - judgment"]
    Math["hkask-forecast - math primitives"]
    Scenarios["hkask-mcp-scenarios - event trees, EQM, MCDA"]

    Skill -->|"conformance contract"| Math
    Math --> Scenarios
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-RF-003
verified_date: 2026-12-28
verified_against: kask/crates/hkask-forecast/src/hkask_forecast.rs; kask/mcp-servers/hkask-mcp-scenarios/src/hkask_mcp_scenarios.rs
status: VERIFIED
-->

### What each layer owns

**Skill layer** (`kask/registry/templates/superforecasting/`) — owns the full Tetlock pipeline as
LLM prompts: triage into the Goldilocks zone, Fermi decomposition, outside-view base-rate
anchoring, inside-view hypothesis generation + counterfactual analysis (delegated to
`falsifiability`), Bayesian evidence update, dragonfly-eye MCDA synthesis, forward-looking
calibration, structured record, independent quality gate, and convergence check. These
stages are not reducible to pure math — "steelman the strongest opposing argument" is LLM
judgment, not a formula.

**Canonical-math layer** (`kask/crates/hkask-forecast/`) — owns the deterministic primitives:
confidence-weighted averaging (Fermi), shrinkage estimation (outside view), Bayes' theorem
(evidence update), and Brier scoring (calibration tracking). Pure math, no domain types, no
NLP, no I/O. The MCP servers consume it via `hkask_forecast::*`.

**Domain MCP server** (`hkask-mcp-scenarios`) — owns the domain applications that compose the canonical
primitives with domain-specific types and I/O (event-tree forecasting, equity forecast persistence, EQM rationale scoring, and Decisions API MCDA weighting). Domain logic stays here, not in
`hkask-forecast`, because it is entangled with domain types and I/O — moving it up would
violate the deep-module discipline. (`hkask-mcp-prediction-markets` was retired on 2026-11-28 under Option B.)

### Why `SubQuestion` survives in scenarios

Scenarios defines a local `SubQuestion { question, estimate, confidence }`
byte-identical to `hkask_forecast::FermiQuestion`. The essentialist deletion test retains
it:[^ousterhout-deletion]

- **Scenarios** embeds `SubQuestion` inside domain aggregates (`ScenarioEvent.sub_questions`,
  and the `scenario_calibrate` / `scenario_cross_validate` request sub-questions; the
  perspective's `fermi_sub_questions` was removed with the other unread fields in the
  2026-11-12 review). Replacing it would be a wide type migration across many
  struct definitions for a 3-line saving. **Retained** — the adapter is the cheaper seam.
  (The companies server, which held `SubQuestion` standalone and was **eliminated** in favour
  of `hkask_forecast::FermiQuestion`, was removed 2026-10-18.)

### The conformance contract

The contract lives in `kask/registry/templates/superforecasting/README.md` as the
"Deterministic Primitives" table. It maps each skill stage to the `hkask-forecast` function
that implements its deterministic core, or marks the stage "natural-language only". The
contract is mechanically checkable by `kask/scripts/check-forecast-conformance.sh`, which
asserts the following. The script's selftest runs in CI; the conformance gate itself is
advisory and unwired by operator mandate (2026-10-31), so it reports drift when run but
does not fail CI:[^fagan-inspection]

1. Every `hkask-forecast` public function is referenced in the contract table (no orphan
   primitives).
2. Every primitive the contract table names actually exists in `hkask-forecast` (no dangling
   references).

### Prospective forecasts and separate interpretation

1. **Declare:** `scenario_declare` freezes `forecast_id`, full events/marginals,
   required `resolution_at` mapping every event ID exactly to an RFC 3339 UTC
   cutoff and named `resolver`. UTC cutoff dates match descriptive deadlines;
   declaration strictly precedes them. Whole manifest journals as one synced
   event; identical same-ID retries remain idempotent after cutoff, changed
   declarations conflict. A template ID is not admission.
2. **Resolve:** `scenario_score` takes `forecast_id` + outcomes and scores the stored frozen
   declaration's probabilities at/after each cutoff. Date-only/undeclared legacy records
   are unscored history. The
   caller-reported resolver name is not authenticated evidence.
3. **Describe:** `scenario_calibration` reports eligible-history bins/counts.
   `signed_probability_error` includes sample/qualifying-bin/min-count scope; it
   can cancel and does not diagnose confidence. Raw loss is not calibration (Murphy 1973,
   DOI `10.1175/1520-0450(1973)012<0595:ANVPOT>2.0.CO;2`). No universal bands,
   synthetic historical priors, inverse-loss weights or automatic bias correction.
4. **Compare:** use declared references on matched events/weights/lead times,
   retaining unresolved fractions and dependence. A lower historical score alone
   does not demonstrate learning. Skill is undefined for zero reference loss.

### Deterministic checks via `lisp_eval`

The model runs deterministic checks directly through the built-in `lisp_eval` agent tool (native host execution routes through `evaluate_lisp_controlled` → `hkask_lisp::eval_sandboxed_with_cancellation`, see [`lisp-eval-dialect.md`](../lisp-eval-dialect.md)) when a `SKILL.md` instructs it to. Within the superforecasting skill's eight-stage pipeline, `lisp_eval` drives these checks:

| Stage | Tool | Form | Role |
|-------|------|------|------|
| stage 2 | `lisp_eval` | rate check | Validates a reported historical rate against its own outcomes/sample_size arithmetic; `invalid` on a degenerate record |
| stage 2 | `lisp_eval` | anchor check | Bounds the selected `starting_probability` to [0, 1] before stage 3 renders |
| stage 4 | `lisp_eval` | Bayes posterior | `(/ (* prior likelihood_ratio) (+ (* prior likelihood_ratio) (- 1 prior)))` — the LR-form update; the template's `evidence_likelihood`/`evidence_base_rate` feed `scenario_update` when the forecast is tracked in the event tree |
| stage 5 | `lisp_eval` | MCDA weighted average | `(/ (+ (* m1 c1) ...) (+ c1 ...))` — the dragonfly-eye synthesis over model probabilities weighted by criterion-score composites |
| gate | `lisp_eval` | pass rule | `(and (>= s1 0.6) ...)` — all four quality dimensions ≥ 0.60 |

The server-side deterministic computations: `scenario_quantify` (the tree
marginalization — the outcome node's `marginal_probability` is stage 4's
prior), `scenario_calibrate` (Fermi/outside/inside-view estimate without automatic historical correction), `scenario_declare` (frozen prospective admission), and `scenario_score` (raw loss against that declaration at resolution).

### Common drift and how this model prevents it

| Drift | How the model catches it |
|-------|---------------------------|
| A MCP server reimplements a canonical primitive instead of delegating. | The conformance test surfaces un-delegated math; the canonical layer is the only place the formulas live. |
| The skill describes a formula the Rust lib no longer implements. | The advisory conformance check flags the missing function when run; its selftest is CI-enforced, the check itself is not. |
| `hkask-forecast` grows a primitive the skill's pipeline doesn't use. | The conformance test flags orphan primitives. |
| Stage names diverge between the skill and the servers. | The contract table is the authoritative stage↔primitive map. |

### Non-goals

- This model does not require `hkask-forecast` to implement every Tetlock stage. Stages that
  are inherently LLM judgment (triage, inside-view hypothesis generation, synthesis, forward
  calibration, record, quality gate, convergence) have no pure-math core and correctly have
  no Rust counterpart.
- This model does not make the skill call Rust. The skill remains a natural-language
  pipeline; the contract is about consistency of formulas, not runtime invocation.
- This model does not recreate the retired companies or prediction-markets servers.
  `hkask-mcp-scenarios` is the sole domain forecasting server; it composes the
  canonical-math layer without owning the deterministic primitives.

## Cross-links

- [Corpus MCP Server Reference](corpus.md) — 20 `#[tool]` methods: corpus gathering, document processing, QA generation, style replicas
- [Curator MCP Server Reference](curator.md) — 19 `#[tool]` methods: memory recall/write, federated search, regulation query, algedonic signals
- [Experimentation MCP Server Reference](experimentation.md) — 10 `#[tool]` methods: pre-registered experiments, variant lineages, seals, fitness and selection records
- [Kata Kanban MCP Server Reference](kata-kanban.md) — 29 `#[tool]` methods: Toyota Kata boards, tasks, and canonical goals
- [Media MCP Server Reference](media.md) — 81 `#[tool]` methods: gallery, transcription, educt timeline, media layers, voice, reading-image fetch
- [Nostr Blossom MCP Server Reference](../../README.md#nostr-blossom-mcp-server-reference) — 3 `#[tool]` methods: local Blossom sidecar status, blob list, decision log
- [Git Nostr MCP Server Reference](../../README.md#git-nostr-mcp-server-reference) — 24 `#[tool]` methods: durable operation lifecycle, repository/PR/patch workflows, independent backup/restore, and mirror freshness checks
- [Nostr Client MCP Server Reference](nostr-client.md) — 31 `#[tool]` methods: Nostr reads (incl. NIP-50 search, opt-in NIP-65 outbox, opt-in NIP-05 verify), editor-signed note/quote/article/profile/highlight/kanban/WoN/list/reaction/reply/repost/follows/deletion publish, NIP-57/NIP-61 zaps, Blossom archive and mirror
- [Nostr Relay MCP Server Reference](nostr-relay.md) — 6 `#[tool]` methods: loopback relay status, archive query, sync, admission log, and the separate Following cache's ingest and query
- [Research MCP Server Reference](research.md) — 11 `#[tool]` methods: web search, extraction, evidence scoring, APA citation, research-run ledger, paper identity
- [Scenario Forecasting Pipeline Diagram](scenarios.md) — 28 `#[tool]` methods, scenarios tool flow plus equity forecast loop, EQM rationale scoring, and MCDA weighting (DIAG-RF-005 inline)
- [The Forecasting Stack: Three-Layer Architecture](#the-forecasting-stack-three-layer-architecture) — how scenarios layers over `hkask-forecast`
- [MCP Tool Dispatch Sequence](../../diataxis/hkask-mcp-server/reference.md#design-rationale) — MCP dispatch and governance
- The point-in-time adversarial reviews of the scenarios and research servers (2026-07) are archived in git history; they are not current-state references.

## Kata-Kanban Server Architecture (DIAG-IC-017)

```mermaid
classDiagram
    direction TD
    class KanbanServer {
        +webid: WebID
        +service: KanbanService
        +tool_router() ToolRouter
    }
    class KanbanService {
        +store: HMemStore
    }
    class HMemStore {
        boards, tasks, and canonical goals retained as RDF h_mems
    }
    class Goal {
        +id: GoalID
        +criteria: Vec~VerificationCriterion~
        +source: GoalSource
        +forecast: Option~GoalForecast~
        +closure: Option~GoalClosure~
        +assessments: Vec~AssessmentAttempt~
        +verdicts: Vec~GoalVerdict~
    }
    class Board {
        +id: BoardId
        +name: String
        +columns: Vec~ColumnDef~
    }
    class Task {
        +id: TaskId
        +title: String
        +status: TaskStatus
    }
    class TaskStatus {
        <<enum, hkask-types/src/kanban_status.rs>>
        Backlog
        Ready
        InProgress
        Review
        Done
    }

    KanbanServer --> KanbanService : delegates
    KanbanService --> HMemStore : persists via
    HMemStore "1" o-- "many" Board : contains
    HMemStore "1" o-- "many" Task : contains
    HMemStore "1" o-- "many" Goal : retains canonical history
    Board "1" o-- "many" Task : holds
    Task "1" --> "1" TaskStatus : has
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-IC-017
verified_date: 2026-12-28
verified_against: kask/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs; kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs; kask/crates/hkask-kata-kanban/src/kanban/types/board.rs; kask/crates/hkask-kata-kanban/src/kanban/types/task.rs; kask/crates/hkask-types/src/kanban_status.rs; kask/crates/kask_bridge/src/goals.rs
status: VERIFIED
-->

The Kata-Kanban server persists boards, tasks and canonical functional goals in
its DB-backed `HMemStore`. MCP create/judge/get/list are worker surfaces; native
host closure/correction obtain real human ActionChoice, never model-authored
outcomes. The [canonical goal contract](../../../mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md)
defines consented blinded assessment, optional `HumanAcceptance` forecasts and
revision-safe current recall. The host handles retries and scoring administration;
indexing never deletes canonical history. Task status is not goal achievement.
Kata prompts remain per-task `kanban_task_kata_prompt`.
## Footnotes

[^tetlock]: Tetlock, P. E., & Gardner, D. (2015). *Superforecasting: The Art and Science of Prediction*. Crown Publishers.
    Cited as the primary methodology the forecasting stack maps onto the three-layer implementation.

[^schwartz]: Schwartz, P. (1991). *The Art of the Long View*. Doubleday.
    Cited for the scenario-construction methodology (focal question, driving forces, 2×2 axis matrix) integrated into the pipeline.

[^chermack]: Chermack, T. J. (2011). *Scenario Planning in Organizations: Breakthroughs in Decision Making*. Berrett-Koehler Publishers.
    Cited for the five-phase project-assessment framework the `scenario_assess` tool implements.

[^bayesian-forecasting]: Howson, C., & Urbach, P. (2006). *Scientific Reasoning: The Bayesian Approach* (3rd ed.). Open Court Publishing.
    Cited for the conditional-probability marginalization the event-tree model uses.

[^ousterhout-deep]: Ousterhout, J. (2018). *A Philosophy of Software Design*. Yakny Press.
    Cited for the deep-module discipline that keeps domain logic in the server layer, not in the canonical-math library.

[^ousterhout-deletion]: Ousterhout, J. (2018). *A Philosophy of Software Design*. Yakny Press.
    Cited for the deletion-test heuristic that governs whether a duplicate type is eliminated or retained as an adapter seam.

[^fagan-inspection]: Fagan, M. E. (1976). Design and code inspections to reduce errors in program development. *IBM Systems Journal*, 15(3), 182–211. https://doi.org/10.1147/sj.153.0182
    Cited for the mechanical-conformance-inspection principle the conformance contract applies to skill–library consistency.

[^brier-1950]: Brier, G. W. (1950). Verification of forecasts expressed in terms of probability. *Monthly Weather Review*, 78(1), 1–3. https://doi.org/10.1175/1520-0493(1950)078<0001:VOFERT>2.0.CO;2
    Cited for the Brier scoring formula the closed feedback loop uses to measure probabilistic loss, not calibration by itself.

[^tetlock-record]: Tetlock, P. E., & Gardner, D. (2015). *Superforecasting: The Art and Science of Prediction*. Crown Publishers.
    Cited as forecasting practice context, not evidence that automatic correction is effective here.

[^deming-pdca-compute]: Deming, W. E. (1986). *Out of the Crisis*. MIT Center for Advanced Engineering Study.
    Cited for the PDCA cycle that `lisp_eval` embeds as a deterministic step within the LLM-driven skill process.
