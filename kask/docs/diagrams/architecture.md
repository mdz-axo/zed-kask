---
title: "hKask Architecture Diagrams — Ontology Bridge, Skill/MCP/Lisp Seam, Credentials, Tool Port, Event Store, Viz-Core, Skill Learning Loop"
audience: [architects, developers, agents]
last_updated: 2026-12-26
version: "1.5.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle]
---

# hKask Architecture Diagrams

Consolidated reference-quadrant architecture diagrams. Each section folds a
former standalone diagram file; unique `DIAGRAM_ALIGNMENT` IDs are preserved
from the originals. Every diagram was re-verified against current code on
2026-09-28; regenerated diagrams carry a note naming what drifted.

## Ontology Bridge

The ontology bridge is a single shared crate (`hkask-bridge-ontology`) that
owns all ontology vocabulary and the domain-selection logic. No ontology
vocabulary lives inside any MCP server; every crate that does tagging or
anchoring depends on this crate.

**Regenerated (2026-12-26):** the crate is organized around the P8.3
ladder — `data_cube.rs` (RDF Data Cube), `derived.rs` (335 `DerivedConcept` entries),
`ontology_graph.rs`, `published.rs` (89 pinned sources in `sources/SOURCES.lock`), `rdf.rs`, `schema_org.rs`,
`term_resolution.rs`, and `validation.rs` (`kask/crates/hkask-bridge-ontology/src/hkask_bridge_ontology.rs:73-94` —
17 `pub mod` entries, including `disambiguation` and `validation`). The dependent set spans **19 crates**: 5 `kask/crates/` (`hkask-condenser`, `hkask-kata-kanban`, `hkask-media`, `hkask-types`, `kask_bridge`), 3 Zed-side crates (`crates/agent`, `crates/hkask-composition-graph-widget`, `crates/hkask-media-widget`), and the 11 ontology-dependent members of the 12-server built-in MCP fleet; `hkask-mcp-git-nostr` has no ontology dependency.

```mermaid
flowchart TD
    subgraph shared["hkask-bridge-ontology crate"]
        axis["axis.rs - domain dispatch"]
        subgraph vocab["Pinned vocabulary modules"]
            data_cube["data_cube.rs - Data Cube"]
            dc_bibo["dc_bibo.rs - DC + BIBO + CiTO"]
            golem["golem.rs - GOLEM"]
            ml_schema["ml_schema.rs - ML-Schema"]
            omc["omc.rs - OMC"]
            pko["pko.rs - PKO"]
            schema_org["schema_org.rs - schema.org"]
            sepio["sepio.rs - SEPIO"]
            sumo["sumo.rs - SUMO upper"]
        end
        subgraph ladder["Ladder and graph modules"]
            derived["derived.rs - 335 concepts"]
            disambiguation["disambiguation.rs - sense disambiguation"]
            ontology_graph["ontology_graph.rs - BFS walk"]
            published["published.rs - 89 sources"]
            rdf["rdf.rs - RDF core"]
            term_resolution["term_resolution.rs - P8.3"]
            validation["validation.rs - claim validation"]
        end
    end
    subgraph kask_deps["kask crates (5)"]
        condenser["hkask-condenser"]
        kanban_lib["hkask-kata-kanban"]
        media_lib["hkask-media"]
        types["hkask-types"]
        bridge["kask_bridge"]
    end
    subgraph zed_deps["zed crates (3)"]
        agent["crates/agent"]
        composition_graph["hkask-composition-graph-widget"]
        media_widget["hkask-media-widget"]
    end
    subgraph srv_deps["MCP servers (11)"]
        corpus["hkask-mcp-corpus"]
        curator["hkask-mcp-curator"]
        exper["hkask-mcp-experimentation"]
        kata_kanban["hkask-mcp-kata-kanban"]
        media["hkask-mcp-media"]
        nblossom["hkask-mcp-nostr-blossom"]
        nclient["hkask-mcp-nostr-client"]
        nrelay["hkask-mcp-nostr-relay"]
        research["hkask-mcp-research"]
        scenarios["hkask-mcp-scenarios"]
        wallet["hkask-mcp-wallet"]
    end
    kask_deps --> shared
    zed_deps --> shared
    srv_deps --> shared
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ONT-001
verified_date: 2026-12-26
verified_against: kask/crates/hkask-bridge-ontology/src/hkask_bridge_ontology.rs:73-94; kask/crates/hkask-bridge-ontology/src/derived.rs:39-3458 (335 entries); kask/crates/hkask-bridge-ontology/src/validation.rs; kask/crates/hkask-condenser/Cargo.toml:14; kask/crates/hkask-kata-kanban/Cargo.toml:18; kask/crates/hkask-media/Cargo.toml:13; kask/crates/hkask-types/Cargo.toml:28; kask/crates/kask_bridge/Cargo.toml:20; crates/agent/Cargo.toml:52; crates/hkask-composition-graph-widget/Cargo.toml:16; crates/hkask-media-widget/Cargo.toml:31; kask/scripts/build/mcp-servers.txt
status: VERIFIED
-->

### The dual-axis / domain-supplement dispatch

`select_ontology_anchor` matches the domain hint by keyword token (exact,
prefix, or `_`/space-delimited token — no substring false positives) and
returns `Some` with a `DualAxis` anchor (DC+BIBO or PKO) or a
`DomainSupplement` anchor (DataCube, SEPIO, GOLEM, ML-Schema, OMC, or an
explicit SUMO mapping). Unknown and empty hints return `None`.

**Current v4 dispatch:** financial and other unmapped hints return `None`.
Only explicitly cube-shaped output (`data_cube` / `data-cube` /
`statistical_cube`) takes the RDF Data Cube anchor; other statistical hints
return `None`. Media tool-name tokens select OMC, scenario and forecast hints
select PKO, and `wallet` has no explicit mapping and returns `None`. An
explicit `sumo` hint alone selects the legitimate `sumo:Entity` mapping.

```mermaid
flowchart TD
    domain["domain hint from server or call"] --> select["select_ontology_anchor token match"]
    select -->|"data_cube / statistical_cube"| dcube_anchor["DataCube data_cube::DATA_SET"]
    select -->|"science / research / hypothesis"| sepio_anchor["SEPIO + DC text"]
    select -->|"narrative / persona / corpus"| golem_anchor["GOLEM golem::WORK"]
    select -->|"training / ml / sweep / lora"| ml_anchor["ML-Schema + DC dataset"]
    select -->|"media / image / video / audio"| omc_anchor["OMC omc::CREATIVE_WORK"]
    select -->|"kanban / skill / curator / kata"| pko_anchor["PKO dual-axis procedure"]

    select -->|"file / web / registry"| dc_anchor["DC+BIBO dual-axis text"]
    select -->|"explicit sumo hint"| sumo_anchor["SUMO sumo::ENTITY - explicit mapping"]
    select -->|"empty or unknown hint"| no_resolution["None - no ontology tag"]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ONT-002
verified_date: 2026-12-26
verified_against: kask/crates/hkask-bridge-ontology/src/axis.rs:150-293
status: VERIFIED
-->

## Skill ↔ MCP ↔ Lisp Capabilities Seam

The three coupled surfaces: the **skill system** (D1, upstream-Zed body
injection), the **MCP server wiring** (D3), and the **Lisp capabilities
layer** (the `lisp_eval` tool's deterministic primitive). Native background
input decoding/evaluation uses one cooperative cancellation flag, mandatory
teardown and cleanup join, with publication/weak pending-owner guards. Raw/pure
APIs are unchanged; titles read form only and copying/display stay foreground.
[Document bounds and nonpreemptible phases](../reference/lisp-eval-dialect.md#numeric-admission-and-limits)
are not hard time/heap/concurrency guarantees. No host/IPC lisp path exists —
native decode/evaluation runs in-process. H8
direct/routed corpus queries share one body: only Lisp options are offloaded and
observe request-context cancellation, leaving downstream inference/retrieval/generation
alone. Explicit rmcp cancel reaches the worker; plain EOF does not immediately
signal it (tested context cancellation follows service-owner teardown after drain).
There is no immediate disconnect or service-shutdown-worker-join promise.
H4C measurements remain deferred; H6 native Stop validation was not performed;
installed live build `1c247be309` predates H7/H8. No new runtime, service,
dependency, cache or configuration. The diagram's native background path does not
imply native cleanup-join semantics for either Tokio adapter.

**Correction (2026-09-28):** the widget→agent compose-back seam (D21) was
retired with commit `fa95c2b8c7` — the `hkask-conversation-injector` crate
and the "I disagree" affordances are deleted. The surviving widget dispatch
path is direct tool dispatch through `hkask_tool_invoker::ToolInvoker` (no
conversation injection).

```mermaid
architecture-beta
    group skill(cloud)[Skill System D1]
    group mcp(cloud)[MCP Server Wiring D3]
    group lisp(cloud)[Lisp Capabilities]
    group agent(cloud)[Agent Tool-Use Loop]

    service skilltool(agent)[SkillTool::run]
    service envelope(agent)[render_skill_envelope]
    service read_body(skill)[read_skill_body]
    service render_template(skill)[render_template tool]

    service lisp_eval(lisp)[lisp_eval tool]
    service lisp_runtime(lisp)[eval_sandboxed_with_cancellation]

    service thread(agent)[Thread::enabled_tools]
    service list_mcp_tools(agent)[list_mcp_tools tool]

    service mcp_runtime(mcp)[McpRuntime]
    service call_cap(mcp)[CallCapManager]
    service servers(mcp)[13 built-in MCP servers]

    service unwrap(agent)[unwrap_tool_envelope]

    skilltool --> read_body: reads SKILL.md body
    skilltool --> envelope: injects body
    envelope --> agent: model follows skill
    agent --> render_template: prompt scaffolding
    agent --> lisp_eval: deterministic checks
    lisp_eval --> lisp_runtime: cooperative eval

    thread --> mcp_runtime: registered surface
    list_mcp_tools --> thread: pull discovery
    mcp_runtime --> call_cap: charge_call_metered
    mcp_runtime --> servers: stdio dispatch
    mcp_runtime --> unwrap: content envelope
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ARCH-SKILL-MCP-LISP-001
verified_date: 2026-12-26
verified_against: crates/agent/src/tools/skill_tool.rs; crates/agent_skills/agent_skills.rs; crates/agent/src/tools/lisp_eval_tool.rs; crates/agent/src/tools/render_template_tool.rs; crates/agent/src/thread.rs; crates/agent/src/tools/list_mcp_tools_tool.rs; kask/crates/hkask-lisp/src/hkask_lisp.rs; kask/crates/hkask-mcp/src/tool_port.rs; kask/crates/hkask-mcp/src/runtime.rs; kask/crates/hkask-regulation/src/energy.rs; kask/crates/hkask-types/src/tool_response.rs; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-518
status: VERIFIED
-->

The two dispatch paths into `McpRuntime::invoke`:

| Caller | Entry point | Action | Resolves to |
| --- | --- | --- | --- |
| Agent tool-use loop (LLM-decided) | `Thread::enabled_tools` (profile + delegation filters, D44 — no per-turn router; a small local model gets six file tools and no MCP tools, D107) | LLM emits a tool_use event | `McpRuntime::invoke` under the agent's `WebID` |
| Widget direct dispatch | `hkask_tool_invoker::ToolInvoker` impls | UI gesture (kanban board move) | `McpRuntime::invoke` under the `kask-panel` persona |

Both first pass the input-schema binding check, then share the same metering
(`CallCapManager::charge_metered`), `reg.tool.*` span emission, and
`unwrap_tool_envelope` result seam. The only authorization-related
pre-dispatch refusal is `ToolPortError::EnergyBudgetExceeded` (the
runaway-loop breaker); schema-invalid input is a separate
`invalid_argument` refusal. The model decides every tool call; skills do not
dispatch MCP tools deterministically.

The 13 built-in MCP servers are enumerated by `BUILT_IN_MCP_SERVERS` in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`: the 12 workspace packages
`corpus`, `curator`, `experimentation`, `git-nostr`, `kata-kanban`, `media`,
`nostr-blossom`, `nostr-client`, `nostr-relay`, `research`, `scenarios`, `wallet`,
plus external `ardia` (`ardia mcp`).

## Nostr and Git-Nostr Transport

NIP-34 Git transport is Rust-native. `hkask-git-nostr` parses `nostr://`
repository references and builds/validates NIP-34 events;
`hkask-mcp-nostr-client` resolves verified announcements to clone URLs and
publishes editor-signed events; the editor runs ordinary Git against the
selected object store with Nostr signing variables scrubbed from every child.
No Go toolchain, external helper, or `GIT_NOSTR_SIGNER_SOCKET` is part of the
product.

```mermaid
flowchart TD
    remote["nostr:// repository reference"] --> parse["hkask-git-nostr parse"]
    parse --> resolve["nostr-client verified resolution"]
    resolve --> urls["Advertised clone URLs"]
    urls --> git["Editor Git child, secrets scrubbed"]
    git --> store["Git object store"]
    resolve --> relays["NIP-34 relays"]
    editor["Editor signer"] --> relays
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-NOSTR-GIT-001
verified_date: 2026-12-26
verified_against: kask/crates/hkask-git-nostr/src/hkask_git_nostr.rs (parse and event builders); kask/mcp-servers/hkask-mcp-nostr-client/src/server/repository.rs (verified resolution); crates/util/src/command.rs:23-35 (child scrub)
status: VERIFIED
-->

### Related

- [Installation and update procedure](../../../README.md)
- [Nostr Client MCP Server Reference](../reference/mcp-servers/nostr-client.md)
- [Nostr Relay MCP Server Reference](../reference/mcp-servers/nostr-relay.md)

## Credential Resolution Chain

API keys are stored in zed's `CredentialsProvider` keychain — one key,
one location: data-service keys under `kask://credentials/<key>`,
inference-provider keys at their provider `api_url` slots.
`build_mcp_server_env` reads both slot kinds and injects as env vars into
MCP server child processes. The server's `resolve_credential` reads API
keys from env only — there is no keychain fallback for API keys.
`HKASK_DB_PASSPHRASE` resolves via the canonical 2-tier helper
(ctx.credentials → env → `kask://credentials/hkask_db_passphrase`) —
one passphrase covers every SQLCipher DB.
Writes/deletes to any credential URL that feeds MCP server env must call
`nudge_mcp_servers` to re-fire the `SettingsStore` observer and restart
changed servers. Verified current 2026-08-31.

```mermaid
erDiagram
    MCP_SERVER ||--o{ SERVER_CONTEXT : "constructed with"
    SERVER_CONTEXT ||--|| CREDENTIALS_MAP : "ctx.credentials HashMap"
    MCP_SERVER ||--|| RESOLVE_DB_PASSPHRASE_MCP : "resolves DB passphrase"
    RESOLVE_DB_PASSPHRASE_MCP ||--o{ CREDENTIALS_MAP : "tier 1 ctx.credentials"
    RESOLVE_DB_PASSPHRASE_MCP ||--|| RESOLVE_CREDENTIAL : "tier 2 resolve_credential"
    RESOLVE_CREDENTIAL ||--o{ ENV_VAR : "SecretRef::env"
    RESOLVE_CREDENTIAL ||--o{ KEYCHAIN : "SecretRef::keychain"
    KEYCHAIN ||--|| KEYCHAIN_RESOLVE : "keychain::resolve_db_passphrase"
    KEYCHAIN_RESOLVE ||--|| KEYCHAIN_STRING : "resolve_db_passphrase_string"

    CREDENTIALS_PROVIDER ||--o{ KASK_URL : "kask://credentials/hkask_db_passphrase"
    KASK_URL ||--|| PROVISION_LAUNCH : "provision_db_passphrase at launch"
    PROVISION_LAUNCH ||--|| KEYCHAIN_STRING : "reads provisioned passphrase"
    PROVISION_LAUNCH ||--o{ CREDENTIALS_MAP : "populates ctx.credentials"

    SETTINGS_UI ||--o{ KASK_URL : "write_credential / delete_credential"
    SETTINGS_UI ||--|| NUDGE : "nudge_mcp_servers(cx)"
    NUDGE ||--|| SETTINGS_STORE : "SettingsStore::notify_observers"
    SETTINGS_STORE ||--|| SYNC_RUNTIME : "sync_kask_mcp_runtime_servers"
    SYNC_RUNTIME ||--|| BUILD_ENV : "build_mcp_server_env"
    BUILD_ENV ||--o{ MCP_SERVER : "restarts changed servers"

    MCP_SERVER {
        string server_id
        string webid
    }
    SERVER_CONTEXT {
        hashmap credentials
        string webid
    }
    RESOLVE_DB_PASSPHRASE_MCP {
        string fn "resolve_db_passphrase(&credentials)"
        error permission_denied "if both tiers empty"
    }
    NUDGE {
        string fn "nudge_mcp_servers(cx)"
        string effect "SettingsStore::notify_observers"
    }
    BUILD_ENV {
        string fn "build_mcp_server_env_with_sweep"
    }
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ERD-CREDENTIAL-RESOLUTION-001
verified_date: 2026-12-26
verified_against: kask/crates/hkask-mcp-server/src/server/credentials.rs:28,80; kask/crates/hkask-mcp-server/src/server/context.rs:54; kask/crates/hkask-keystore/src/keychain.rs:1241,1256; kask/crates/kask_bridge/src/identity.rs:133; kask/crates/kask_bridge/src/mcp_servers/env.rs:93; crates/settings_ui/src/pages/kask_page.rs:330
status: VERIFIED
-->

The 2-tier chain: `hkask_mcp_server::server::resolve_db_passphrase(&credentials)`
returns `McpToolError::permission_denied` naming the env var and keychain URL
when both tiers are empty — a missing credential is an authorization failure,
not a transient unavailability. `provision_db_passphrase`
(`kask/crates/kask_bridge/src/identity.rs:133`) is idempotent (env override →
existing keychain entry → generated per-install passphrase) and runs at governed MCP
server launch (`kask/crates/kask_bridge/src/mcp_servers/env.rs:93@build_mcp_server_env_with_sweep`); a failed
provision logs a `tracing::warn!` naming the env var and the server fails
with `permission_denied` at tool time.

## hKask Tool Port

The dispatch seam is `McpRuntime::invoke` (inherent method; the single-implementor
`ToolPort` trait was removed 2026-11-24, `e25a006`). The `hkask-mcp/src/tool_port.rs`
module keeps the shared `ToolPortError` type folded there from the deleted
`hkask-tool-port` crate on 2026-11-07 (commit `9b6b648a20`); there is no `ToolPort`
trait, no `ToolInfo` wrapper, and no authorization check — the per-call capability
gate and the FIDES taint lattice were removed 2026-08-12, and the dead
`get_tool_info` accessor was replaced by the `registered_servers()` snapshot of
`McpTool` definitions. `McpRuntime::invoke` first validates arguments against
the discovered input schema, then meters the call and dispatches it. Schema
validation is not authorization; the only authorization-related pre-dispatch
refusal is the runaway-loop breaker. Verified current 2026-12-16.

```mermaid
classDiagram
    class McpTool {
        +name: String
        +description: String
        +input_schema: Value
    }

    class ToolPortError {
        <<enumeration>>
        +EnergyBudgetExceeded(String)
        +NotFound(NotFound)
        +Unavailable(String)
        +Interrupted(String)
        +InvocationFailed {detail, kind}
    }

    class McpRuntime {
        -entries: HashMap
        -governance: Option
        +with_governance(cybernetics, sink) McpRuntime
        +start_server_with_env(server, command, env)
        +stop_server(server)
        +tool_surface_changes()
        +registered_servers() Vec~McpTool~
    }

    class CallCapManager {
        +charge_metered(agent) CallMeterOutcome
    }

    class CallMeterOutcome {
        <<enumeration>>
        Charged
        AutoRegistered
        CeilingReached { ceiling: u32 }
    }

    McpRuntime ..> ToolPortError : returns (inherent invoke)
    McpRuntime ..> McpTool : registered_servers snapshot returns
    McpRuntime ..> CallCapManager : charges via CyberneticsLoop
    CallCapManager ..> CallMeterOutcome : returns
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-CAP-001
verified_date: 2026-12-26
verified_against: kask/crates/hkask-mcp/src/tool_port.rs:26 (ToolPortError); kask/crates/hkask-mcp/src/runtime.rs:314 (McpTool),1078 (with_governance),1174 (registered_servers),1208 (tool_surface_changes),1283 (start_server_with_env),2396 (stop_server),2525 (invoke),2573 (invoke_governed); kask/crates/hkask-regulation/src/energy.rs:36 (DEFAULT_RUNAWAY_CALL_CEILING),40 (CallMeterOutcome),262-288 (charge_metered)
status: VERIFIED
-->

Authority lives outside this crate: the parent-held delegation grant
(`kask.mcp.delegated_tools` → `delegation_grants.rs`) intersected with the
request's tool narrowing at the inference IPC `create_worktree_thread`
dispatch, and the per-server MCP env/credential allowlists. `invoke`'s
`agent: WebID` is an
accounting identity, not a credential.

## hKask Event Store

The `hkask-event-store` crate was removed 2026-10-31 with the rollout-impact
pathway (operator ruling, completing the D33 swarm retirement): its only
production consumer was the swarm-era rollout regression monitor wired via
`kask_bridge/src/rollout_event_bridge.rs`, and both the monitor and the
swarm server that wrote `mcp/swarm/events.db` were already gone. The
`hkask-regulation` event-source contract was removed in the same pass.

## hKask Viz-Core

`hkask-viz-core` is the D18 composition root for the viz widgets. It
composes every widget into one `BlockRenderer` callback and caches widget
entities by a hash of the block body so state survives the per-token
re-renders of the streaming chat.

**Corrections (2026-08-28, updated 2026-10-28, 2026-12-26):** the per-widget `create_*`
factory functions were replaced by a `VizWidget` trait (`VIZ_TAG` /
`LOG_PREFIX` / `parse_body` / `viz_of` / `new_widget`) with a shared
`try_create` guard and an ordered `viz_factories()` registry — now of **three**
widgets (graph, kanban, scenarios; the portfolio and spreadsheet widgets
were removed with their capabilities 2026-10-15, and the swarm widget with
the swarm capability 2026-10-28).
On a `VizCache` miss, `block_renderer` tries media first via
`shared_media_widget` (backed by a separate 32-entry strong `MediaCache`
keyed by stable `gallery_asset_id` or body, calling
`hkask_media_widget::create_media_widget` on miss and driving visibility
heartbeats `mark_visible`/`suspend`), then iterates the registered viz
widgets (discriminate on `viz`).
`CachedWidget` is a single erased render closure (replacing the former
per-variant enum).

```mermaid
classDiagram
    class BlockRenderer {
        <<interface>>
    }
    class block_renderer {
        +block_renderer() BlockRenderer
    }
    class VizWidget {
        <<trait>>
        type Block
        const VIZ_TAG
        const LOG_PREFIX
        fn parse_body(body)
        fn viz_of(parsed)
        fn new_widget(parsed, cx)
    }
    class try_create {
        +try_create~T: VizWidget~(body, cx) Option~CachedWidget~
    }
    class viz_factories {
        +ordered registry of 3 factories
    }
    class CachedWidget {
        <<erased closure>>
        +render() AnyElement
    }
    class VizCache {
        +widgets: HashMap~u64, CachedWidget~
        +order: VecDeque~u64~
        +get(key) Option~CachedWidget~
        +insert(key, widget)
    }
    class MediaCache {
        +widgets: HashMap~String, Entity~MediaWidget~~
        +order: VecDeque~String~
        +get(key) Option~Entity~MediaWidget~~
        +insert(key, entity) Option~Entity~MediaWidget~~
    }
    class shared_media_widget {
        +shared_media_widget(body, window, cx) Option~Entity~MediaWidget~~
    }
    class cache_key {
        +cache_key(body) u64
    }
    class create_media_widget {
        +hkask_media_widget kind-first
    }

    block_renderer ..> VizCache : thread-local LRU max 32
    block_renderer ..> cache_key
    block_renderer ..> shared_media_widget : tries first on miss (needs Window)
    shared_media_widget ..> MediaCache : Asset ID / body LRU max 32
    shared_media_widget ..> create_media_widget : creates on miss, marks visible
    block_renderer ..> viz_factories : iterates on miss
    viz_factories ..> try_create
    try_create ..> VizWidget : guard, parse, VIZ_TAG check, construct
    VizCache o-- CachedWidget : holds strong refs
    VizWidget <|.. GraphWidget : viz event_tree
    VizWidget <|.. KanbanWidget : viz kanban
    VizWidget <|.. ScenariosWidget : viz scenarios
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-CORE
verified_date: 2026-12-26
verified_against: crates/hkask-viz-core/src/hkask_viz_core.rs:59-398 (BlockRenderer, VizWidget, CachedWidget, MediaCache, shared_media_widget, VizCache, block_renderer); crates/hkask-media-widget/src/hkask_media_widget.rs; crates/agent_ui/src/agent_ui.rs; crates/agent_ui/src/conversation_view.rs:4047-4068; crates/zed/src/main.rs:2841
status: VERIFIED
-->

**Selection order** (intentional): media (`kind`) first, then graph
(`viz: "event_tree"`), kanban (`viz: "kanban"`), scenarios
(`viz: "scenarios"`). The viz
tags are disjoint, so factory order is arbitrary. A body claimed by none
returns `None` and falls through to the default code-block renderer.

**Wiring seam:** `crates/zed/src/main.rs` registers
`hkask_viz_core::block_renderer` through
`agent_ui::set_media_block_renderer_factory`;
`crates/agent_ui/src/conversation_view.rs` applies the registered callback in
`render_agent_markdown`.

## Skill Learning Loop

How the agent and the Curator turn skill and tool use into durable
improvements. It is a cybernetic feedback loop (`onto_anchor` → derived
`cybernetic_feedback_loop`: sense → compare against a set point → act → the
effect is sensed again). The **`gemba-walk` skill** is the one evaluation
mechanism; its **gemba walk** phase on the **`Gemba walk` board** is where
skills are evaluated and proposals decided. Evaluation is separated from
execution (operator ruling 2026-09-24, Goodhart's law): executing sessions
record and propose, but only the review records verdicts and accepts changes.

Operator rulings 2026-09-26: capture is always on and covers every agent's
skill use; proposal authority is the operator's by default and may be granted
to the Curator; accepted work is executed by a spawned agent with clear
instructions; nothing is done until verified unless the operator or Curator
explicitly skips verification.

```mermaid
flowchart TD
    subgraph Observe["Observe (always on)"]
        A[Skill activation - SkillTool / host skill] -->|record_skill_outcome| O1[reg.skill.id.outcome - success, invoker]
        B[Tool failure while a skill is active - Thread run_tool] -->|record_skill_tool_failure| O2[reg.skill.id.tool_failure - invoker, tool, error]
        C[Curator classifies an issue] -->|curator_report_skill_use_issue| O3[skill_use_issue h_mem - failure_origin]
        G[Native human goal closure] -->|durable host drainer| O4[Separate findings and optional forecast projection]
    end
    subgraph Evaluate["Evaluate - gemba-walk"]
        S[curator_status - board cards not Done, log cap] --> R[Gemba walk board - alert cards triaged in standard columns]
        R --> W[Gemba walk - reg_query reg.skill, issue memories, proposal cards]
        W --> V[record_skill_feedback - operator verdict, Curator session only]
        FD[Feedback drift sense - outcome or operator acceptance decline] -->|skill_feedback_drift condition| R
                LV[S4 label-validity sense - outcome >= 85 pct vs operator <= 50 pct, 5/3 floor] -->|skill_label_validity condition| R
    end
    subgraph Propose
        P1[skill-maintenance proposal - board card]
        P2[delegated kanban task - schema evolution]
        P3[memory_insert / therapy - lessons and reification]
    end
    subgraph Execute["Execute and verify"]
        D[Decision - operator, or Curator under recorded grant] --> K[Same board card assigned or delegated to a spawned agent]
        K --> T[Before and after evidence attached; move to Review]
        T -->|kanban_task_verify by authorized reviewer| Done[Done]
        T -->|unverified| W
    end
    O1 --> W
    O1 --> LV
    O2 --> W
    O3 --> W
    O4 --> W
    V --> LV
    W --> P1
    C --> P2
    P1 --> D
    P2 --> K
    P3 --> W
    Done -->|next skill use is observed again| A
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ARCH-LEARNING-LOOP-001
verified_date: 2026-12-26
verified_against: crates/agent/src/tools/skill_tool.rs; crates/agent/src/agent.rs:6212-6224; crates/agent/src/thread.rs; crates/agent/src/kask_thread_state.rs; crates/zed/src/main.rs; kask/crates/kask_bridge/src/memory/curator_stores.rs; kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs; kask/crates/hkask-regulation/src/cybernetics_loop/directive.rs; kask/crates/hkask-regulation/src/metacognition.rs:66-77,537-705; crates/agent/src/curator_agent_server.rs:96-116,908-912,985-994
status: VERIFIED
-->

| Stage | Surface | Record | Who acts |
|-------|---------|--------|----------|
| Observe | `SkillTool` / `activate_delegated_skill` | `reg.skill.<id>.outcome` with `invoker` (`Curator`, `Zed Agent`, `delegated`) | automatic |
| Observe | `Thread::run_tool` (active skill set) | `reg.skill.<id>.tool_failure` — unclassified evidence | automatic |
| Observe | `curator_report_skill_use_issue` | `skill_use_issue:<skill>` h_mem with `failure_origin` | Curator, unprompted |
| Observe | native `kanban_goal_close` | Retained human choice, blinded findings and optional forecast projection (D58) | human ActionChoice; host drainer |
| Sense (S4) | `MetacognitionLoop::sense_feedback_drift` | `skill_feedback_drift:{skill_id}` on outcome/operator decline and `skill_label_validity:{skill_id}` on `outcome >= 85%` (`>= 5` spans) vs `operator_feedback <= 50%` (`>= 3` spans); delivered to the review board | automatic |
| Evaluate | `gemba-walk` (triage, then gemba walk) | one `Gemba walk` board + `reg.skill.<id>.operator_feedback` | operator with Curator |
| Propose | `skill-maintenance`, delegated kanban task (schema evolution), `memory_insert` / `therapy` | proposal card, kanban task, curator memory | Curator / agent |
| Execute | same card assigned or delegated to a spawned agent | card comments and deliverables | delegated agent |
| Verify | `kanban_task_verify` in Review | evidence on card, then Done; unverified stays open | operator or Curator under recorded grant |

The review is started by the operator, or by the Curator when `curator_status`
shows escalations awaiting review or algedonic-log cap pressure. There is no
separate trigger: new records wait for the next review.

## See also

- [Kanban state diagrams](./ui-widgets.md#kanban-state-diagrams) — task status lifecycle, move controller
- [UI widget diagrams](./ui-widgets.md) — per-widget class diagrams
- [MCP dispatch diagrams](#mcp-runtime-invoke--metering-and-dispatch-flow) — invoke path and tool-call sequence
- [Ontology Bridge Reference](../reference/ontology-bridge.md) — the API reference for the crate


## MCP Runtime Invoke — Metering and Dispatch Flow

**`invoke` does not authorize.** It validates the input schema, charges one
call against the agent's per-window runaway ceiling, dispatches, and emits the
outcome span. Its pre-dispatch refusals are a malformed argument object and an
exhausted ceiling; neither is an authorization decision. Verified current
(unchanged since the 2026-08-12 capability-gate removal and fail-open breaker
correction).

```mermaid
flowchart TD
    A["invoke(server, tool, args, agent)"] --> V{"input schema valid?"}
    V -- "No" --> X["Return invalid_argument"]
    V -- "Yes" --> B{"governance.is_some()?"}
    B -- "No" --> G["call_tool_inner - dispatch unmetered"]
    B -- "Yes" --> C["charge_call_metered(agent)"]
    C -- "Charged" --> G
    C -- "AutoRegistered" --> G
    C -- "CeilingReached" --> K["Return EnergyBudgetExceeded"]
    G --> I["Emit SpanKind::ToolCompleted"]
    I --> J["Return result"]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-CAP-002
verified_date: 2026-12-26
verified_against: kask/crates/hkask-mcp/src/runtime.rs:2525 (invoke),2573 (invoke_governed),2627 (charge_call_metered),2739 (call_tool_inner); kask/crates/hkask-mcp/src/tool_port.rs:26 (ToolPortError); kask/crates/hkask-regulation/src/energy.rs:36 (DEFAULT_RUNAWAY_CALL_CEILING),40 (CallMeterOutcome),262-288 (charge_metered auto-registration)
status: VERIFIED
-->

Every dispatch path first validates arguments against the tool's discovered
input schema; malformed input returns `invalid_argument` before any side
effect. This is a binding check, not authorization. The call meter is then
fail-open on an *unregistered* agent: it auto-registers at
`DEFAULT_RUNAWAY_CALL_CEILING` (10 000) and logs the wiring gap rather than
refusing — a missing seed is a wiring omission, not an authorization
decision. A runtime with no governance wired dispatches unmetered
rather than failing closed. Its only authorization-related pre-dispatch
refusal is the exhausted call ceiling.

Where authority is enforced instead:

- the parent-held delegation grant (`kask.mcp.delegated_tools`, minted at
  `kask/crates/kask_bridge/src/delegation_grants.rs:28`) intersected with the
  request's tool narrowing at the inference IPC `create_worktree_thread`
  dispatch (`kask/crates/kask_bridge/src/inference_ipc_server.rs:1500-1515`),
  fail-closed on a missing narrowing
- the per-server MCP env/credential allowlists
  (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-518@BUILT_IN_MCP_SERVERS`)

## MCP Tool Call — enabled_tools to McpRuntime::invoke to unwrap_tool_envelope

The full registered MCP surface is presented every turn (D44, 2026-08-30 —
the LazyToolRouter that once pruned it per turn was removed); tools hidden
by the remaining filter layers (profile allowlists, server scope, curator
gating) are named by the system-prompt visibility marker, and the
`list_mcp_tools` meta-tool enumerates the registered surface on demand.
One exception (D107, 2026-11-12): a thread whose model is served by Zed's
Ollama or llama.cpp provider with a context window below 16,384 tokens is
offered no MCP server tools at all, and only six built-in file and search
tools (`read_file`, `edit_file`, `write_file`, `grep`, `find_path`,
`list_directory`). The cut is fixed per model, not selected per turn.
The enabled set reaches `McpRuntime::invoke`, which meters one call against
the agent's per-window runaway ceiling and dispatches — it does **not**
authorize. The result is unwrapped from its `{"content": value}` envelope
by `unwrap_tool_envelope`. Verified current.

```mermaid
sequenceDiagram
    participant Agent as Agent Thread
    participant Enabled as Thread::enabled_tools
    participant ListTools as list_mcp_tools
    participant Runtime as McpRuntime
    participant Cap as CallCapManager
    participant Server as MCP server child
    participant Unwrap as unwrap_tool_envelope

    Agent->>Enabled: enabled_tools (D44 / D107)
    Enabled-->>Agent: enabled_tools set
    Agent->>ListTools: optional pull discovery
    ListTools-->>Agent: servers and tools
    Agent->>Runtime: McpRuntime::invoke(server, tool, args, agent)
    Runtime->>Runtime: validate arguments against input schema
    alt schema invalid
        Runtime-->>Agent: invalid_argument (no side effect)
    else governance is wired
        Runtime->>Cap: charge_call_metered(agent)
        alt Charged or AutoRegistered
            Cap-->>Runtime: allowed
        else CeilingReached
            Cap-->>Runtime: CeilingReached
            Runtime-->>Agent: ToolPortError::EnergyBudgetExceeded
        end
    else no governance
        Runtime->>Runtime: dispatch unmetered
    end
    Runtime->>Server: stdio dispatch
    Server-->>Runtime: tool output JSON
    Runtime->>Runtime: emit SpanKind::ToolCompleted
    Runtime-->>Agent: result Value
    Agent->>Unwrap: unwrap_tool_envelope(result)
    Unwrap-->>Agent: unwrapped result
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-SEQ-MCP-TOOL-CALL-001
verified_date: 2026-12-26
verified_against: crates/agent/src/thread.rs:7209; crates/agent/src/tools/list_mcp_tools_tool.rs; kask/crates/hkask-mcp/src/runtime.rs:2525 (invoke),2573 (invoke_governed),2739 (call_tool_inner); kask/crates/hkask-regulation/src/energy.rs:36,40,262-288; kask/crates/hkask-types/src/tool_response.rs:61 (unwrap_tool_envelope); kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-518
status: VERIFIED
-->

The full registered surface is presented every turn (D44), tools hidden by the
remaining filter layers (profile allowlists, server scope, curator gating)
are named by the system-prompt visibility marker, and the `list_mcp_tools`
meta-tool lets the model enumerate the registered surface on demand. A small
local model is the exception (D107, above): it gets neither the MCP surface
nor `list_mcp_tools`.

Every MCP tool response is a `{"content": <value>}` envelope.
`unwrap_tool_envelope` (`kask/crates/hkask-types/src/tool_response.rs:61`) is the single
seam that extracts the inner value; the property
`unwrap_tool_envelope({"content": P}) == P` for all JSON payloads `P` is
pinned by proptest in `kask/crates/hkask-types/src/tool_response.rs`.
