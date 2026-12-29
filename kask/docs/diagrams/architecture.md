---
title: "hKask Architecture Diagrams — Ontology Bridge, Skill/MCP/Lisp Seam, Credentials, Tool Port, Event Store, Viz-Core, Skill Learning Loop"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "1.5.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle]
---

# hKask Architecture Diagrams

Consolidated reference-quadrant architecture diagrams. Each section folds a
former standalone diagram file; unique `DIAGRAM_ALIGNMENT` IDs are preserved
from the originals. Each diagram carries its own `verified_date` and
`verified_against` evidence; the registry's per-record dates are authoritative,
not a blanket historical verification claim.

| If you need… | Go to |
|---|---|
| Ontology resolution and domain dispatch | [Ontology Bridge](#ontology-bridge) |
| Skill, MCP, and deterministic Lisp composition | [Skill ↔ MCP ↔ Lisp Capabilities Seam](#skill--mcp--lisp-capabilities-seam) |
| Nostr transport and Git-Nostr | [Nostr and Git-Nostr Transport](#nostr-and-git-nostr-transport) |
| Credential resolution | [Credential Resolution Chain](#credential-resolution-chain) |
| Tool-port metering and dispatch | [hKask Tool Port](#hkask-tool-port) |
| Regulation event persistence | [hKask Event Store](#hkask-event-store) |
| Inline visualization composition | [hKask Viz-Core](#hkask-viz-core) |
| Skill outcome and proposal feedback | [Skill Learning Loop](#skill-learning-loop) |
| Runtime invoke metering | [MCP Runtime Invoke](#mcp-runtime-invoke--metering-and-dispatch-flow) |
| Tool-call envelope flow | [MCP Tool Call](#mcp-tool-call--enabled_tools-to-mcpruntimeinvoke-to-unwrap_tool_envelope) |
| Graph, kanban, and scenario widgets | [UI Widget Diagrams](#ui-widget-diagrams) |

## Ontology Bridge

The ontology bridge is a single shared crate (`hkask-bridge-ontology`) that
owns all ontology vocabulary and the domain-selection logic. No ontology
vocabulary lives inside any MCP server; every crate that does tagging or
anchoring depends on this crate.

**Regenerated (2026-12-26):** the crate is organized around the P8.3
ladder — `data_cube.rs` (RDF Data Cube), `derived.rs` (335 `DerivedConcept` entries),
`ontology_graph.rs`, `published.rs` (89 pinned sources in `sources/SOURCES.lock`), `rdf.rs`, `schema_org.rs`,
`term_resolution.rs`, and `validation.rs` (`kask/crates/hkask-bridge-ontology/src/hkask_bridge_ontology.rs:73-94` —
17 `pub mod` entries, including `disambiguation` and `validation`). The dependent set spans **21 crates**: 5 `kask/crates/` (`hkask-condenser`, `hkask-kata-kanban`, `hkask-media`, `hkask-types`, `kask_bridge`), 3 Zed-side crates (`crates/agent`, `crates/composition_panel`, `crates/hkask-media-widget`), and all 13 workspace MCP servers (including `hkask-mcp-git-nostr`, whose manifest declares the ontology dependency).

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
        composition_panel["composition_panel"]
        media_widget["hkask-media-widget"]
    end
    subgraph srv_deps["MCP servers (13)"]
        corpus["hkask-mcp-corpus"]
        curator["hkask-mcp-curator"]
        exper["hkask-mcp-experimentation"]
        gitnostr["hkask-mcp-git-nostr"]
        kata_kanban["hkask-mcp-kata-kanban"]
        media["hkask-mcp-media"]
        nblossom["hkask-mcp-nostr-blossom"]
        nclient["hkask-mcp-nostr-client"]
        nrelay["hkask-mcp-nostr-relay"]
        research["hkask-mcp-research"]
        scenarios["hkask-mcp-scenarios"]
        wallet["hkask-mcp-wallet"]
        zotero["hkask-mcp-zotero"]
    end
    kask_deps --> shared
    zed_deps --> shared
    srv_deps --> shared
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ONT-001
verified_date: 2026-12-29
verified_against: kask/crates/hkask-bridge-ontology/src/hkask_bridge_ontology.rs:73-94; kask/crates/hkask-bridge-ontology/src/derived.rs:39-3458 (335 entries); kask/crates/hkask-bridge-ontology/src/validation.rs; kask/crates/hkask-condenser/Cargo.toml:14; kask/crates/hkask-kata-kanban/Cargo.toml:18; kask/crates/hkask-media/Cargo.toml:13; kask/crates/hkask-types/Cargo.toml:28; kask/crates/kask_bridge/Cargo.toml:20; crates/agent/Cargo.toml:52; crates/composition_panel/Cargo.toml:19; crates/hkask-media-widget/Cargo.toml:31; kask/scripts/build/mcp-servers.txt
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
    service servers(mcp)[14 built-in MCP servers]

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
verified_date: 2026-12-28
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

The 14 built-in MCP servers are enumerated by `BUILT_IN_MCP_SERVERS` in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`: the 13 workspace packages
`corpus`, `curator`, `experimentation`, `git-nostr`, `kata-kanban`, `media`,
`nostr-blossom`, `nostr-client`, `nostr-relay`, `research`, `scenarios`, `wallet`,
`zotero`, plus external `ardia` (`ardia mcp`).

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
verified_date: 2026-12-28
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
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp-server/src/server/credentials.rs:28,80; kask/crates/hkask-mcp-server/src/server/context.rs:54; kask/crates/hkask-keystore/src/keychain.rs:1247,1262; kask/crates/kask_bridge/src/identity.rs:133; kask/crates/kask_bridge/src/mcp_servers/env.rs:93; crates/settings_ui/src/pages/kask_page.rs:364
status: VERIFIED
-->

The 2-tier chain: `hkask_mcp_server::server::resolve_db_passphrase(&credentials)`
returns `McpToolError::permission_denied` naming the env var and keychain URL
when both tiers are empty — a missing credential is an authorization failure,
not a transient unavailability. `provision_db_passphrase`
(`kask/crates/kask_bridge/src/identity.rs:133`) is idempotent (env override →
existing keychain entry → generated per-install passphrase) and runs at governed MCP
server launch (`kask/crates/kask_bridge/src/mcp_servers/env.rs:332@build_mcp_server_env_with_sweep`); a failed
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
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp/src/tool_port.rs:26 (ToolPortError); kask/crates/hkask-mcp/src/runtime.rs:313 (McpTool),494 (with_governance),588 (registered_servers),624 (tool_surface_changes),699 (start_server_with_env),1812 (stop_server),1946 (invoke),1989 (invoke_governed); kask/crates/hkask-regulation/src/energy.rs:36 (DEFAULT_RUNAWAY_CALL_CEILING),40 (CallMeterOutcome),262-288 (charge_metered)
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
verified_date: 2026-12-28
verified_against: crates/hkask-viz-core/src/hkask_viz_core.rs:61-315 (BlockRenderer, VizWidget, CachedWidget, viz_factories, shared_media_widget re-export, VizCache, block_renderer); crates/hkask-media-widget/src/hkask_media_widget.rs; crates/agent_ui/src/agent_ui.rs; crates/agent_ui/src/conversation_view.rs:4047-4068; crates/zed/src/main.rs:2881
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
verified_date: 2026-12-28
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

- [Kanban state diagrams](./architecture.md#kanban-state-diagrams) — task status lifecycle, move controller
- [UI widget diagrams](./architecture.md) — per-widget class diagrams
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
verified_date: 2026-12-28
verified_against: kask/crates/hkask-mcp/src/runtime.rs:1946 (invoke),1989 (invoke_governed),2041 (charge_call_metered),2157 (call_tool_inner); kask/crates/hkask-mcp/src/tool_port.rs:26 (ToolPortError); kask/crates/hkask-regulation/src/energy.rs:36 (DEFAULT_RUNAWAY_CALL_CEILING),40 (CallMeterOutcome),262-288 (charge_metered auto-registration)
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
verified_date: 2026-12-28
verified_against: crates/agent/src/thread.rs:7292; crates/agent/src/tools/list_mcp_tools_tool.rs; kask/crates/hkask-mcp/src/runtime.rs:1946 (invoke),1989 (invoke_governed),2157 (call_tool_inner); kask/crates/hkask-regulation/src/energy.rs:36,40,262-288; kask/crates/hkask-types/src/tool_response.rs:61 (unwrap_tool_envelope); kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-518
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


<!-- Consolidated 2026-12-29 from the UI Widget Diagrams collection (document version 1.6.0); git history retains the superseded standalone file. -->

## UI Widget Diagrams

Consolidated class diagrams for the D18 viz widgets. The widgets render
`viz`-discriminated JSON fenced blocks inline in agent markdown via the
`hkask-viz-core` composed `block_renderer` (see
[Architecture diagrams](./architecture.md) for the viz-core composition
root). Unique `DIAGRAM_ALIGNMENT` IDs are preserved from the originals.

### Scenario evidence status — 2026-10-20

`crates/hkask-viz-core/src/scenarios/block.rs::CalibrationSummary` carries optional
`overall_brier`, `signed_probability_error`, and
`signed_probability_error_sample_count`,
`signed_probability_error_qualifying_bins`,
`signed_probability_error_bin_min_count`, plus `evidence_status`.
The signed statistic is mean p−outcome over qualifying bins, not a confidence
measurement; complementing events flips its sign and errors can cancel.
`view.rs::render_calibration` displays absence and defaults the evidence-status
text to insufficient; it does not certify calibration from raw loss or signed
cancellation. Action guidance declares prospective identities with
`scenario_declare` with an exact event-ID → UTC `resolution_at` map before
cutoffs, then resolves exact frozen events/resolver at/after cutoffs with
`scenario_score`; legacy records remain unscored. Other widget maps below are
unchanged. This source map is not an editor deployment receipt.

### Graph Widget

`hkask-graph-widget` renders ```` ```graph ```` fenced blocks as an
interactive event-tree DAG (the `viz: "event_tree"` shape that mirrors the
`scenario_quantify` tool response). It parses the body, computes a layered
topological layout, and lets the user set evidence on a node and
re-propagate marginals interactively.

**Correction (2026-08-28):** the evidence map is now
`HashMap<usize, EvidenceKind>` — `EvidenceKind::Hard(f64)` clamps a node's
marginal to an observed value, `EvidenceKind::Soft(f64)` applies a Bayesian
likelihood-ratio update (the superforecasting-standard input shape) —
replacing the former plain `HashMap<usize, f64>`.

```mermaid
classDiagram
    class GraphBlockBody {
        +viz: Option~String~
        +subject: Option~String~
        +joint_probability: Option~f64~
        +approximation_note: Option~String~
        +nodes: Vec~NodeBody~
    }
    class NodeBody {
        +id: String
        +name: Option~String~
        +question: Option~String~
        +marginal_probability: Option~f64~
        +depends_on: Vec~DependencyBody~
        +parents: Vec~String~
        +parent_ids() Vec~String~
    }
    class DependencyBody {
        +parent_event_ids: Vec~String~
        +conditionals: Vec~f64~
    }
    class EvidenceKind {
        <<enumeration>>
        Hard(f64) clamps marginal
        Soft(f64) likelihood-ratio update
    }
    class parse_graph_body {
        +parse_graph_body(body) Result~GraphBlockBody~
    }
    class LayeredLayout {
        +nodes: Vec~LayoutNode~
        +edges: Vec~(usize, usize)~
        +topo_order: Vec~usize~
        +width: Pixels
        +height: Pixels
        +empty() LayeredLayout
    }
    class LayoutNode {
        +id: String
        +name: String
        +question: Option~String~
        +marginal_probability: Option~f64~
        +certainty_tier: Option~String~
        +parents: Vec~String~
        +position: Point~Pixels~
    }
    class compute_layout {
        +compute_layout(body) Result~LayeredLayout~
    }
    class recompute_marginals {
        +recompute_marginals(body, topo_order, evidence) Vec~f64~
    }
    class recompute_posteriors {
        +recompute_posteriors(body, topo_order, evidence) Result
    }
    class GraphWidget {
        +body: GraphBlockBody
        +layout: LayeredLayout
        +base_marginals: Vec~Option~f64~~
        +evidence: HashMap~usize, EvidenceKind~
        +pan
        +zoom
        +hovered
        +selected
        +branches: Vec~WhatIfBranch~
        +compare_branch: Option~usize~
        +backward_inference_available: bool
        +inference_error: Option~String~
        +on_commit_evidence: Option~CommitEvidenceCallback~
        +focus_handle: FocusHandle
        +new(body, cx) GraphWidget
        +repropagate()
    }
    GraphBlockBody "1" o-- "many" NodeBody : nodes
    NodeBody "1" o-- "many" DependencyBody : depends_on
    LayeredLayout "1" o-- "many" LayoutNode : nodes
    compute_layout ..> GraphBlockBody
    compute_layout ..> LayeredLayout
    recompute_marginals ..> GraphBlockBody
    recompute_marginals ..> hkask_forecast : forward-only path
    recompute_posteriors ..> hkask_forecast : shared factor messages
    GraphWidget ..> recompute_posteriors : active and saved-branch evidence
    GraphWidget --> GraphBlockBody
    GraphWidget --> LayeredLayout
    GraphWidget o-- EvidenceKind : evidence map
    GraphWidget ..|> gpui_Focusable : Focusable
    GraphWidget ..|> gpui_Render : Render
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-GRAPH
verified_date: 2026-12-28
verified_against: crates/hkask-graph-widget/src/block.rs:18-95 (EvidenceKind, GraphBlockBody, NodeBody, DependencyBody); crates/hkask-graph-widget/src/layout.rs:24-66 (LayoutNode, LayeredLayout, compute_layout); crates/hkask-graph-widget/src/propagate.rs:71-120 (recompute_marginals, is_polytree, fallible recompute_posteriors); crates/hkask-graph-widget/src/view.rs:163-240 (GraphWidget, WhatIfBranch, CommitEvidenceCallback, repropagate, inference_error)
status: VERIFIED
-->

Inference failure clears numeric values and is reported in the existing graph
header or comparison panel. Saved branches use the same inference selection as
the active graph. A what-if marginal product is labeled an independence estimate,
not the posterior joint of dependent events.

**Block shape:** a JSON body with `viz: "event_tree"`, an optional `subject`
and `joint_probability`, and a `nodes` array. Edges are child-side: each node
lists its parents in `depends_on[].parent_event_ids` (the `scenario_quantify`
shape) or a flat `parents` array (tolerant fallback). `certainty_tier` is
derived from `marginal_probability` via `hkask_forecast::certainty_tier` (one
source of truth) rather than trusted from the body.

**Layout:** Kahn topological sort assigns layers (roots at layer 0; a node's
layer is one past its deepest parent); cycles and unknown parents are
rejected.

**Re-propagation:** `recompute_marginals` marginalizes over the full joint
truth-assignment space of `depends_on[0]` parents (delegated to
`hkask_forecast::marginalize`); a node in the `evidence` map is treated as
observed — hard evidence clamps, soft evidence applies the likelihood-ratio
posterior `P' = P·LR / (P·LR + (1−P))`.

### Kanban Widget

`hkask-kanban-widget` renders ` ```kanban ` fenced blocks as a horizontal
column layout (Backlog → Ready → In Progress → Review → Done) inside one
bounded `overflow_scroll` container with a tracked `ScrollHandle`, so a tall
board or an open detail panel scrolls to the last card instead of clipping it
(`crates/hkask-kanban-widget/src/view.rs:114-164`, `:873-878`, pinned by
`tall_board_scrolls_to_the_last_card` at `:1332-1358`). It is a
passive renderer: the data comes from the parsed `KanbanBlockBody` (JSON
already in the chat stream, mirroring the combined `kanban_board_list` +
`kanban_task_list` tool responses), not from live MCP fetches. Task moves
are interactive: the move affordance stages a pending move, the user
confirms/cancels, and the controller dispatches `kanban_task_move` via the
governed `shared_tool_invoker()` (metered against the panel persona's call
ceiling; not capability-gated). The move affordance uses the
block's server-authoritative provenance to pick the dispatch server.
Verified current. See [Kanban state diagrams](#kanban-state-diagrams) for the state
machines.

```mermaid
classDiagram
    class KanbanBlockBody {
        +viz: Option~String~
        +board_id: Option~String~
        +board_name: Option~String~
        +tasks: Vec~TaskBody~
        +columns: Vec~ColumnBody~
        +provenance: BlockProvenance
        +board_with_tasks() board tuple
    }
    class ColumnBody {
        +status: String
        +wip_limit: Option~u32~
    }
    class TaskBody {
        +task_id: String
        +title: String
        +status: String
        +description: Option~String~
        +assignee: Option~String~
        +activity: Option~TaskActivityBody~
        +ontology: Option~String~
        +priority: Option~String~
        +labels: Vec~String~
        +criteria: Vec~String~
        +comments: Vec~CommentBody~
        +verification: Option~VerificationBody~
    }
    class CommentBody {
        +author: String
        +body: String
        +created_at: String
    }
    class VerificationBody {
        +passed: bool
        +reason: String
    }
    class TaskActivityBody {
        +text: String
        +kind: String
        +at: String
    }
    class KanbanColumn {
        +status: String
        +title: String
        +tasks: Vec~TaskBody~
        +wip_limit: Option~u32~
    }
    class KanbanMoveController {
        +dispatch_in_flight: Option~String~
        +dispatch_generation: u64
        +optimistic_move: Option~OptimisticMove~
        +dispatch_error: Option~String~
        +pending_move: Option~PendingMove~
        +new() KanbanMoveController
        +stage_move(...)
        +confirm_move(...)
        +cancel_move(...)
        +dispatch_move(...)
        +cancel_dispatch(...)
    }
    class KanbanWidget {
        +board_name: String
        +columns: Vec~KanbanColumn~
        +column_meta: Vec~ColumnBody~
        +provenance: BlockProvenance
        +focus_handle: FocusHandle
        +scroll_handle: ScrollHandle
        +move_controller: KanbanMoveController
        +expanded_descriptions: HashSet~String~
        +detail_open: Option~String~
        +new(body, cx) KanbanWidget
        +render_dispatch_status(cx)
    }
    KanbanBlockBody "1" o-- "many" TaskBody : tasks
    KanbanBlockBody "1" o-- "many" ColumnBody : columns
    TaskBody "1" o-- "many" CommentBody : comments
    TaskBody "1" o-- "0..1" VerificationBody : verification
    TaskBody "1" o-- "0..1" TaskActivityBody : activity
    KanbanWidget "1" *-- "1" KanbanMoveController : move_controller
    KanbanWidget "1" o-- "many" KanbanColumn : columns
    KanbanColumn "1" o-- "many" TaskBody : tasks
    KanbanWidget ..|> gpui_Focusable : Focusable
    KanbanWidget ..|> gpui_Render : Render
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-KANBAN
verified_date: 2026-12-28
verified_against: crates/hkask-kanban-widget/src/block.rs (KanbanBlockBody L22, ColumnBody L51, TaskBody L67 — activity L85, no gas fields; CommentBody L116, VerificationBody L130, TaskActivityBody L141, board_with_tasks L154); crates/hkask-kanban-widget/src/view.rs (KanbanWidget L102-131 — no disagree_draft, render_dispatch_status L245, group_tasks_into_columns L825); crates/hkask-kanban-widget/src/move_controller.rs (fields L58-77 including dispatch_generation L64, stage_move L123, confirm_move L144, cancel_move L159, dispatch_move L173, cancel_dispatch L264)
status: VERIFIED
-->

**Column grouping:** `group_tasks_into_columns` buckets tasks by lowercased
`status`, emits the five standard columns in order (attaching WIP limits
from `column_meta`), then appends any non-standard statuses sorted
alphabetically (title-cased).

**Card detail (B3):** `detail_open` holds the task id whose detail panel is
open. The panel renders the full task (description, criteria, comments,
verification, latest activity) passively from the block body.

### Scenarios Widget

`hkask-viz-core::scenarios` (folded from `hkask-scenarios-widget` in `a4ed1f8172`) renders ```` ```scenarios ```` fenced blocks as a
forecasting dashboard: pipeline overview, calibration summary, event matrix,
event-tree list, and recent forecasts. The event-tree DAG itself (`viz:
"event_tree"`) is rendered separately by `hkask-graph-widget`.

**SC-18 (2026-11-28):** the widget is strictly read-only. The 2026-08-28
dispatchable scaffolding rungs (`dispatch_rung`, `dispatch_in_flight` /
`dispatch_error` / `dispatch_result`, routed via the block's dispatchable
provenance or a hardcoded server fallback) were removed; the widget has no
tool-dispatch surface (`scenarios_widget_has_no_rung_dispatch_surface` pins
this). The scaffolding strip renders a read-only "Next:" hint
(`scaffolding_for_state`, `ScaffoldingPrompt { stage, prompt, tool_hint }`);
the operator dispatches scenario tools from the conversation. D115 records
the ruling.

```mermaid
classDiagram
    class ScenariosBlockBody {
        +viz: Option~String~
        +pipeline: PipelineOverview
        +calibration: Option~CalibrationSummary~
        +event_tree: Option~EventTreeSummary~
        +provenance: BlockProvenance
    }
    class PipelineOverview {
        +forecast_count: usize
        +resolved_count: usize
        +pending_count: usize
        +overall_brier: Option~f64~
        +recent_forecasts: Vec~RecentForecast~
    }
    class RecentForecast {
        +forecast_id: String
        +event_id: String
        +event_name: String
        +subject: Option~String~
        +probability: Option~f64~
        +outcome: Option~bool~
    }
    class CalibrationSummary {
        +total_forecasts: usize
        +resolved_forecasts: usize
        +overall_brier: Option~f64~
        +signed_probability_error: Option~f64~
        +signed_probability_error_sample_count: Option~usize~
        +signed_probability_error_qualifying_bins: Option~Vec~String~~
        +signed_probability_error_bin_min_count: Option~usize~
        +evidence_status: Option~String~
    }
    class EventTreeSummary {
        +subject: String
        +event_count: usize
        +joint_probability: Option~f64~
        +root_ids: Vec~String~
        +nodes: Vec~EventNode~
    }
    class EventNode {
        +id: String
        +name: String
        +question: Option~String~
        +probability: Option~f64~
        +marginal_probability: Option~f64~
        +certainty_tier: Option~Value~
        +basis: Option~String~
        +parent_ids: Vec~String~
        +sub_question_count: Option~usize~
        +has_base_rate: Option~bool~
    }
    class ScaffoldingPrompt {
        +stage: String
        +prompt: String
        +tool_hint: String
    }
    class ScenariosWidget {
        +body: ScenariosBlockBody
        +focus_handle: FocusHandle
        +new(body, cx) ScenariosWidget
        +render_scaffolding()
        +render_pipeline_stages()
        +render_pipeline_overview()
        +render_calibration()
        +render_event_matrix()
        +render_event_tree_list()
        +render_recent_forecasts()
    }

    ScenariosBlockBody "1" o-- "1" PipelineOverview : pipeline
    ScenariosBlockBody "1" o-- "0..1" CalibrationSummary : calibration
    ScenariosBlockBody "1" o-- "0..1" EventTreeSummary : event_tree
    ScenariosBlockBody "1" o-- "many" RecentForecast : recent_forecasts
    PipelineOverview "1" o-- "many" RecentForecast : recent_forecasts
    EventTreeSummary "1" o-- "many" EventNode : nodes
    ScenariosWidget --> ScenariosBlockBody
    ScenariosWidget ..> ScaffoldingPrompt : renders Next hint (read-only)
    ScenariosWidget ..|> gpui_Focusable : Focusable
    ScenariosWidget ..|> gpui_Render : Render

```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-VIZ-SCENARIOS
verified_date: 2026-12-27
verified_against: crates/hkask-viz-core/src/scenarios/block.rs (ScenariosBlockBody L28, PipelineOverview L46, RecentForecast L60, CalibrationSummary L76, EventTreeSummary L96, EventNode L110); crates/hkask-viz-core/src/scenarios/view.rs (ScenariosWidget L72, ScaffoldingPrompt L514, scaffolding_for_state L520, SC-18 pin scenarios_widget_has_no_rung_dispatch_surface L721)
status: VERIFIED
-->

**Block shape:** a JSON body with `viz: "scenarios"`. All sub-objects default
to empty/`None` so partial bodies render the present sections. A body with
`viz: "event_tree"` is NOT claimed (it goes to `hkask-graph-widget`).

**Scaffolding:** `scaffolding_for_state` maps the current pipeline state to a
`ScaffoldingPrompt` (stage + prompt + tool_hint) — e.g. an empty pipeline
suggests `scenario_frame`, pending forecasts suggest `scenario_quantify`,
and resolved forecasts with a calibration suggest `scenario_assess`.

**Methodology anchors:** the scenarios widget anchors displayed metrics on
hKask-internal methodology labels (`calibrated_forecast`, `brier_score`,
`scenario_planning` — the derived rung of the ontology ladder), not
fabricated ontology URIs. Earlier `fibo-fbc-fct-ra:*` URIs
were never in the FIBO release and were removed with the FIBO rung
(2026-10-18).

### See also

- [Architecture diagrams](./architecture.md) — the viz-core composition root (D18)


### Kanban state diagrams

Consolidated state diagrams for the kanban system: the task-status wire
lifecycle shared by the `hkask-mcp-kata-kanban` MCP server and the
`hkask-kanban-widget` GPUI view, the widget's move-dispatch state
machine, and the functional-goal lifecycle — the platform's core
improvement loop. Unique `DIAGRAM_ALIGNMENT` IDs are preserved from the
originals.

### Task Status Lifecycle

`TaskStatus` (`kask/crates/hkask-types/src/kanban_status.rs`) is the single
source of truth for the five standard kanban task-status wire strings. Both
the `hkask-mcp-kata-kanban` MCP server and the `hkask-kanban-widget` GPUI
view import it, so the wire strings and transition rules cannot drift
between them.

Column ordering is strict: a move must go to an adjacent column in the
board's configured order (`Board::can_transition`, enforced by
`KanbanService::task_move`). Skipping columns is prohibited. On
verification-gated boards (`done_requires_verification` or the reserved
`"Gemba walk"` board), `Review` → `Done` is reachable only through
`KanbanService::task_verify`, never an ordinary `task_move`. The
one exception to single-step adjacency is `KanbanService::task_reopen`, which
moves Done→InProgress directly (skipping Review) as an explicit rework escape
hatch — the only sanctioned multi-step transition.


```mermaid
stateDiagram-v2
    direction TD
    [*] --> Backlog : task created
    Backlog --> Ready : advance
    Ready --> Backlog : regress
    Ready --> InProgress : advance
    InProgress --> Ready : regress
    InProgress --> Review : advance
    Review --> InProgress : regress
    Review --> Done : advance (ungated) or task_verify
    Done --> InProgress : task_reopen
    Done --> [*] : kanban_task_delete (owner-only, any status)
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-TASK-STATUS
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/kanban_status.rs:24; kask/crates/hkask-kata-kanban/src/kanban/types/board.rs:98; kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1193 (task_move + done_requires_verification gate L1216),1442 (task_verify),1675 (task_reopen)
status: VERIFIED
-->

### Kanban Move Controller

`KanbanMoveController` (`crates/hkask-kanban-widget/src/move_controller.rs`)
owns the kanban move dispatch state machine. The widget delegates move
lifecycle calls to it and renders the dispatch-status banner by reading
controller state via accessors (`pending_move`, `dispatch_in_flight`,
`dispatch_error`). The controller is a pure state machine — it does not
render.

The lifecycle is: `stage_move` (user clicks a move chip) stages a pending
move — clearing any prior dispatch error — and shows a Confirm/Cancel banner.
`confirm_move` takes the pending move and dispatches it via `shared_tool_invoker()`
(metered against the panel persona's call ceiling; not capability-gated),
applying an optimistic local mutation first. `cancel_move` drops the pending
move without dispatch. `cancel_dispatch` rolls back the optimistic move if the
dispatch is still in flight. Verified current.

**Regenerated (2026-09-28):** the `evaluate_move` transition (compose an
evaluation request and inject it into the active conversation) was removed
with the conversation-injector compose-back seam (commit `fa95c2b8c7`, D21
retirement) — the Pending→Idle evaluate path no longer exists, and the
error banner is a passive label cleared only by the next `stage_move`.

```mermaid
stateDiagram-v2
    direction TD
    [*] --> Idle
    Idle --> Pending : stage_move (chip click, clears prior error)
    Pending --> Idle : cancel_move
    Pending --> InFlight : confirm_move (dispatch + optimistic)
    InFlight --> Idle : dispatch succeeds (optimistic sticks)
    InFlight --> Idle : cancel_dispatch (rollback optimistic)
    InFlight --> Error : dispatch fails
    Error --> Idle : next stage_move clears error
    Idle --> [*] : widget destroyed
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-KANBAN-MOVE
verified_date: 2026-12-28
verified_against: crates/hkask-kanban-widget/src/move_controller.rs (dispatch_in_flight L61, dispatch_generation L64, optimistic_move L68, dispatch_error L72, pending_move L76, accessors L99-118, stage_move L123, confirm_move L144, cancel_move L159, dispatch_move L173, cancel_dispatch L264); crates/hkask-kanban-widget/src/view.rs (KanbanWidget L102, render_dispatch_status L245, dispatch_error banner L347); evaluate_move removed with the D21 conversation-injector seam (commit fa95c2b8c7) — no evaluate path remains in crates/hkask-kanban-widget/src/
status: VERIFIED
-->

### Goal Lifecycle

[GOAL_INTERFACE.md](../../mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md)
is the contract for consent, evidence bounds and recovery. Task Done is not
human acceptance; the host administers assessment, optional human-outcome forecast
scoring and one current recall record without deleting canonical history.

```mermaid
flowchart TD
    A[Confirmed spec and real source] --> B[MCP create - full id and spec digest]
    B --> C[Worker progress and evidence]
    C --> D[Native human ActionChoice]
    D --> E[Retained closure and pending assessment]
    E --> F[goal_assess - blinded exact-input assessment]
    F --> G[Separate findings or visible bounded-backoff retry]
    G --> H[Optional HumanAcceptance forecast resolution]
    G --> I[goal_index_current - revision check]
    H --> I
    I --> J[Replace current recall record and vector]
    J --> K[Record indexed_revision - retain canonical history]
    D --> L[Separate native human correction]
    L --> E
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-STATE-GOAL-LIFECYCLE
verified_date: 2026-12-28
verified_against: kask/crates/hkask-kata-kanban/src/kanban/types/goal.rs; kask/crates/hkask-kata-kanban/src/kanban/service_impl/goals.rs:321,497,535,586,623,746; crates/agent/src/tools/goal_tools.rs:128-174; kask/crates/kask_bridge/src/goals.rs:18-119,265-378,456-472 (per-stage bounded retry/backoff, drainer, projection)
status: VERIFIED
-->
### See also

- [UI widget diagrams](./architecture.md) — the `KanbanWidget` class diagram
- [Architecture diagrams](./architecture.md) — the tool-port metering the move dispatch flows through
