---
title: "kask_bridge — Explanation"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "1.8.0"
status: "Active"
domain: "Integration"
mds_categories: [trust, curation]
---

# kask_bridge — Explanation

`kask_bridge` is the sole crate allowed to depend on both hKask and Zed-side
facilities. The dependency-direction invariant is explicit in
`kask/crates/kask_bridge/src/kask_bridge.rs:3-10`: hKask crates define portable
ports; the bridge implements those ports over the editor runtime.

## Why the bridge is one seam

The bridge keeps integration policy reviewable in one place. Its current
35 top-level production modules (plus 2 `#[cfg(test)]` modules; the pure-Rust
inference circuit-breaker state machine moved to
`hkask-regulation::inference_circuit`) cover instrument
affordances, baseline snapshots, condensation, context injection, credentials
and credential recovery, regulation-archive recovery, database maintenance,
delegation grants, goal host orchestration, identity, inference
chat/embedding adapters, inference IPC/provider/socket support,
Nostr bunker/DM/signing, NWC, wallet approval/runtime, scheduled passphrase
rotation, MCP environment and registry wiring, memory, model resolution,
settings, metacognition, directives, algedonic log and board sinks, and
context-server, experimentation, and OCR health sources
(`kask/crates/kask_bridge/src/kask_bridge.rs:26-145`).

That width is deliberate: moving any of those adapters into a portable hKask
crate would reverse the dependency direction. Skill body execution remains in
the Zed `agent` crate rather than the bridge; the bridge root exports no skill
executor (`kask/crates/kask_bridge/src/kask_bridge.rs:59-143`).

## Startup is deferred but nonblocking

The composition task does not wait for a Zed account. It reads the current user
if one is already available and otherwise proceeds immediately with the
fallback identity `"kask"` (`crates/zed/src/main.rs:1661-1687`). Provisioning,
memory wiring, model-dependent hooks, and MCP launch therefore happen in a
deferred foreground task without making login a prerequisite. The regulation
archive upgrade is idempotent: when credential provisioning fails, a dedicated
retry keyed on the credential sweep's recovery signal re-runs
provision → open → upgrade in its own task, so embedding/memory wiring never
waits on it (`crates/zed/src/main.rs:3440-3714`). Every SQLCipher opener in the
process uses one `DatabaseRegistry`, and the public curator memory and regulation
archive share one `CuratorStoreHandle` — one store set and one pool per canonical
path (`kask/crates/kask_bridge/src/memory/curator_stores.rs:28-69`).

```mermaid
sequenceDiagram
    participant Main as crates/zed/src/main.rs
    participant Bridge as kask_bridge
    participant Agent as agent hooks
    participant MCP as managed MCP runtime

    Main->>Main: spawn deferred composition task
    Main->>Main: read current Zed user without waiting
    alt user already available
        Main->>Bridge: derive agent name from username
    else user unavailable
        Main->>Bridge: use fallback identity kask
    end
    Main->>Bridge: provision one shared DB passphrase
    Main->>Bridge: open the shared store set through the registry and install context hooks
    Main->>Bridge: install inference and condenser hooks
    Main->>MCP: launch configured built-in servers
    Main-->>Agent: editor startup remains responsive
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-006
verified_date: 2026-12-28
verified_against: crates/zed/src/main.rs:1661-1687 (deferred wiring, fallback identity); crates/zed/src/main.rs:1730-1748 (passphrase provisioning), 3440-3714 (archive upgrade + recovery retry); crates/zed/src/main.rs:1799-1806,2010-2126 (shared CuratorStoreHandle + RealMemoryPort install + context injector); crates/zed/src/main.rs:2680-2745 (MCP launch via McpRuntime); kask/crates/kask_bridge/src/memory/curator_stores.rs:28-69 (shared store set)
status: VERIFIED
-->

There is one SQLCipher passphrase for curator (shared + private), corpus, kata-kanban, research, and experimentation databases. Scheduled
rotation is startup-coordinated: `schedule_db_passphrase_rotation` writes the
pending slot (`hkask_db_passphrase_pending`) plus a pending record file, and
`run_pending_db_passphrase_rotation` applies it before any DB opens
(`crates/zed/src/main.rs:526`), with the keychain write always LAST — the full
lifecycle is documented in [`kask-settings.md`](../../reference/kask-settings.md)
under Passphrase rotation.

## Why MCP environment construction is centralized

`build_mcp_server_env_with_sweep` is the canonical child-process environment
path (delegating to `try_build_mcp_server_env_with_sweep` and failing closed on
required launch-path errors). It filters non-secret configuration first, then
resolves only the server's credential allowlist, then adds the inference socket
and timeout
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:124-324@try_build_mcp_server_env_with_sweep`,
wrapped by `kask/crates/kask_bridge/src/mcp_servers/env.rs:332-365@build_mcp_server_env_with_sweep`);
`build_mcp_server_env` is the fresh-sweep form for tests and single-call
callers (`kask/crates/kask_bridge/src/mcp_servers/env.rs:373@build_mcp_server_env`). The ordering is
load-bearing because configuration and credentials are disjoint key sets
(`kask/crates/kask_bridge/src/mcp_servers/tests.rs:2028@build_mcp_server_env_composed_path_credential_survives_config_filter`).

Every built-in descriptor carries explicit `credentials` and `config_env`
allowlists. Unknown server IDs fail closed in both filters
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:13@filter_credentials_for_server,801@filter_config_env_for_server`). This makes a
server's child environment an attenuated capability rather than a copy of the
parent environment.

## Why settings defaults live in `Default`

The settings hierarchy has one source of default values: each settings type's
`Default` implementation. Content conversion consults those defaults, while
MCP environment emitters compare against them
(`kask/crates/kask_bridge/src/settings.rs:35-39,139-157`). The general
settings contain concurrency, timeout, and circuit-breaker controls—there is no
batch-size setting (`kask/crates/kask_bridge/src/settings.rs:142-160@KaskGeneralSettings`). No
settings section carries a separate passphrase field — one shared
`HKASK_DB_PASSPHRASE` covers every SQLCipher database.

## Port lifecycle

Most bridge hooks are installed after the required substrate exists. Re-settable
process-global hooks can be upgraded; one-shot hooks remain absent until their
single installation succeeds. Memory degradation is surfaced rather than
converted into false success: `RealMemoryPort` is installed only after opening,
and the context hooks are installed from that concrete port
(`crates/zed/src/main.rs:2010-2126`).

```mermaid
stateDiagram-v2
    [*] --> Deferred
    Deferred --> Wired: substrate opens and hook installs
    Deferred --> Degraded: optional substrate unavailable
    Degraded --> Wired: later recovery succeeds
    Wired --> Reconfigured: settings or model changes
    Reconfigured --> Wired: replacement hook or server restart
    Wired --> [*]: application shutdown
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-007
verified_date: 2026-12-28
verified_against: crates/zed/src/main.rs:2010-2065 (RealMemoryPort install); crates/zed/src/main.rs:2119-2264 (context injector install); crates/zed/src/main.rs:1578-1585 (restart observer + sync_kask_mcp_runtime_servers); kask/crates/kask_bridge/src/memory.rs:86-119
status: VERIFIED
-->

## Why Git transport stays outside the relay

The Nostr client and relay carry signed NIP-34 metadata; they do not carry Git
packfiles. When an operator explicitly clones or fetches a `nostr://` remote,
the Rust-native transport resolves the verified announcement to its advertised
clone URLs, then fetches commits, trees, and blobs from the selected Git object
store. The editor still owns NIP-34 signing and approval, and every Git child
has the signing variables removed (`crates/util/src/command.rs`;
`crates/git/src/repository.rs`). This separation lets repository identity and
collaboration events use Nostr without turning the relay into a Git object
host or requiring an external transport helper.

```mermaid
sequenceDiagram
    autonumber
    participant Operator as Operator
    participant Client as nostr-client
    participant Editor as kask_bridge
    participant Relay as local relay
    participant Transport as Rust transport
    participant Host as Git object store

    Client->>Editor: SignNostrGitNip34 request
    Operator->>Editor: approve publication
    Editor->>Editor: validate policy and sign
    Editor-->>Client: verified signed event
    Client->>Relay: publish NIP-34 metadata
    Operator->>Transport: clone or fetch nostr://...
    Transport->>Relay: resolve verified announcement
    Relay-->>Transport: clone URLs and signed metadata
    Transport->>Host: fetch Git objects and packfiles
    Host-->>Transport: commits, trees, blobs
    Note over Relay,Host: Relay carries signed metadata; backing host carries Git objects
    Note over Editor,Transport: Signing keys stay in the editor; Git children scrub them
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-BRIDGE-008
verified_date: 2026-12-28
verified_against: crates/util/src/command.rs:23-35 (central Nostr signing-env scrub); crates/git/src/repository.rs:3932-4056 (Git child scrub after caller env); kask/crates/kask_bridge/src/nostr_signing/admission.rs:643-656,997 (NIP-34 admission and validation); kask/crates/kask_bridge/src/nostr_signing.rs:453,625-654 (editor signing); kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs (signed-event relay boundary)
status: VERIFIED
-->

The managed `hkask-mcp-git-nostr` operation service owns durable
queued/running/succeeded/failed/cancelled/reconciling state, per-repository
serialization, idempotent retry, and redacted receipts. The Git panel's
operation center drives the same tools and polls that durable state, so a
partial publication (object push succeeded, ref-state or PR revision failed)
is shown as `reconciling`, never collapsed into a generic success toast.

### Related

- [Nostr Client MCP Server Reference](../../reference/mcp-servers/nostr-client.md)
- [Nostr Relay MCP Server Reference](../../reference/mcp-servers/nostr-relay.md)

## Further reading

- [Bridge reference — API surface and server-addition procedure](./reference.md)
