---
title: "kask_bridge — Reference"
audience: [developers, architects, agents working at the zed↔hKask seam]
last_updated: 2026-12-29
version: "2.0.0"
status: "Active"
domain: "Integration"
mds_categories: [domain, composition, trust, lifecycle]
---

# kask_bridge — Reference

`kask_bridge` is the D8 adapter between portable hKask ports and Zed-side
runtime facilities. Its governing dependency invariant and module root are at
`kask/crates/kask_bridge/src/kask_bridge.rs:3-10,26-162`.

| Topic | Section |
| --- | --- |
| Top-level modules and IPC transport bounds | [Current module surface](#current-module-surface) |
| `KaskSettings` hierarchy and defaults | [Settings hierarchy](#settings-hierarchy) |
| Built-in MCP catalog (13 workspace servers + external Ardia) and allowlists | [Built-in MCP registry](#built-in-mcp-registry) |
| Child-process environment composition | [Child environment lifecycle](#child-environment-lifecycle) |
| Startup composition and archive recovery | [Nonblocking composition](#nonblocking-composition) |
| Adding a built-in MCP server | [Procedures](#procedures) |

## Current module surface

The crate root declares 35 top-level production modules
(`kask/crates/kask_bridge/src/kask_bridge.rs:26-145`; two additional declarations,
`test_support` and `gemba_walk_board_real_tests`, are `#[cfg(test)]`):

`affordance`, `baseline_snapshot`, `condenser_bridge`, `context_injector`,
`credential_recovery`, `credentials`, `regulation_archive_recovery`,
`database_maintenance`, `delegation_grants`, `goals`, `identity`,
`inference_chat`, `passphrase_rotation`,
`inference_embedding`, `inference_ipc_server`, `inference_providers`,
`inference_socket`, `mcp_env`, `mcp_servers`, `memory`, `model_resolution`,
`nostr_bunker`, `nostr_dm`, `nostr_signing`, `nwc_rail`, `settings`,
`wallet_approval`, `wallet_runtime`, `metacognition_bridge`,
`directive_bridge`, `algedonic_log_bridge`, `context_server_health_bridge`,
`ocr_health_bridge`, `experimentation_health_bridge`, `gemba_walk_board`.

The public re-exports are defined at
`kask/crates/kask_bridge/src/kask_bridge.rs:30-162`. Skill execution is not a
bridge module; the agent-side `SkillTool` owns body injection — the bridge root
exports no skill executor (`kask/crates/kask_bridge/src/kask_bridge.rs:72-162`).

### Inference IPC transport bounds

`InferenceIpcServer` no longer stops its only listener on an accept error:
`accept_one_with_retry` logs and retries with capped exponential backoff
(100 ms doubling to 5 s), and an admitted connection resets the failure budget
(`kask/crates/kask_bridge/src/inference_ipc_server.rs:97-125`). A
connected child must send its request line within 30 s, and a ready response is
written and flushed under a separate 30 s deadline (`IPC_RESPONSE_WRITE_TIMEOUT`)
so a non-draining peer cannot hold a handler task open
(`kask/crates/kask_bridge/src/inference_ipc_server.rs:81-83,1061-1062`). The
client-side 10 s connect and 30 s request-write deadlines are documented in
the [`hkask-inference` reference](../hkask-inference/reference.md#inferenceipcclient).

## Settings hierarchy

`KaskSettings` contains the data and artifact roots plus 16 subsystem sections:
`general`, `mcp`, `curator`, `memory`, `condenser`, `research`,
`experimentation`, `corpus`, `scenarios`, `media`, `models`,
`private_inference`, `nostr`, `listening_posts`, `wallet`, and `security`
(`kask/crates/kask_bridge/src/settings.rs:41-110@KaskSettings`).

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
        +listening_posts: KaskListeningPostsSettings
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
        +compact_profile_models: Vec~String~
    }
    KaskSettings --> KaskGeneralSettings
    KaskSettings --> KaskMcpSettings
    KaskSettings --> KaskModelsSettings
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-003
verified_date: 2026-12-28
verified_against: kask/crates/kask_bridge/src/settings.rs:41-110@KaskSettings; kask/crates/kask_bridge/src/settings.rs:142-160@KaskGeneralSettings; kask/crates/kask_bridge/src/settings.rs:185-196@KaskMcpSettings; kask/crates/kask_bridge/src/settings.rs:857-907@KaskModelsSettings
status: VERIFIED
-->

There is no general batch-size setting and no per-DB passphrase setting.
The database passphrase is provisioned once and shared by SQLCipher consumers
(`crates/zed/src/main.rs:1730-1748`); scheduled rotation is applied at startup
by `run_pending_db_passphrase_rotation` (`crates/zed/src/main.rs:526`) — see
[`kask-settings.md`](../../reference/kask-settings.md) under Passphrase rotation.

### Defaults

| Settings type | Current defaults | Evidence |
| --- | --- | --- |
| `KaskGeneralSettings` | concurrency 96; timeout 300s; circuit threshold 3; open interval 30s | `kask/crates/kask_bridge/src/settings.rs:142-160@KaskGeneralSettings` |
| `KaskMcpSettings` | load defaults; empty overrides; empty delegated-tool grants | `kask/crates/kask_bridge/src/settings.rs:185-196@KaskMcpSettings` |
| `KaskCuratorSettings` | always on; algedonic threshold 0.8; `collaboration` interaction mode | `kask/crates/kask_bridge/src/settings.rs:227-238@KaskCuratorSettings` |
| `KaskMemorySettings` | consolidation 300s; confidence 0.3; recall 5 at 0.3; auto-inject; federated auto-inject off with empty `federated_source_ids`; distillation 600s/300s; memory life 90 from `MemoryStore::default_memory_life_days`; forgetting 7 | `kask/crates/kask_bridge/src/settings.rs:252-306@KaskMemorySettings`; `kask/crates/hkask-memory/src/memory_store.rs:305@MemoryStore::default_memory_life_days` |
| `KaskCondenserSettings` | normal profile; incoming-result compression off | `kask/crates/kask_bridge/src/settings.rs:332-343@KaskCondenserSettings` |
| `KaskCorpusSettings` | dimension 1024; deprecated `embedding_model` fallback empty; template root `kask/registry` | `kask/crates/kask_bridge/src/settings.rs:372-393@KaskCorpusSettings` |
| `KaskNostrSettings` | empty `npub`, `seed_relays`, `blossom_servers`; `autopublish: false`; `relay` (`port: 0`, empty allowlist/sync relays); `blossom` (`port: 0`, `max_bytes: 10 GiB`, empty `public_base_url`) | `kask/crates/kask_bridge/src/settings.rs:407-450@KaskNostrSettings` |
| `KaskListeningPostsSettings` | schema `version` + empty `posts` list (public policy only; credential refs use `kask://credentials/...`) | `kask/crates/kask_bridge/src/settings.rs:478-483@KaskListeningPostsSettings` |
| `KaskMediaSettings` | STT, cross-check STT fleet, vision, and sound-annotation models use shared constants; allowed gallery roots are empty, stream height is 720, and image-cache retention is 30 days; the former TTS/image/video fields are removed | `kask/crates/kask_bridge/src/settings.rs:779-820@KaskMediaSettings` |
| `KaskModelsSettings` | default GLM 5.3; canonical embedding default from `default_embedding_model()`; classifier GLM 5.2; QA generator empty; OCR from `DEFAULT_OCR_MODEL` (`RunPod/kask-ocr`); reranker from `DEFAULT_RERANK_MODEL`; decision from `DEFAULT_DECISION_MODEL` (`OpenRouter/typesafe/jev-1.14`); empty `compact_profile_models` | `kask/crates/kask_bridge/src/settings.rs:857-948@KaskModelsSettings` |
| `KaskPrivateInferenceSettings` | private-thread disabled servers `media`, `corpus`, `research`, `nostr-relay`, `nostr-client`, `git-nostr`, `nostr-blossom`, `wallet`; local private-memory models `ollama/qwen3-embedding:0.6b`, `ollama/qwen3.5:4b`, `ollama/qwen3-reranker-4b:latest` | `kask/crates/kask_bridge/src/settings.rs:989-1014@KaskPrivateInferenceSettings` |

## Built-in MCP registry

`BUILT_IN_MCP_SERVERS` contains 14 descriptors — 13 workspace servers plus external Ardia
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`). IDs and descriptions
are derived from that registry
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:539@builtin_mcp_server_ids,586@builtin_mcp_server_pairs`).

```mermaid
classDiagram
    class BuiltinMcpServer {
        +id: str
        +binary: str
        +args: list
        +description: str
        +credentials: allowlist
        +config_env: allowlist
    }
    class Registry {
        corpus
        curator
        kata-kanban
        research
        scenarios
        media
        experimentation
        nostr-relay
        nostr-client
        git-nostr
        nostr-blossom
        wallet
        zotero
        ardia
    }
    Registry --> BuiltinMcpServer : 14 entries
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-004
verified_date: 2026-12-29
verified_against: kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-23; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS
status: VERIFIED
-->

### Allowlist sizes

Sizes below are counted directly from each descriptor in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS` (method: extraction of the
env-var names — quoted strings and const references — inside each
`credentials` / `config_env` array).

| Server | Credentials | Config |
| --- | ---: | ---: |
| `corpus` | 1 | 19 |
| `curator` | 1 | 15 |
| `experimentation` | 1 | 5 |
| `git-nostr` | 0 | 17 |
| `kata-kanban` | 1 | 2 |
| `research` | 6 | 8 |
| `scenarios` | 0 | 4 |
| `media` | 4 | 12 |
| `nostr-relay` | 0 | 7 |
| `nostr-client` | 0 | 8 |
| `nostr-blossom` | 0 | 5 |
| `wallet` | 0 | 10 |
| `zotero` | 1 | 6 |
| `ardia` | 0 | 1 |

The media server's live router is pinned at 81 tools
(`kask/mcp-servers/hkask-mcp-media/src/tool_surface_tests.rs:16-21`).

## Child environment lifecycle

`build_mcp_server_env_with_sweep` receives settings, a credential provider, a
shared credential sweep, an optional inference socket, an optional timeout, and
an optional Ardia data directory
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:332-365@build_mcp_server_env_with_sweep`,
delegating to `kask/crates/kask_bridge/src/mcp_servers/env.rs:124-324@try_build_mcp_server_env_with_sweep`);
`build_mcp_server_env` is the fresh-sweep form for tests and single-call
callers (`kask/crates/kask_bridge/src/mcp_servers/env.rs:373@build_mcp_server_env`). It then:

1. filters non-secret configuration, validates `ARDIA_DATA_DIR`, and adds the
   database catalog and delegated tool grant
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:134-170@try_build_mcp_server_env_with_sweep`);
2. filters and resolves credentials from shell or keychain, with first-run
   provisioning for the shared database passphrase
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:172-298@try_build_mcp_server_env_with_sweep`);
3. adds the inference socket and timeout
   (`kask/crates/kask_bridge/src/mcp_servers/env.rs:300-324@try_build_mcp_server_env_with_sweep`).

Unknown IDs receive neither credentials nor configuration
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:13@filter_credentials_for_server,801@filter_config_env_for_server`).

## Nonblocking composition

The deferred composition task samples the current Zed user but never waits for
one; it uses `"kask"` when absent (`crates/zed/src/main.rs:1661-1687`). The
same task provisions storage, installs memory/context hooks, installs the
condenser, and launches the configured servers
(`crates/zed/src/main.rs:1730-1806,2010-2065,2119-2126,2680-2745`). The regulation
archive upgrade is idempotent and recoverable: when credential provisioning fails,
a dedicated retry keyed on the credential sweep's recovery signal re-runs
provision → open → upgrade without blocking the rest
(`crates/zed/src/main.rs:3440-3714`).

## Procedures

### Add a built-in MCP server

Use this procedure to add a managed MCP server without leaking unrelated
configuration or credentials. The canonical registry currently contains 14
servers (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`).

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
verified_date: 2026-12-28
verified_against: kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-23; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS; kask/crates/kask_bridge/src/mcp_servers/env.rs:124-392,801-819
status: VERIFIED
-->

#### 1. Add the descriptor

Add one `BuiltinMcpServer` value to `BUILT_IN_MCP_SERVERS`. Supply a unique
`id`, the binary name, any fixed `args`, the settings description, and both
allowlists. The registry order is stable and used by the panel
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`). The ID and description
views derive from the registry, so no companion list is maintained
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:539@builtin_mcp_server_ids,586@builtin_mcp_server_pairs`).

#### 2. Declare the credential boundary

Declare `&[]` when the server reads no secrets, or `&[...]` with only the
exact credential environment names it consumes — the allowlist is
non-optional, so every server declares its credential boundary explicitly
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:16-19`).

`filter_credentials_for_server` passes only the declared names and gives an
unknown ID no credentials (`kask/crates/kask_bridge/src/mcp_servers/env.rs:13@filter_credentials_for_server`).
Add an allowlist-alignment test beside the existing per-server tests, such as
`research_allowlist_matches_actual_reads`
(`kask/crates/kask_bridge/src/mcp_servers/tests.rs:946@research_allowlist_matches_actual_reads`).

#### 3. Declare the non-secret configuration boundary

Set `config_env` to `&[]` or an exact list of non-secret variables emitted
by `KaskSettings::mcp_env` (`kask/crates/kask_bridge/src/settings.rs:1163@KaskSettings::mcp_env`). The
config filter also fails closed for unknown IDs
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:801@filter_config_env_for_server`). Do not place database
passphrases or API keys in this list.

The current `media` descriptor is the worked example: four credentials
(`OPENROUTER_API_KEY`, `DEEPINFRA_API_KEY`, `HKASK_SERPAPI_API_KEY`,
`HKASK_DB_PASSPHRASE`) and twelve configuration variables, including the
IPC socket, data/artifact roots, gallery DB, media-model fields (STT,
cross-check fleet, vision, sound-annotation, pass), allowed gallery roots,
cache retention days, and the embedding model
(`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:289-347`).

#### 4. Emit new settings through `mcp_env`

If the server needs a new non-secret setting, add it to the relevant settings
sub-structure and its `mcp_env` emitter, then add that exact environment name to
the server descriptor. Defaults belong only in `Default` implementations
(`kask/crates/kask_bridge/src/settings.rs:35-39`). The emitted-default seam is
pinned by `mcp_env_emits_nothing_for_default_settings`
(`kask/crates/kask_bridge/src/mcp_env.rs:659@mcp_env_emits_nothing_for_default_settings`).

Do not invent a batch-size control or a second database-passphrase setting. The
general settings expose concurrency, timeout, and circuit-breaker controls
(`kask/crates/kask_bridge/src/settings.rs:142-160@KaskGeneralSettings`), and all SQLCipher consumers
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
(`kask/crates/kask_bridge/src/mcp_servers/tests.rs:1142@build_mcp_server_env_composition_respects_allowlists`).

## Further reading

- [Bridge explanation](./explanation.md)
