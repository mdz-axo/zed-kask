---
title: "zed-kask — Minimal-Cost Divergence Fork Architecture & Migration Plan"
audience: [architects, integrators]
last_updated: 2026-12-29
version: "0.50.2"
status: "Active"
domain: "Cross-cutting"
mds_categories: [composition, trust, lifecycle]
---

# zed-kask — Minimal-Cost Divergence Fork Architecture & Migration Plan

> **One-line frame:** `zed-kask` is a fork of Zed that tracks `upstream` and carries a named, test-pinned divergence surface. Zed-side files are not assumed byte-identical: `DIVERGENCE.md` records the current numbered seams and their retired gaps, while hKask libraries live under `kask/`, the editor owns the process-global Regulation/runtime graph, and 14 built-in MCP servers run as governed child processes (13 workspace packages plus external Ardia). The Agent panel (including D148 native DAP debugger tools `debug_inspect`, `debug_breakpoints`, `debug_session`), four cross-domain Steer panels (`kanban_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`), and inline widgets are the live surfaces.

## Table of contents

- [§0 — Fork Location & Upstream-Sync Strategy](#0-fork-location--upstream-sync-strategy-load-bearing)
- [§1 — The Enhanced Prompt (minimal-cost divergence fork)](#1-the-enhanced-prompt-minimal-cost-divergence-fork)
- [§2 — The Essentialist Split](#2-the-essentialist-split-what-zed-kask-owns-vs-what-hkask-keeps)
  - [§2.1 — zed-kask owns (generic)](#21-zed-kask-owns-generic--inherited-from-upstream-not-modified-except-integration-seams-and-approved-eliminations)
  - [§2.2 — hKask keeps (unique: curator + sovereignty + tools)](#22-hkask-keeps-unique-curator--sovereignty--tools--compiled-into-zed-kask)
  - [§2.3 — MCP load set (14 built-ins)](#23-mcp-load-set-14-built-ins)
  - [§2.4 — GPUI replacement baseline (D143)](#24-gpui-replacement-baseline-d143)
- [§3 — The Divergence Map (current numbered D-seams)](#3-the-divergence-map-exact-zed-kask-touch-points)
- [§4 — (removed)](#4-removed)
- [§5 — (removed)](#5-removed)
- [§6 — Migration Status](#6-migration-status)
- [§7 — App-Identity Separation](#7-app-identity-separation-zed-kask--zed-coexistence)
- [§8 — Architecture Notes](#8-architecture-notes)
- [§9 — (removed)](#9-removed)
- [§10 — (removed)](#10-removed)
- [§11 — Kask Settings & Credentials](#11-settings-inference-environment-and-keystore)
- [§12 — Kask Panel (removed)](#12-kask-panel-removed)
- [§13 — Composition & Connection Surfaces](#13-composition--connection-surfaces-zoom-out-review)
  - [§13.1 — Governing invariant (dependency direction)](#131-governing-invariant-dependency-direction)
  - [§13.2 — Connection surfaces](#132-connection-surfaces)
  - [§13.3 — Composition root and startup](#133-composition-root-and-startup)
  - [§13.4 — Consolidated divergence map (current numbered D-seams)](#134-consolidated-divergence-map-current-numbered-d-seams)
- [§14 — Repository Consolidation](#14-repository-consolidation--full-merge-into-zed-kask)
- [References](#references)

---

> **Current state (2026-12-28):** `kask/crates/` contains 30 top-level entries (`27 hkask-*` + `dme-harness` + `kask_bridge` + `wa-read`) and `kask/mcp-servers/` contains 13 server packages (279 registered tools), plus the externally packaged `ardia` built-in (14 built-ins total). Fifty unused upstream crates are pruned and pinned absent by `kask/scripts/check-banned-crates.sh` (D124/D147). Native agent capabilities include the D148 DAP debugger tools (`debug_inspect`, `debug_breakpoints`, `debug_session`) and 73 skills. The editor-side integration includes the Kanban, Media, Nostr, and Scenarios Steer panels plus inline viz widgets. [`DIVERGENCE.md`](../../../DIVERGENCE.md) is the authoritative Zed-side seam table; retired numbers are not active seams.

---

## 0. Fork Location & Upstream-Sync Strategy (load-bearing)

- **Fork:** `Clones/zed-kask` — `origin` = `github.com/mdz-axo/zed-kask.git`, `upstream` = `github.com/zed/zed.git`, on `main`, currently **in sync** with upstream.
- **Divergence policy (minimal-cost divergence):** minimize ongoing upstream-merge, maintenance, and cognitive cost — not raw edit count. All hKask integration is isolated to a **named, test-pinned set of D-seams** (§3) and additive `kask/` crates so `git fetch upstream && git merge upstream/main` stays low-conflict. No scattered invasive edits across high-churn Zed files. Where an unused upstream subsystem has low coupling and removing it lowers build, runtime, audit, or rebase cost compared to carrying it or patching around it (e.g., D90, D114, D116, D117), an operator-approved deletion seam is preferred over a brittle workaround.
- **hKask wiring (FULL MERGE — §14):** hKask's keep-crates, MCP servers, template registry, scripts, and docs live **inside the zed-kask repo** under `kask/` (`kask/crates/hkask-*`, `kask/mcp-servers/hkask-mcp-*`, `kask/registry/`, `kask/scripts/`, `kask/docs/`); executable skill specifications live at the repo root under `.agents/skills/`. The `mdz-axo/hKask` repo is **archived** (read-only reference). zed-kask is the single source of truth — one clone, one build, one CI. (Replaces the prior path-dep/submodule approach, which dissolved once hKask could no longer run standalone.)
- **Sync cadence (ongoing, Phase 7):** rebase/merge `upstream/main` regularly; resolve conflicts only in the divergent crates (and re-delete approved deletion seams); run the hKask integration tests after each sync. The whole point of the fork is to _inherit Zed's improvements at minimal ongoing cost_ — evaluate every seam and deletion by its recurring maintenance cost, not raw diff size.[^fowler-strangler]

---

## 1. The Enhanced Prompt (minimal-cost divergence fork)

> Fork Zed into **`zed-kask`** (`Clones/zed-kask`), tracking `upstream` and diverging only in three areas.[^conway] hKask is trimmed to the Curator + sovereignty + tools, compiled into zed-kask under the `kask/` namespace. No backward compatibility.
>
> 1. **zed-kask inherits the generic surface and infrastructure**: chat, editor UI, language-model routing, provider credentials, and thread storage. Some of those upstream files carry isolated D-seams; only files absent from `DIVERGENCE.md` are presumed unchanged.
> 2. **Divergence #1 — skill execution:** `SkillTool::run` resolves the current project skill catalog, then reads the selected body through the injected project-aware resolver (`crates/agent/src/tools/skill_tool.rs:194-310`; implementation at `crates/agent/src/agent.rs:5997@skill_body_resolver_for_project`; registration at `crates/agent/src/agent.rs:1211@NativeAgent::register_session`). Project-local skills resolve through project buffers, including remote workspaces and unsaved edits; global skills resolve through the filesystem. Slash activation uses the same resolver (`crates/agent/src/agent.rs:2727@NativeAgent::send_skill_invocation`). The model reads the resulting `render_skill_envelope` and coordinates any PDCA loop, using `lisp_eval` for deterministic checks and `render_template` for `kask/registry/templates/` scaffolding. The template base path is wired at `crates/zed/src/main.rs:711-729@run`.
> 3. **Divergence #2 — Curator agent:** the Curator (VSM S4) is a native in-process zed-kask agent (`Agent::Curator` variant, D2), selectable in the Agent Panel. Curation→Cybernetics directives flow through the `CuratorDirective` channel (`kask/crates/hkask-types/src/curator.rs:46`, wired in `crates/zed/src/main.rs:780-788@run`, sink at `crates/zed/src/main.rs:1150-1164@run`). D129 removed the external-agent transports, registries, settings, and UI; the native `AgentServer` trait remains for the Z-K agent and Curator only.
> 4. **Divergence #3 — hKask tool processing:** compile hKask's keep-crates into zed-kask; host the 14 built-in MCP servers (§2.3) as **child processes over stdio** (D3), governed by the in-process `McpRuntime`. The 13 workspace servers link hKask libraries; external Ardia keeps its own packaged runtime. Child tool wrappers frame successful responses with duration and usage but do not emit a duplicate outcome event; governed completions persist `SpanKind::ToolCompleted`, with `reg.mcp` reserved for persistence diagnostics (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`; `kask/crates/hkask-mcp/src/runtime.rs`).
> 5. **Thread → memory:** zed-kask threads ingest into the single Curator memory store (D6); there is no per-user `memory.db` store.
> 6. **Remove everything redundant from hKask and unused low-coupling subsystems from zed-kask:** the former hKask inference router, daemon, ACP seam, standalone MCP launcher, REPL, chat service, Matrix transport, communication MCP, and backward-compatibility shims are removed. On the Zed side, unused subsystems whose deletion lowers ongoing merge, build, or audit cost (such as collab/LiveKit under D90, `repl`/`journal` under D114, `ai_onboarding`/`feedback` under D116, and `copilot*`/`codestral` under D117) are removed by explicit operator ruling and registered in `DIVERGENCE.md`.
> 7. **Magna Carta P1–P4, P12 non-negotiable.** Provider-side safety and refusal fallbacks are the active defense.

---

## 2. The Essentialist Split (what zed-kask owns vs what hKask keeps)

### 2.0 Agent identity glossary (operator ruling 2026-12-07)

| Term | Meaning |
|---|---|
| **Zed agent** = **Z-K agent** | The native coding agent in zed-kask. `ZED_AGENT_ID`, `NativeAgentServer`, and the base prompt's "You are the Z-K agent…". Not the Curator. |
| **Curator** | A distinct agent identity (`CURATOR_AGENT_ID`, `CuratorAgentServer`) on the same native engine, adding regulatory context and tools. |
| **Native agent** | The shared implementation engine (`NativeAgent`, `NativeAgentConnection`, `Thread`) used by both identities. Not a third agent. |
| **Zed harness** | Prompt/tool/permission/session machinery in `crates/agent/`. |
| **Kask harness** | Regulation, memory, MCP servers, inference IPC, and `kask_bridge` adapters. Not an agent. |

The base prompt's Z-K-agent sentence is correct for the Zed agent and wrong for the Curator. S3 makes the opening identity and interaction-mode role agent-aware: the Curator's full prompt now opens with its own identity and level-specific role, not a Z-K opening followed by a mode suffix.

### 2.1 zed-kask owns (generic — inherited from upstream, NOT modified except integration seams and approved eliminations)

Inference routing (`crates/language_model`, `language_model_core`, `language_models`, `language_models_cloud`), provider keystore (`crates/credentials_provider`, `zed_credentials_provider`), chat/Agent Panel (`crates/agent`, `agent_ui`), editor/GitHub/CRDT (`crates/workspace`, `project`, etc.), thread storage (`crates/agent/src/thread_store.rs`), MCP stdio hosting (`crates/context_server`). These track upstream except for the named integration seams and operator-approved deletions of unused subsystems (e.g., D90 collab/voip/LiveKit, D114 `repl`/`journal`, D116 `ai_onboarding`/`feedback`, D117 `copilot*`/`codestral`) recorded in `DIVERGENCE.md`.[^ousterhout]

### 2.2 hKask keeps (unique: curator + sovereignty + tools) — compiled into zed-kask

> **Status (re-verified 2026-12-28):** **30 top-level kask crate entries** under `kask/crates/` (`27 hkask-*` + `dme-harness` + `kask_bridge` + `wa-read`; the corpus settings reader resides in `kask/mcp-servers/hkask-mcp-corpus/src/settings.rs`) plus **13 MCP server crates** under `kask/mcp-servers/` (279 tools), the external `ardia` executable, and zed-side crates (`kanban_panel`, `media_panel`, `nostr_panel`, `scenarios_panel`, `hkask-steer`, `hkask-viz-core`, `hkask-*-widget`, `hkask-tool-invoker`, `hkask-panel-ui`). Fourteen built-ins are registered: thirteen on disk plus external Ardia (`curator` and `ardia` may be unloaded via `kask.mcp.overrides`).

| Crate | Why irreducible |
| --- | --- |
| `hkask-types` | Foundation: IDs, `InferencePort` / `MemoryPort` traits (`kask/crates/hkask-types/src/ports/inference_port.rs:114-404`, `kask/crates/hkask-types/src/ports/memory_port.rs:100`), `RegulationSpan`, closed vocabularies, `server_env`, `json_extract`. |
| `hkask-ipc-wire` | Shared IPC protocol (`inference_ipc`), domain wire constants/types (`kanban_wire`, `media_wire`, `nostr_wire`, `wallet_wire`), and zed-free Steer prompt surface (`steer_core`, folded from `hkask-steer-core`) for MCP servers, GPUI panels, and `kask_bridge`, isolated from `hkask-types` so wire edits do not rebuild core crates (`kask/crates/hkask-ipc-wire/src/hkask_ipc_wire.rs:1-22`). |
| `hkask-storage` | **Sovereignty:** SQLCipher-encrypted SQLite with `sqlite-vec` int8 virtual tables and shared SQLite helpers (`kask/crates/hkask-storage/src/core/connection.rs:331`, `kask/crates/hkask-storage/src/vec0.rs`, `kask/crates/hkask-storage/src/database/helpers.rs`). |
| `hkask-memory` | Unified memory (`curator.db` + `curator-private.db` via `SelfHealingStore`), confidence-based consolidation, and forgetting passes. |
| `hkask-regulation` | Cybernetic nervous system (`reg.*`, variety, algedonic, set-points). Per-agent governed tool calls are bounded by `CallCapManager` (1 call charged per `McpRuntime::invoke`, cap-owned monotonic refill window independent of regulation ticks). |
| `hkask-keystore` | **Sovereignty crypto only:** DB passphrase and internal-secret derivation. Uses `oo7` (async Secret Service API) directly for all keychain access (`kask/crates/hkask-keystore/Cargo.toml:14`, `kask/crates/hkask-keystore/src/keychain.rs:33-34`). |
| `hkask-inference` | MCP children use its process-local `MediaRouter` for media and its `InferenceIpcClient` for chat, vision, embedding, model-list, rerank, decision, and Nostr signing calls into the editor (`kask/crates/hkask-inference/src/hkask_inference.rs:180-495`). |
| `hkask-mcp-server` | MCP server framework with one response boundary: `execute_tool` returns `content`, `duration_ms`, `usage`, and optional ontology annotation while preserving typed errors (`kask/crates/hkask-mcp-server/src/server/tool_execution.rs:71-89`). |
| `hkask-mcp-test-support` | Shared dev-only `Parameters<T>` test harness and envelope assertions across MCP server integration tests. |
| `hkask-forecast`, `hkask-bridge-ontology`, `hkask-lisp` | Forecasting math and posterior calibration, pinned-source ontology ladder, and sandboxed deterministic Lisp evaluator. |
| `hkask-kata-kanban`, `hkask-experimentation`, `hkask-media`, `hkask-zotero`, `hkask-td-probe` | Extracted domain/persistence engines for boards/tasks/goals, experiment registries, transcript/layer/EDL/OMC media algebra, Zotero Local/Web API v3 + D10 manifest sync, and technical-debt telemetry probing. |
| `hkask-nostr-core`, `hkask-nostr-signer`, `hkask-git-nostr`, `hkask-kanban-nostr`, `hkask-won`, `hkask-rubric`, `hkask-wallet-core`, `dme-harness` | Key-free Nostr event verification/NIP-19 codecs, editor-only NIP-49 key custody & signing, pure zero-network NIP-34 Git, NIP-100 Kanban, and WoN micro-NIP codecs with privacy/integrity gates, the shared rubric assessment runtime, D110 wallet types/checked arithmetic/rolling spend-cap policy, and Rust direct-model-edit harness (GGUF edit, rank-one runtime LoRA producer, and optional graph-tensor capture). |
| `hkask-mcp` | Child-process lifecycle, MCP dispatch (`McpRuntime::invoke`), and metering (`kask/crates/hkask-mcp/src/runtime.rs`). |
| `hkask-condenser` | Tool-result ingestion compression only (`kask/crates/kask_bridge/src/condenser_bridge.rs:7-10`); thread compaction planning no longer routes through `BridgeThreadCondenser`. |
| `kask_bridge` | Single bidirectional adapter seam between Zed host crates and hKask port traits (D8). |
| 14 built-in MCP servers (13 on-disk + external Ardia) | **The tools** — child processes over stdio (D3), governed by the in-process `McpRuntime` (279 workspace-pinned tools plus Ardia's runtime-discovered surface). |

### 2.3 MCP load set (14 built-ins)

**13 workspace servers on disk** (279 registered tools): `corpus`, `curator`, `experimentation`, `git-nostr`, `kata-kanban`, `media`, `nostr-blossom`, `nostr-client`, `nostr-relay`, `research`, `scenarios`, `wallet`, `zotero`; **one external built-in**: `ardia` (`ardia mcp`, with its tool surface discovered at runtime). The `BUILT_IN_MCP_SERVERS` constant in `kask/crates/kask_bridge/src/mcp_servers/catalog.rs` is authoritative; `builtin_mcp_server_ids()` derives the ID list.[^anthropic-mcp]

| Workspace packages (13) | External executables (1) |
| --- | --- |
| `corpus`, `curator`, `experimentation`, `git-nostr`, `kata-kanban`, `media`, `nostr-blossom`, `nostr-client`, `nostr-relay`, `research`, `scenarios`, `wallet`, `zotero` | `ardia` |

> The Curator MCP server is distinct from the native Curator agent and may be disabled by settings. The media server is pinned at exactly 81 registered tools by `tool_surface_is_exactly_81_registered_tools` (`kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:16-21`); its OMC mapping is checked across the same registered set at `kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:54` (`omc_mapping_covers_all_registered_tools`).

---

### 2.4 GPUI replacement baseline (D143)

The four GPUI crates (`gpui`, `gpui_linux`, `gpui_wgpu`, `gpui_platform`) are
Ardia's GPUI at `9bba5d7d`, landed as one unit at `be43645787`. The mandatory
`src/fast` tree is part of the live module graph (`crates/gpui/src/gpui.rs:40`),
not an optional add-on. Identity bindings to zed-kask foundational paths live in
`[patch."https://github.com/longbridge/gpui-fast"]` (`Cargo.toml:1231`);
`taffy` is pinned at `=0.15.0` (`Cargo.toml:1037`). The non-Linux
platform backends are retired, and 46 unused workspace dependency entries were
removed.

The four crates are a **vendored upstream baseline**, not zed-kask-authored
code: `script/clippy` excludes them (`script/clippy:47`) and uses `--no-deps`
(`script/clippy:80`) so path-dependency linting cannot defeat the exclusion;
`kask/scripts/check-clippy.sh` remains the kask-package CI gate. Python is
scanned out of the four roots (`kask/scripts/check-no-python.sh:44`); the
former `crates/gpui_linux/tests/fonts/generate.py` was removed and its
committed font fixtures are consumed directly by the tests. D67/D127/D141
behavior is preserved, with targeted verification recorded in `DIVERGENCE.md`
D143.

```mermaid
flowchart TD
    gpui["gpui<br/>Ardia 9bba5d7d"]
    gpui_linux["gpui_linux"]
    gpui_wgpu["gpui_wgpu"]
    gpui_platform["gpui_platform"]
    patch["gpui-fast patch bindings"]
    foundations["zed-kask foundational paths"]
    retired["Retired non-Linux backends"]
    clippy["script/clippy --no-deps"]
    nopython["check-no-python.sh"]
    vendor["vendor/ardia<br/>pinned browser crates"]
    browser["crates/ardia_browser<br/>BrowserWindowView host"]
    host["crates/zed_ardia_host<br/>ArdiaAppStart ABI"]

    gpui_linux -->|depends on| gpui
    gpui_wgpu -->|depends on| gpui
    gpui_platform -->|depends on| gpui
    patch -->|binds identity| foundations
    patch -->|replaces upstream deps| gpui
    retired -.->|removed from workspace| gpui
    clippy -->|vendored baseline scope| gpui
    nopython -->|Python scan| gpui
    vendor -->|UiHost and browser UI| browser
    vendor -->|app, engine, store| host
    gpui -->|embedded runtime| host
    browser -->|linked host adapter| host
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ARCH-GPUI-ARDIA-001
verified_date: 2026-12-28
verified_against: Cargo.toml:387-399,1106-1124; crates/gpui/src/gpui.rs:40; script/clippy:64; kask/scripts/check-no-python.sh:44-49; crates/ardia_browser/src/ardia_browser.rs:15-38; crates/zed_ardia_host/src/lib.rs:66-95
status: VERIFIED
-->

### 2.5 Ardia browser host (D144)

`crates/ardia_browser` is the zed-kask host adapter: `ArdiaBrowserView` wraps
Ardia's `BrowserWindowView` (`crates/ardia_browser/src/ardia_browser.rs:20-56`)
rather than reimplementing the browser, toolbar, or input forwarding. The
`crates/zed_ardia_host` cdylib exports `ArdiaAppAbiVersion`, `ArdiaAppStart`,
`ArdiaAppStop`, and `ArdiaAppStartFailureText`
(`crates/zed_ardia_host/src/lib.rs:69-101`) and starts the editor GPUI app in
embedded mode. Unmodified vendored Ardia sources stay byte-faithful, while
recorded D144 adaptations use focused checks: `cargo fmt --all` would rewrite
the baseline, so `kask/scripts/check-rustfmt.sh` enumerates root workspace
members; `script/clippy --no-deps` and the duplication ratchet exclude
`vendor/` and the four vendored GPUI roots. `cargo deny` evaluates the
combined graph, including the Ardia-only `RUSTSEC-2026-0620` ignore whose
AVX-512 backend is nightly-only on stable 1.100.0.

**Not verified:** no engine-hosted page load or editor/browser window was
launched. Persistence/profile verification, Murmur insertion, and Ardia
policy/content rules remain open in `DIVERGENCE.md` D144.

The diagram's entities and edges are source-verified; the Mermaid parser
(`mmdc`) is not installed in this environment, so rendering is **parse
unverified** pending an editor preview.

---

## 3. The Divergence Map (exact zed-kask touch points)

`DIVERGENCE.md` is the canonical map. Seam numbers are identifiers, not a
continuous count of active changes. Consult its numbered table for live rows
and its retired-seams paragraph for numbers that are never reused; this plan
does not mirror either list.[^fowler-strangler]

Two shared-code mappings are especially easy to misstate:

- **D25** retains the downstream MaxTokens-versus-cancellation distinction in
  `KaskThreadState` and `Thread`. The shared `ChatCompletionEventMapper`'s
  `finish_reason: length` mapping and its `stream_maps_length_finish_reason_to_max_tokens_stop`
  test come from upstream. The fork's `length_with_pending_tool_calls_remains_truncated`
  test protects D36's pending-tool drain, not a fork-local D25 mapper.
- **D35** keeps media generation child-local. `LazyInferencePort::media_generate`
  calls the process-local `MediaRouter` (`kask/crates/hkask-inference/src/hkask_inference.rs:444-463`).
  The inference IPC bridge has no media method, and `InferencePort` has no
  `generate_batch` method.

## 4. (removed)

> Use the numbered seam register for the current implementation. See §3 and `DIVERGENCE.md`; retired or absent numbers are not active wiring.[^fowler-strangler]

## 5. (removed)

---

## 6. Migration Status

> Use the numbered seam register for the current implementation. See §3 and `DIVERGENCE.md`; retired or absent numbers are not active wiring.[^fowler-strangler]

---

## 7. App-Identity Separation (zed-kask ↔ zed coexistence)

**Principle (deep-module):** separate the **local filesystem footprint** so `zed-kask` and an upstream `zed` install coexist on the same machine without conflict, while **sharing the Zed account** — the user logs into their existing Zed account and uses zed-kask _as Zed_, with the minimal kask enhancements. Two deep modules own the footprint; a few hardcoded, non-derived points need separate renames (bug-hunt findings).[^ousterhout]

### 7.1 The two deep modules (single knobs)

| Module                              | Knob                                               | Today                                                    | zed-kask                                                       | What it renames                                                                                                                                                                                                                                                                                                                                                                                                                  |
| ----------------------------------- | -------------------------------------------------- | -------------------------------------------------------- | -------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `crates/paths/src/paths.rs`         | `APP_NAME: &str` (+ derived `APP_NAME_LOWERCASE`)  | `"Zed"`                                                  | `"Zed-Kask"` / `"zed-kask"`                                    | config/data/state/temp/logs dirs on all OSes; `Zed-Kask.log`; db/extensions/themes/snippets/prompts/settings/keymap/AGENTS.md; macOS `~/Library/Application Support/Zed-Kask` + `~/Library/Logs/Zed-Kask` + `~/.local/state/Zed-Kask`; Linux `$XDG_*_HOME/zed-kask`; Windows `%APPDATA%\Zed-Kask` + `%LOCALAPPDATA%\Zed-Kask`. **The file itself comments: "Forks should change this to avoid colliding with Zed's user data."** |
| `crates/release_channel/src/lib.rs` | `app_identifier()` / `app_id()` / `display_name()` | `"Zed-Editor-Stable"` / `"dev.zed.Zed-Stable"` / `"Zed"` | `"Zed-Kask-Editor"` / `"dev.zed-kask.Zed-Kask"` / `"Zed-Kask"` | Windows single-instance mutex `{id}-Instance-Mutex` + named pipe `\\.\pipe\{id}-Named-Pipe`; macOS bundle id (`~/Library/Preferences/dev.zed-kask.Zed-Kask.plist`, LaunchServices identity); Dock/menu display name.                                                                                                                                                                                                             |

**Deletion test:** inlining `APP_NAME`/`app_identifier` at every call site would reappear the platform-path logic everywhere → the modules earn their keep; change the constants, the whole footprint renames. ≤3 public items each, every consumer reads them, nothing writes back → **deep**.

### 7.2 Non-derived collision points (bug-hunt — APP_NAME alone does NOT fix these)

| #   | Point                              | File                                                                                                                       | Risk                                                                                                                                                                                                                                                           | Fix                                                                                                                                                                                                                                                                  |
| --- | ---------------------------------- | -------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| C1  | **macOS single-instance TCP port** | `crates/zed/src/zed/mac_only_instance.rs` `address()`                                                                      | Port = `43737 + (channel×100) + uid` — keyed on **release channel + uid only**, NOT on APP_NAME. zed-kask and zed-stable (same channel, same uid) → **same port → the second app sees the "Zed Editor Stable Instance Running" handshake and silently exits.** | Distinct port block (fixed offset, e.g. `+500`, or a `Kask` release-channel arm) + change `instance_handshake()` to "Zed-Kask …".                                                                                                                                    |
| C2  | **Remote SSH/WSL server dirs — removed** | `crates/paths/src/paths.rs`, `crates/util/src/shell.rs` | D90 deleted the remote-editing stack on 2026-12-26. The former `remote_server_dir_relative()` / `remote_wsl_server_dir_relative()` collision surface no longer exists, so there is no current fix to apply. | None. `check-banned-crates.sh` keeps the remote-editing crates absent; D7 carries the deletion. |
| C3  | **Binary name**                    | `crates/zed/Cargo.toml` `[[bin]] name = "zed"`                                                                             | Same `zed` binary on PATH → shadows/conflicts.                                                                                                                                                                                                                 | `[[bin]] name = "zed-kask"` (keep package name `zed` to minimize diff).                                                                                                                                                                                              |
| C4  | **macOS bundle display names**     | `crates/release_channel/src/lib.rs` `display_name()`; the old `crates/zed/Cargo.toml` bundle blocks are removed                                                                     | Indistinguishable from zed in Dock/Launchpad.                                                                                                                                                                                                                 | `"Zed-Kask …"` (via `display_name()`).                                                                                                                                                                                                                               |
| C5  | **URL scheme `zed://`**            | `crates/zed/src/zed/open_listener.rs` + `assets/settings/default.json` `$schema` + skill share links                       | Internal `zed://` prefixes are just strings (safe); the OS-level handler is bundle-id-registered (macOS: only one app owns `zed://`).                                                                                                                          | **Resolved:** renamed to `zed-kask://` — `open_listener.rs` parses it, `crates/cli/src/main.rs` adds it to `URL_PREFIX`, terminal hyperlinks regex updated (see `DIVERGENCE.md` D7 supporting-files list).                                                                                                                                 |

### 7.3 RENAME vs KEEP (the account-sharing constraint)

| RENAME (local footprint — isolated)                     | KEEP (shared — user logs into their Zed account)                                |
| ------------------------------------------------------- | ------------------------------------------------------------------------------- |
| `APP_NAME`, `app_identifier`, `app_id`, `display_name`  | `default.json` `"server_url": "https://zed.dev"` (cloud services, not collab)  |
| config/data/state/cache/logs/db/extensions dirs         | `"provider": "zed.dev"`, `"zed.dev": {}` (LLM provider/account)                 |
| `Zed-Kask.log`, settings/keymap/AGENTS.md paths         | `cloud_api_client` `cloud.zed.dev` (account API)                                |
| Windows mutex/pipe, macOS bundle id + plist             | `release_channel::ZED_DOCS_URL` `https://zed.dev/docs` (docs)                   |
| macOS single-instance port + handshake                  | account and cloud API endpoints (`cloud.zed.dev`)                               |
| Remote-editing directories are deleted, not renamed (D90) | telemetry upload sink is inert (D122); no endpoint receives events              |
| binary `zed-kask`, URL scheme `zed-kask://`             | extension marketplace URL (shared; extensions re-installed in the isolated dir) |

**Key invariant:** account/auth/cloud traffic goes to `*.zed.dev` keyed on the user's Zed credentials, NOT on bundle id or APP_NAME. The D90 collab stack is removed; there is no collab relay traffic. Renaming the local identity does **not** affect login — the user signs into the same Zed account and zed-kask behaves as Zed with a separate local footprint.

### 7.4 Verified facts (what breaks?)

- **Does renaming the bundle id break Zed account login?** No — auth is to `cloud.zed.dev` keyed on credentials, not bundle id. (Verified: account endpoints live in `default.json`/`cloud_api_client`, independent of `app_id`.)
- **Does renaming APP_NAME orphan existing Zed settings?** It _isolates_ them — zed-kask starts fresh (re-onboard); the user's zed settings stay untouched in the old `zed` dirs. Intended.
- **C1 is the silent killer:** an APP_NAME rename does NOT prevent the macOS single-instance collision — verified `address()` keys on channel+uid. Must fix C1 explicitly or zed-kask silently exits whenever zed is running.
- **Extensions:** isolated dir = re-install. Minor cost; benefit = no version conflicts with zed's extensions.
- **Telemetry:** D122 makes the upload sink inert; zed-kask does not report to the Zed telemetry endpoint. Local hang-incident records remain local.

### 7.5 Implementation (complete)

All app-identity tasks (T-A1 through T-A8) are complete (D7 ✅ DONE): `APP_NAME`→`Zed-Kask`, `app_identifier`→`Zed-Kask-Editor`, `app_id`→`dev.zed-kask.Zed-Kask`, port offset +500, binary `zed-kask`, bundle IDs `dev.zed-kask.*`, and URL scheme `zed-kask://`. The former remote-server directories disappeared with D90's remote-editing deletion; they are not a live app-identity surface. See `DIVERGENCE.md` D7 and D90 for the authoritative lists.

---

## 8. Architecture Notes

> The planning-process artifacts (open questions, review findings) that previously occupied this section have been removed. All review findings were resolved during implementation. The architecture is described in §0–§7, §11–§14. The `DIVERGENCE.md` at the repo root is the authoritative divergence surface record.[^fowler-strangler]

---

## 9. (removed)

## 10. (removed)

---

## 11. Settings, inference environment, and keystore

The current system has two credential paths with different owners.[^fowler-di]

1. **Editor/provider credentials.** Zed's provider credential stores and Kask
   data-service credential URLs are read in the editor process. The composition
   root builds a filtered environment per `BuiltinMcpServer.credentials` and
   `config_env` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-21`, composed by `kask/crates/kask_bridge/src/mcp_servers/env.rs:73-251`).
2. **Child inference configuration.** `hkask-inference` reads provider base URLs,
   API keys, and model settings from its process environment only; there is no
   child-side keychain fallback (`kask/crates/hkask-inference/src/config.rs:122-137,160-169,235-246`).
   This is why media generation stays child-local: the media child receives
   `OPENROUTER_API_KEY` and `DEEPINFRA_API_KEY`, while the editor process does
   not mirror those values into a Kask keyring
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:47-72`).
3. **Sovereignty key storage.** `hkask-keystore` uses `oo7` directly for its
   Secret Service entries (`kask/crates/hkask-keystore/Cargo.toml:12-16`;
   `kask/crates/hkask-keystore/src/keychain.rs:33-34,133-161`). It does not use
   the Rust `keyring` crate or route DB-passphrase access through Zed's
   `CredentialsProvider`.

**Listening sources and offline evidence.** `kask.listening_posts` is a
public-policy registry for operator-authorized sources, not a background
execution grant (`kask/crates/kask_bridge/src/settings.rs:476-505`). Settings →
Kask → Listening Posts exposes the same registry and keeps secrets in the
keychain (`crates/settings_ui/src/pages/kask_page.rs:777-800`). The
`listening` skill rotates only the enabled, explicitly selected posts; its
`nostr_wot` profile requires an operator-selected observer, and its
`offline_chat` profile requires an explicit authorized copy. The standalone
`wa-read` binary parses that copy read-only and has no dependencies
(`kask/crates/wa-read/Cargo.toml:1-11`;
`.agents/skills/listening/profiles/offline-chat.md`). Neither path grants
unattended sending, decryption, or live-client access.

There is one DB passphrase for the SQLCipher stores. The canonical MCP helper
checks injected credentials/environment and then the `hkask-keystore` entry;
missing data-service credentials remain authorization failures rather than silent
fallbacks. Credential writes that feed child env trigger the managed-server
restart path so running children receive the new values.

## 12. Kask Panel (removed)

Deleted — visualization views are inline chat-stream widgets under D18.

---

## 13. Composition & Connection Surfaces (zoom-out review)

The connection surfaces use established patterns (ports-and-adapters, decorator, composition-root DI, zed `Panel`, zed settings/credentials) — correct. This section names them as **one coherent, minimal composition** so the seams are explicit.[^cockburn-hexagonal][^fowler-di]

### 13.1 Governing invariant (dependency direction)

**hKask crates NEVER depend on zed-kask; zed-kask depends on hKask crates.** The **single bidirectional seam** is the zed-kask-side **bridge crate** (`kask/crates/kask_bridge` = D8), which depends on both hKask port traits and zed-kask types and implements every adapter. Every other divergence (D1, D2, D3, D6, D9) _consumes_ a port implemented by the bridge; no hKask crate reaches into zed-kask internals. (Reconciles R9/D9b.) Enforced by `kask/scripts/check-hkask-no-zed-deps.sh` (wired into CI).

### 13.2 Connection surfaces

| Surface | Implementation | Boundary |
|---|---|---|
| Inference chat/vision/embed/list/rerank | `LanguageModelInferencePort` plus inference IPC | MCP child ↔ editor process; Zed `LanguageModelRegistry` stays editor-side (`kask/crates/kask_bridge/src/inference_chat.rs:610-624`) |
| Media generation | `LazyInferencePort::media_generate` → process-local `MediaRouter` | Child-local; no media IPC (`kask/crates/hkask-inference/src/hkask_inference.rs:444-463`) |
| Provider batch QA | Corpus/provider batch implementation | Not an `InferencePort::generate_batch` method and not an IPC bridge surface |
| Tool dispatch | `McpRuntime::invoke` (inherent; the single-implementor `ToolPort` trait was removed 2026-11-24) | Editor-owned runtime → MCP children over stdio (`kask/crates/hkask-mcp/src/runtime.rs`) |
| Memory ingestion | Re-settable agent hook → `BridgeMemoryPort` | Editor thread → curator storage (`curator.db` / `curator-private.db`); chunk embeddings include `passage_text` (`kask/crates/kask_bridge/src/memory/ingest.rs:224-575@write_turn`) |
| Sovereignty keys | `hkask-keystore` → `oo7::Keyring` | Direct Secret Service access (`kask/crates/hkask-keystore/src/keychain.rs:33-34,133-161`) |
| Data-service/provider credentials | Zed credential URLs → filtered child env | Per-server `credentials`/`config_env` allowlists (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`) |

`kask_bridge` is the only crate that depends on both Zed types and hKask port
types. MCP server crates remain Zed-free and communicate with the editor through
stdio and the inference socket.

### 13.3 Composition root and startup

The editor constructs one process-global regulatory graph and one managed MCP
runtime:[^seemann-di]

1. Load `KaskSettings` and set-points.
2. Construct the shared `RegulationLedger` and `CyberneticsLoop`, then pass the
   governed loop into one `McpRuntime` (`crates/zed/src/main.rs:760-910@run`).
3. Wire process-global recorders for agent-path MCP outcomes, skill outcomes,
   and operator feedback to the same ledger (`crates/zed/src/main.rs:943-1015@run`).
4. Start the Cybernetics and Metacognition loops on the GPUI-global Tokio
   runtime (`crates/zed/src/main.rs:1070-1243@run`).
5. Enter deferred provisioning without waiting for account resolution. If the
   current Zed user is available, derive the agent name from it; otherwise use
   `kask` and proceed immediately (`crates/zed/src/main.rs:1436-1451@run`).
6. Launch enabled entries from `BUILT_IN_MCP_SERVERS` as child binaries. Each
   child resolves its own `ServerContext.webid`; absent or invalid
   `HKASK_WEBID` is warned and becomes anonymous
   (`kask/crates/hkask-mcp-server/src/server/transport.rs:95-107`).
7. When the inference model resolves, wire `LanguageModelInferencePort`, the
   local resilience source, and the IPC socket; resynchronize managed children
   after the socket path changes (`crates/zed/src/main.rs:2396-2485@run`).

There is no `KaskCore` singleton and no Kask panel. “Process-global Regulation”
means the editor has one shared ledger/loop graph for all managed dispatch paths;
it does not mean MCP tools execute in-process.

### 13.4 Consolidated divergence map (current numbered D-seams)

Use `DIVERGENCE.md` directly for merge recovery. Its active rows and
retired-number paragraph are the complete classification; §3 records the current
sets without duplicating their implementation prose. In particular:

- D10 is retired because the Kask panel is deleted.
- D25 is a shared `ChatCompletionEventMapper` mapping.
- D34 is absent from the active table; no `generate_batch` bridge exists.
- D35 is the child-local media path and 81-tool media server (`kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:16-21`).
- D38, D49, D50, and D53 are folded into D37, D42, D46, and D54.
- The latest active numbered seam is the final row of `DIVERGENCE.md`'s table.

## 14. Repository Consolidation — full merge into zed-kask

**Decision (§0):** fully merge hKask into the `zed-kask` fork. zed-kask becomes the **single source of truth** for everything hKask is becoming — code, skills, scripts, and docs. The `mdz-axo/hKask` repo is **archived** (read-only reference). This replaces the earlier path-dep/submodule wiring, which dissolved once hKask could no longer compile or run standalone (daemon/ACP/REPL/inference deleted; keep-crates need the in-process bridge + `gpui_tokio`).[^fowler-strangler]

### 14.1 Why (essentialist)

- **hKask crates are not independently shippable** after the deletions — they only compile inside zed-kask. A separate repo for non-standalone crates is friction (cross-repo path-deps, R10 hermeticity, two-clone dev, ownership ambiguity) with no value. P5: a module/repo that can't stand alone shouldn't be kept apart.[^ousterhout]
- **Removes R10 entirely** — no path-deps, no submodule, one clone/build/CI.
- **Strengthens minimal-cost divergence + upstream sync:** under a `kask/` namespace, hKask's crates/skills/scripts/docs are **additive paths upstream doesn't have** → `git merge upstream/main` never touches `kask/` → near-zero conflict. The only upstream-merge surfaces are the D-seams (in zed's tree) and the `[workspace.members]`/`[workspace.dependencies]` arrays.

### 14.2 The `kask/` namespace (ours vs upstream)

Everything hKask lives under one top-level dir so "ours" is isolated from "upstream":

```
zed-kask/
├── .agents/skills/    # 73 executable SKILL.md specifications
├── crates/            # upstream zed + isolated D-seam edits
├── extensions/        # upstream
└── kask/              # ── OURS (additive; upstream never touches here) ──
    ├── crates/        # 30 top-level entries (27 hkask-* + dme-harness + kask_bridge + wa-read)
    ├── mcp-servers/   # the 13 on-disk servers (279 tools; curator may be unloaded via override)
    ├── registry/      # 65 prompt-template directories (255 .j2 templates) under registry/templates/
    ├── scripts/       # check-hkask-no-zed-deps.sh + hKask admin/build scripts
    └── docs/          # ← documentation home (see 14.3)
```

zed-kask's `Cargo.toml` adds `kask/crates/*` + `kask/mcp-servers/*` as workspace members and merges hKask's `[workspace.dependencies]` into its own. The bridge crate `kask_bridge` (D8) lives under `kask/crates/` too — it's ours, not upstream's.

### 14.3 Documentation home (`kask/docs/`)

All Kask documentation lives **inside zed-kask** under `kask/docs/`. Completed plans and superseded snapshots are folded into active documents or deleted (`git rm`), leaving `plans/` only for operator-retained `Proposed` work. `DOCUMENTATION_STANDARDS.md` §3 caps `kask/docs/` at fewer than 80 files with a working target of 70 files:

- `kask/docs/architecture/` — this plan (`zed-host-architecture-plan.md`), the memory system ([`memory-system-specification.md`](memory-system-specification.md)), standardized artifact storage, the agent system prompt catalogue, principles, ADRs.
- `kask/docs/reference/` — reference documentation (MCP servers incl. the forecasting stack, settings, regulation spans, skills).
- `kask/docs/diataxis/` — per-crate Diataxis documentation set.
- `kask/docs/diagrams/` + `kask/docs/DIAGRAMS_INDEX.md` — diagram sources and index.
- `DIVERGENCE.md` stays at the zed-kask **repo root** (the fork's headline doc, referenced on every sync) and points into `kask/docs/` for detail.
  The `mdz-axo/hKask` repo is archived with a `README.md` pointing to `zed-kask/kask/`.

Completed plan and explanation content was repointed: memory → `kask/docs/architecture/memory-system-specification.md`, forecasting → `kask/docs/reference/mcp-servers/README.md#the-forecasting-stack-three-layer-architecture`, and the implemented inference-Regulation loop → `kask/docs/diataxis/hkask-regulation/{explanation,reference}.md`.

### 14.4 Migration (complete)

The repository consolidation is complete: hKask keep-crates, MCP servers, skills registry, scripts, and docs are all under `kask/` in zed-kask. The `mdz-axo/hKask` repo is archived. `DIVERGENCE.md` lives at the repo root.

### 14.5 Connection surfaces (§13)

- **§13.1 invariant still holds:** hKask crates (under `kask/crates/hkask-*`) still must NOT depend on zed crates (under `crates/`); `kask_bridge` (under `kask/crates/`) is still the sole bidirectional seam. One repo, same rule.
- **CI script:** `kask/scripts/check-hkask-no-zed-deps.sh` enforces the dependency invariant (denylist-name check is the real gate).
- **Upstream sync:** conflicts only in the D-seam files + `[workspace.members]`/`[workspace.dependencies]`. `kask/` is additive → never conflicts. `DIVERGENCE.md`: "everything under `kask/` is ours; everything else is upstream."

### 14.6 Migration notes

The repository consolidation is complete. `DIVERGENCE.md` lives at the repo root (the authoritative divergence surface record). The `kask/` namespace isolates hKask from upstream. The `kask/scripts/check-hkask-no-zed-deps.sh` CI script enforces the dependency invariant.

---

## 15. Private inference and memory privacy (FR-3/FR-4 contract)

> Consolidated 2026-12-09 from the D-2 requirements contract and the M5
> read-side execution record (the source plan is deleted; git history is the
> archive). FR-1, FR-2 and FR-5 — the kask-side serving
> stack — were superseded by operator ruling 2026-11-11: private inference is
> served by the local Ollama or llama.cpp install through the editor's built-in
> providers; the live record is `DIVERGENCE.md` D9 and D100. No open operator
> decisions remain.

| FR | Subject | Status | Live enforcement |
| --- | --- | --- | --- |
| FR-3 | Routing, surfaced and PI-controlled | **In force, implemented** | Fixed routing set `PRIVATE_THREAD_LOCAL_PROVIDERS` (`ollama`, `llama.cpp`) admitted through `is_private_thread_local_model` (`crates/agent/src/thread.rs:247-273`); D100; private threads disable external-network MCP servers |
| FR-4 | Memory privacy invariants | **In force, implemented** | Ingest provenance stamping (`kask/crates/kask_bridge/src/memory/ingest.rs:60,218`), the `Visibility` provenance mark (`kask/crates/hkask-types/src/visibility.rs:87-119`), and the M5 read-side decorator (`kask/crates/hkask-mcp-server/src/server/call_provenance.rs:1`, `kask/crates/hkask-mcp-server/src/server/transport.rs:149`) |

Verification oracles: FR-3's routing pins live in code and D100
(`only_local_ollama_and_llama_cpp_models_serve_a_private_thread`,
`retired_keys_parse_and_cannot_widen_the_set`); FR-4's read side was
adjudicated by the M5-A landing on 2026-11-05 (ingest + injector +
store-split amendment). Corpus, media, and kata-kanban content remain off the
thread-routing axis in v1 as ruled stated limits.

## References

[^fowler-strangler]:
    Fowler, M. (2004). _StranglerFigApplication_. https://martinfowler.com/bliki/StranglerFigApplication.html
    Cited for the incremental-migration pattern underlying the minimal-cost divergence fork strategy, the named divergence surface, and the repository consolidation.

[^conway]:
    Conway, M. E. (1968). How do committees invent? _Datamation_, 14(4), 28–31. https://www.melconway.com/research/committees.html
    Cited for Conway's Law — the fork's three divergence areas mirror the organizational boundary between the Zed and hKask development surfaces.

[^ousterhout]:
    Ousterhout, J. (2021). _A philosophy of software design_ (2nd ed.). Yaknymer Press. https://web.stanford.edu/~ousterhout/cgi-bin/book.php
    Cited for the deep-module principle (high benefit/cost ratio, minimal interface) applied to the essentialist split, app-identity separation, and repository consolidation rationale.

[^anthropic-mcp]:
    Anthropic, PBC. (2024). _Model context protocol specification_. https://modelcontextprotocol.io/specification
    Cited for the MCP protocol governing the 14 built-in MCP servers in the load set (13 workspace + external Ardia).

[^fowler-di]:
    Fowler, M. (2004). _Inversion of control containers and the dependency injection pattern_. https://martinfowler.com/articles/injection.html
    Cited for the dependency injection pattern applied to the kask settings/configuration seam and the composition surfaces.

[^cockburn-hexagonal]:
    Cockburn, A. (2005). _Hexagonal architecture_. https://alistaircockburn.us/hexagonal-architecture/
    Cited for the ports-and-adapters pattern that structures the complete port set between zed-kask and hKask.

[^seemann-di]:
    Seemann, M., & van Deursen, S. (2019). _Dependency injection principles, practices, and patterns_. Manning Publications. https://www.manning.com/books/dependency-injection-principles-practices-patterns
    Cited for the composition-root DI pattern — the startup sequence that constructs and wires all hKask components.
