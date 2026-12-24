---
title: "kask_bridge — Reference"
audience: [developers, architects, agents working at the zed↔hKask seam]
last_updated: 2026-12-23
version: "1.9.0"
status: "Active"
domain: "Integration"
mds_categories: [domain, composition, trust, lifecycle]
---

# kask_bridge — Reference

`kask_bridge` is the D8 adapter between portable hKask ports and Zed-side
runtime facilities. Its governing dependency invariant and module root are at
`kask/crates/kask_bridge/src/kask_bridge.rs:3-10,26-143`.

## Current module surface

The crate root declares 36 top-level production modules
(`kask/crates/kask_bridge/src/kask_bridge.rs:26-145`; two additional declarations,
`test_support` and `gemba_walk_board_real_tests`, are `#[cfg(test)]`):

`affordance`, `baseline_snapshot`, `condenser_bridge`, `context_injector`,
`credential_recovery`, `credentials`, `regulation_archive_recovery`,
`database_maintenance`, `delegation_grants`, `goals`, `identity`,
`inference_chat`, `inference_resilience`, `passphrase_rotation`,
`inference_embedding`, `inference_ipc_server`, `inference_providers`,
`inference_socket`, `mcp_env`, `mcp_servers`, `memory`, `model_resolution`,
`nostr_bunker`, `nostr_dm`, `nostr_signing`, `nwc_rail`, `settings`,
`wallet_approval`, `wallet_runtime`, `metacognition_bridge`,
`directive_bridge`, `algedonic_log_bridge`, `context_server_health_bridge`,
`ocr_health_bridge`, `experimentation_health_bridge`, `gemba_walk_board`.

The public re-exports are defined at
`kask/crates/kask_bridge/src/kask_bridge.rs:29-143`. Skill execution is not a
bridge module; the agent-side `SkillTool` owns body injection — the bridge root
exports no skill executor (`kask/crates/kask_bridge/src/kask_bridge.rs:59-143`).

### Inference IPC transport bounds

`InferenceIpcServer` no longer stops its only listener on an accept error:
`accept_one_with_retry` logs and retries with capped exponential backoff
(100 ms doubling to 5 s), and an admitted connection resets the failure budget
(`kask/crates/kask_bridge/src/inference_ipc_server.rs:76-117,719-729`). A
connected child must send its request line within 30 s
(`inference_ipc_server.rs:70-72,942-949`), and a ready response is written and
flushed under a separate 30 s deadline so a non-draining peer cannot hold a
handler task open (`inference_ipc_server.rs:73-75,119-140,1033-1034`). The
client-side 10 s connect and 30 s request-write deadlines are documented in
the [`hkask-inference` reference](../hkask-inference/reference.md#inferenceipcclient).

## Settings hierarchy

`KaskSettings` contains the data and artifact roots plus 15 subsystem sections:
`general`, `mcp`, `curator`, `memory`, `condenser`, `research`,
`experimentation`, `corpus`, `scenarios`, `media`, `models`,
`private_inference`, `nostr`, `wallet`, and `security`
(`kask/crates/kask_bridge/src/settings.rs:47-103@KaskSettings`).

```mermaid
classDiagram
    class KaskSettings {
        +data_dir: String
        +artifacts_dir: String
        +general: KaskGeneralSettings
        +mcp: KaskMcpSettings
        +curator: KaskCuratorSettings
        +memory: KaskMemorySettings
        +condenser: KaskCondenserSettings
        +research: KaskResearchSettings
        +experimentation: KaskExperimentationSettings
        +corpus: KaskCorpusSettings
        +scenarios: KaskScenariosSettings
        +media: KaskMediaSettings
        +models: KaskModelsSettings
        +private_inference: KaskPrivateInferenceSettings
        +nostr: KaskNostrSettings
        +wallet: KaskWalletSettings
        +security: KaskSecuritySettings
    }
    class KaskGeneralSettings {
        +max_concurrency: u32
        +inference_timeout_secs: u64
        +inference_circuit_failure_threshold: u32
        +inference_circuit_open_secs: u64
    }
    class KaskMcpSettings {
        +delegated_tools: Map
        +load_default: bool
        +overrides: Map
    }
    class KaskModelsSettings {
        +default_model: String
        +embedding_model: String
        +classifier_model: String
        +qa_generation_model: String
        +ocr_model: String
        +rerank_model: String
        +decision_model: String
    }
    KaskSettings --> KaskGeneralSettings
    KaskSettings --> KaskMcpSettings
    KaskSettings --> KaskModelsSettings
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-003
verified_date: 2026-12-09
verified_against: kask/crates/kask_bridge/src/settings.rs:37-99; kask/crates/kask_bridge/src/settings.rs:1237-1245
status: VERIFIED
-->

There is no general batch-size setting and no per-DB passphrase setting.
The database passphrase is provisioned once and shared by SQLCipher consumers
(`crates/zed/src/main.rs:1505-1519`); scheduled rotation is applied at startup
by `run_pending_db_passphrase_rotation` (`crates/zed/src/main.rs:373`) — see
[`kask-settings.md`](../../reference/kask-settings.md) under Passphrase rotation.

### Defaults

| Settings type | Current defaults | Evidence |
| --- | --- | --- |
| `KaskGeneralSettings` | concurrency 96; timeout 300s; circuit threshold 3; open interval 30s | `kask/crates/kask_bridge/src/settings.rs:139-157@KaskGeneralSettings` |
| `KaskMcpSettings` | load defaults; empty overrides; empty delegated-tool grants | `kask/crates/kask_bridge/src/settings.rs:182-193@KaskMcpSettings` |
| `KaskCuratorSettings` | always on; algedonic threshold 0.8; `collaboration` interaction mode | `kask/crates/kask_bridge/src/settings.rs:226-237@KaskCuratorSettings` |
| `KaskMemorySettings` | consolidation 300s; confidence 0.3; recall 5 at 0.3; auto-inject; federated auto-inject off with empty `federated_source_ids`; distillation 600s/300s; memory life 90 from `MemoryStore::default_memory_life_days`; forgetting 7 | `kask/crates/kask_bridge/src/settings.rs:251-305@KaskMemorySettings`; `kask/crates/hkask-memory/src/memory_store.rs:305@MemoryStore::default_memory_life_days` |
| `KaskCondenserSettings` | normal profile; incoming-result compression off | `kask/crates/kask_bridge/src/settings.rs:331-342@KaskCondenserSettings` |
| `KaskCorpusSettings` | dimension 1024; embedding default `OpenRouter/qwen/qwen3-embedding-8b` (MRL — every embed request carries `dimensions = embedding_dim`); template root `kask/registry` | `kask/crates/kask_bridge/src/settings.rs:371-382@KaskCorpusSettings` |
| `KaskNostrSettings` | empty `npub`, `seed_relays`, `blossom_servers`; `autopublish: false`; `relay` (`port: 0`, empty allowlist/sync relays); `blossom` (`port: 0`, `max_bytes: 10 GiB`, empty `public_base_url`) | `kask/crates/kask_bridge/src/settings.rs:406-449@KaskNostrSettings` |
| `KaskMediaSettings` | STT, cross-check STT fleet, vision, and role models (sound annotation, grounded tagging) use shared constants; the former TTS/image/video fields are removed | `kask/crates/kask_bridge/src/settings.rs:778-805@KaskMediaSettings` |
| `KaskModelsSettings` | default GLM 5.3; classifier GLM 5.2; QA generator empty; OCR from `DEFAULT_OCR_MODEL` (`RunPod/kask-ocr`); reranker from `DEFAULT_RERANK_MODEL`; decision from `DEFAULT_DECISION_MODEL` (`OpenRouter/typesafe/jev-1.14`) | `kask/crates/kask_bridge/src/settings.rs:856-906@KaskModelsSettings` |
| `KaskPrivateInferenceSettings` | private-thread disabled servers `media`, `corpus`, `research`, `nostr-relay`, `nostr-client`, `git-nostr`, `nostr-blossom`, `wallet`; local private-memory models `ollama/qwen3-embedding:0.6b`, `ollama/qwen3.5:4b`, `ollama/qwen3-reranker-4b:latest` | `kask/crates/kask_bridge/src/settings.rs:988-1013@KaskPrivateInferenceSettings` |

## Built-in MCP registry

`BUILT_IN_MCP_SERVERS` contains 12 descriptors
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:36-527@BUILT_IN_MCP_SERVERS`). IDs and descriptions
are derived from that registry
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:532@builtin_mcp_server_ids,579@builtin_mcp_server_pairs`).

```mermaid
classDiagram
    class BuiltinMcpServer {
        +id: str
        +binary: str
        +description: str
        +credentials: allowlist
        +config_env: allowlist
    }
    class Registry {
        corpus
        curator
        experimentation
        git-nostr
        kata-kanban
        research
        scenarios
        media
        nostr-relay
        nostr-client
        nostr-blossom
        wallet
    }
    Registry --> BuiltinMcpServer : 12 entries
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-004
verified_against: kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-21; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:26-488
status: VERIFIED
verified_date: 2026-12-01
-->

### Allowlist sizes

Sizes below are counted directly from each descriptor in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:36-527@BUILT_IN_MCP_SERVERS` (method: extraction of the
env-var names — quoted strings and const references — inside each
`credentials` / `config_env` array).

| Server | Credentials | Config |
| --- | ---: | ---: |
| `corpus` | 1 | 18 |
| `curator` | 1 | 15 |
| `experimentation` | 1 | 5 |
| `git-nostr` | 0 | 17 |
| `kata-kanban` | 1 | 2 |
| `research` | 6 | 8 |
| `scenarios` | 0 | 4 |
| `media` | 4 | 11 |
| `nostr-relay` | 0 | 6 |
| `nostr-client` | 0 | 8 |
| `nostr-blossom` | 0 | 5 |
| `wallet` | 0 | 10 |

The media server's live router is pinned at 81 tools
(`kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:16-21`).

## Child environment lifecycle

`build_mcp_server_env_with_sweep` receives settings, a credential provider, a
shared credential sweep, an optional inference socket, and an optional timeout
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:93-101@build_mcp_server_env_with_sweep`, full fn to `:276`);
`build_mcp_server_env` is the fresh-sweep form for tests and single-call
callers (`kask/crates/kask_bridge/src/mcp_servers/env.rs:315@build_mcp_server_env`). It then:

1. filters non-secret configuration and adds the database catalog and delegated
   tool grant (`kask/crates/kask_bridge/src/mcp_servers/env.rs:102-134@build_mcp_server_env_with_sweep`);
2. filters and resolves credentials from shell or keychain, with first-run
   provisioning for the shared database passphrase
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:136-250@build_mcp_server_env_with_sweep`);
3. adds the inference socket and timeout
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:252-273@build_mcp_server_env_with_sweep`).

Unknown IDs receive neither credentials nor configuration
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:13@filter_credentials_for_server,706@filter_config_env_for_server`).

## Nonblocking composition

The deferred composition task samples the current Zed user but never waits for
one; it uses `"kask"` when absent (`crates/zed/src/main.rs:1436-1451`). The
same task provisions storage, installs memory/context hooks, installs the
condenser, and launches the configured servers
(`crates/zed/src/main.rs:1684-1745,2161,2465-2500`). The regulation archive
upgrade is idempotent and recoverable: when credential provisioning fails, a
dedicated retry keyed on the credential sweep's recovery signal re-runs
provision → open → upgrade without blocking the rest
(`crates/zed/src/main.rs:3228-3463`).

## Procedures

### Add a built-in MCP server

Use this procedure to add a managed MCP server without leaking unrelated
configuration or credentials. The canonical registry currently contains 12
servers (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:36-527@BUILT_IN_MCP_SERVERS`).

```mermaid
flowchart TD
    A[Add one BuiltinMcpServer entry] --> B[Declare credentials allowlist]
    B --> C[Declare config_env allowlist]
    C --> D[Emit required non-secret settings]
    D --> E[Pin allowlist and live router surfaces]
    E --> F[Run focused tests and script/clippy]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-002
verified_date: 2026-12-16
verified_against: kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-21; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:26-488; kask/crates/kask_bridge/src/mcp_servers/env.rs:259-562
status: VERIFIED
-->

#### 1. Add the descriptor

Add one `BuiltinMcpServer` value to `BUILT_IN_MCP_SERVERS`. Supply a unique
`id`, the binary name, the settings description, and both allowlists. The
registry order is stable and used by the panel
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:36-527@BUILT_IN_MCP_SERVERS`). The ID and description
views derive from the registry, so no companion list is maintained
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:532@builtin_mcp_server_ids,579@builtin_mcp_server_pairs`).

#### 2. Declare the credential boundary

Declare `&[]` when the server reads no secrets, or `&[...]` with only the
exact credential environment names it consumes — the allowlist is
non-optional, so every server declares its credential boundary explicitly
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:14-17`).

`filter_credentials_for_server` passes only the declared names and gives an
unknown ID no credentials (`kask/crates/kask_bridge/src/mcp_servers/env.rs:13@filter_credentials_for_server`).
Add an allowlist-alignment test beside the existing per-server tests, such as
`research_allowlist_matches_actual_reads`
(`kask/crates/kask_bridge/src/mcp_servers/tests.rs:787@research_allowlist_matches_actual_reads`).

#### 3. Declare the non-secret configuration boundary

Set `config_env` to `&[]` or an exact list of non-secret variables emitted
by `KaskSettings::mcp_env` (`kask/crates/kask_bridge/src/settings.rs:1161@KaskSettings::mcp_env`). The
config filter also fails closed for unknown IDs
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:706@filter_config_env_for_server`). Do not place database
passphrases or API keys in this list.

The current `media` descriptor is the worked example: four credentials
(`OPENROUTER_API_KEY`, `DEEPINFRA_API_KEY`, `HKASK_SERPAPI_API_KEY`,
`HKASK_DB_PASSPHRASE`) and eleven configuration variables, including the
IPC socket, data/artifact roots, gallery DB, six media-model fields (STT,
cross-check fleet, vision, sound-annotation, tagging, pass), and the
embedding model (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:279-333`).

#### 4. Emit new settings through `mcp_env`

If the server needs a new non-secret setting, add it to the relevant settings
sub-structure and its `mcp_env` emitter, then add that exact environment name to
the server descriptor. Defaults belong only in `Default` implementations
(`kask/crates/kask_bridge/src/settings.rs:30-34`). The emitted-default seam is
pinned by `mcp_env_emits_nothing_for_default_settings`
(`kask/crates/kask_bridge/src/mcp_env.rs:655@mcp_env_emits_nothing_for_default_settings`).

Do not invent a batch-size control or a second database-passphrase setting. The
general settings expose concurrency, timeout, and circuit-breaker controls
(`kask/crates/kask_bridge/src/settings.rs:139-157@KaskGeneralSettings`), and all SQLCipher consumers
share `HKASK_DB_PASSPHRASE`. Rotation is
startup-coordinated via the pending slot and is documented in
[`kask-settings.md`](../../reference/kask-settings.md) under Passphrase rotation.

#### 5. Pin the registered tool surface

A router can compile while silently omitting a sub-router. Add an end-to-end
count/name pin in the server crate. The current media server pins exactly 81
registered tools in `tool_surface_is_exactly_81_registered_tools`
(`kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:16-21`).

#### 6. Validate

Run the focused server tests, the bridge allowlist tests, and then
`./script/clippy`. Confirm that:

- the registry count is still intentional;
- credential and config read sites equal their allowlists;
- the composed environment path preserves both key classes;
- the live router equals the advertised tool surface.

The composed-path regression test is
`build_mcp_server_env_composition_respects_allowlists`
(`kask/crates/kask_bridge/src/mcp_servers/tests.rs:983@build_mcp_server_env_composition_respects_allowlists`).

## Further reading

- [Bridge explanation](./explanation.md)
