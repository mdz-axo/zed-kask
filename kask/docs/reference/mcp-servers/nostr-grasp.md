---
title: "Nostr Grasp MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-11-28
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr Grasp MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-nostr-grasp`
**Tools:** 3 — `nostr_grasp_status`, `nostr_grasp_list`, `nostr_grasp_log` (pinned by `tool_surface_is_exactly_3_registered_tools` at `kask/mcp-servers/hkask-mcp-nostr-grasp/src/hkask_mcp_nostr_grasp.rs:96@tool_surface_tests` and wire-matched to `hkask_ipc_wire::nostr_wire::GRASP_TOOL_NAMES`).
**Auto-start:** Yes by default with the built-in fleet (`id: "nostr-grasp"`, `binary: "hkask-mcp-nostr-grasp"`, `kask/crates/kask_bridge/src/mcp_servers/catalog.rs`). Disabled by default on privacy-marked threads via `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS` (`crates/settings_content/src/settings_content.rs`, pinned by `nostr_grasp_is_disabled_on_private_threads_by_default`).

The Nostr Grasp server (D113) is a dedicated loopback Git Smart-HTTP sidecar alongside `hkask-mcp-nostr-relay` (D105) and `hkask-mcp-nostr-blossom` (D109). It stores bare Git repositories on disk under `{data_dir}/mcp/nostr-grasp/repos/<npub>/<repo>.git` so users can choose a local sovereign Git mirror alongside remote Grasp servers, GitHub, or GitLab under NIP-34 (`git-nostr.dev`). Its MCP tool surface is strictly read-only.

## Storage, HTTP perimeter & announcement

1. **Bare repository store (`RepoStore`):** Stores standard bare Git repositories under `{data_dir}/mcp/nostr-grasp/repos/<owner_npub>/<repo_id>.git` with strict `<npub>` decoding and safe repository-name validation (`[a-zA-Z0-9._-]`, no path traversal). Enforces the configured `max_bytes` disk quota (`507 Insufficient Storage` on push when exceeded).
2. **Loopback Git Smart-HTTP listener & two-tier push gate (`http.rs`):** Binds `127.0.0.1:<port>`, refuses any request carrying an `Origin` header (`403 Forbidden`), enforces `Host` header validation (loopback or configured `public_host`), permits loopback pushes (`git-receive-pack`) only for allowlisted `<npub>` paths, and refuses all non-loopback `public_host` pushes (`403 Forbidden`) to prevent unauthenticated public-internet writes.
3. **Listener announcement (`AnnouncementGuard`):** Writes `mcp/nostr-grasp/listener.json` under `HKASK_DATA_DIR` on bind so `GitPanel` (`crates/git_ui/src/nostr_remote_ui.rs`) and `nostr_panel` discover the active loopback URL without manual configuration, removing the file on shutdown.
4. **Zero credentials:** Receives `credentials: &[]` — holds no Nostr secret key and signs nothing.

## Configuration

Startup reads five environment variables via `Config::from_env` (`kask/mcp-servers/hkask-mcp-nostr-grasp/src/config.rs`), emitted by `emit_nostr_grasp_env` (`kask/crates/kask_bridge/src/mcp_env.rs`):

| Env var | Source setting | Default / validation |
|---------|----------------|----------------------|
| `HKASK_DATA_DIR` | `kask.data_dir` | Resolves `mcp/nostr-grasp/{repos,listener.json}` |
| `HKASK_NOSTR_GRASP_PORT` | `kask.nostr.grasp.port` | `0` (OS-assigned loopback port) |
| `HKASK_NOSTR_GRASP_MAX_BYTES` | `kask.nostr.grasp.max_bytes` | `10,737,418,240` (10 GiB; `0` disables quota) |
| `HKASK_NOSTR_GRASP_PUBLIC_URL` | `kask.nostr.grasp.public_base_url` | `""` (when set, requires `https://` on a public host with no credentials, query, or fragment) |
| `HKASK_NOSTR_GRASP_AUTHORS` | `kask.nostr.relay.allowed_authors` (+ `kask.nostr.npub`) | Comma-joined `npub` or 64-hex public keys permitted to host/push; malformed entries recorded in `refused` without echoing raw text |

## Tool catalog (3 tools)

| Tool | PKO / DC-BIBO | Contract |
|------|---------------|----------|
| `nostr_grasp_status` | `pko:ProcedureExecution` / `bibo:Report` | Reports HTTP listener state/URL, repo count, disk usage vs `max_bytes` quota, optional `public_base_url`, allowlisted author count, refused config entries, and `ACCESS_LIMITS`. |
| `nostr_grasp_list` | `pko:ProcedureExecution` / `dcterms:Dataset` | Lists hosted bare repositories newest-modified first (`default 50`, max `200`), optionally filtered by owning author (`npub` or 64-hex). |
| `nostr_grasp_log` | `pko:ProcedureExecution` / `bibo:Report` | Reads recent in-memory HTTP admission, clone, and push decisions newest-first (`default 50`, max `200`). |

## Cross-links

- [MCP Server Registry](README.md) — fleet catalog
- [Nostr Relay MCP Server Reference](nostr-relay.md) — companion loopback event archive (NIP-34 admitted)
- [Nostr Blossom MCP Server Reference](nostr-blossom.md) — sibling loopback media sidecar (D109)
- [Kask Settings Reference](../kask-settings.md#nostr-kasknostrsettings) — `kask.nostr.git` and `kask.nostr.grasp` settings
