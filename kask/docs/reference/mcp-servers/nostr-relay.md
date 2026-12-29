---
title: "Nostr Relay MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "0.1.3"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr Relay MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-nostr-relay`
**Tools:** 6 — `nostr_relay_status`, `nostr_relay_query`, `nostr_relay_sync`, `nostr_relay_log`, `nostr_relay_cache_ingest`, `nostr_relay_cache_query` (pinned by `tool_surface_is_exactly_6_registered_tools` at `kask/mcp-servers/hkask-mcp-nostr-relay/src/hkask_mcp_nostr_relay.rs:39-94@tool_surface_tests` and wire-matched to `hkask_ipc_wire::nostr_wire::RELAY_TOOL_NAMES`).
**Auto-start:** Yes by default with the built-in fleet (`id: "nostr-relay"`, `binary: "hkask-mcp-nostr-relay"`, `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:381-407@BUILT_IN_MCP_SERVERS`). Disabled by default on privacy-marked threads via `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS` (`crates/settings_content/src/settings_content.rs:2565-2574`).

The Nostr relay server (D105) runs an in-process loopback WebSocket relay (`127.0.0.1:<port>`) backed by an unencrypted LMDB event archive under `{data_dir}/mcp/nostr-relay/events`, admitting only verified public events authored by public keys on the operator's allowlist.[^nip-01][^nip-11] It holds no Nostr key, receives no credentials (`credentials: &[]`), and never signs or pushes events out to public relays. A separate disposable Following cache at `{data_dir}/mcp/nostr-relay/cache` holds the followed accounts' recent events for the Nostr panel; it is not the archive, is never written by relay admission or sync, and is pruned by `kask.nostr.relay.cache_days` (default 30, `0` disables). Cache ingest verifies each event's id and signature; the archive's allowlist does not apply to it.

The relay does not install or spawn Git transport processes. NIP-34 Git transport is Rust-native: the editor resolves verified announcements through `nostr-client` and runs ordinary Git against the advertised object store. This keeps Git object transport outside the relay's signed-event archive boundary.

## Architecture & admission perimeter

Three internal modules enforce the loopback archive boundary (`kask/mcp-servers/hkask-mcp-nostr-relay/src/hkask_mcp_nostr_relay.rs:9-27`):

1. **HTTP/WebSocket listener (`accept.rs`):** Binds `127.0.0.1` (`port = 0` selects an OS-assigned port unless `kask.nostr.relay.port` fixes one), serves NIP-11 relay metadata (`SUPPORTED_NIPS = [1, 9, 11, 34, 40, 62]`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:71@SUPPORTED_NIPS` — including NIP-34 Git collaboration kinds `30617`, `30618`, `1617`–`1619`, `1621`, `1630`–`1633`, and Git service lists `10317` from allowlisted authors, D112, and NIP-40 expiration enforcement), and rejects browser-originated requests carrying an `Origin` header before WebSocket upgrade (`kask/mcp-servers/hkask-mcp-nostr-relay/src/accept.rs:176@serve`).[^nip-09][^nip-62]
2. **Single admission rule (`admission.rs`):** Both WebSocket `EVENT` frames and `nostr_relay_sync` pulls pass through the same allowlist, kind, timestamp, expiration, and size gate (`allowed_authors` only; empty allowlist admits nothing; direct-message kinds refused; `MAX_EVENT_CONTENT_CHARS = 131,072`, `MAX_EVENT_TAGS = 2,500`, `MAX_FUTURE_CREATED_AT_SECS = 900`, and NIP-40 expiration enforced and advertised directly in NIP-11 `limitation`; every decision recorded in a bounded ring buffer). An optional, default-off WoN policy (`won_policy.rs`) adds structural funding-proof Commit admission and per-author Escalation rate limiting; it is enabled only by the advanced `kask.nostr.relay` settings and never changes the generic default.
3. **Listener announcement (`AnnouncementGuard`):** On bind, writes `mcp/nostr-relay/listener.json` under `HKASK_DATA_DIR` so `hkask-mcp-nostr-client` discovers `ws://127.0.0.1:<port>` without manual configuration, removing the file on shutdown (`kask/crates/hkask-mcp-server/src/loopback_announcement.rs:54@AnnouncementGuard`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:1001@run`).

**Known access limit:** The loopback listener does not authenticate local OS processes — any same-machine process can connect and read stored events, so the archive stores public events only (disclosed in `ACCESS_LIMITS` at `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:53@ACCESS_LIMITS` and in NIP-11).

## Configuration

Startup reads operator policy once via `Config::from_env` (`kask/mcp-servers/hkask-mcp-nostr-relay/src/config.rs:21-34@Config`), unconditionally emitted from `kask.nostr.relay` by `emit_nostr_relay_env`:

| Env var | Source setting | Default / validation |
|---------|----------------|----------------------|
| `HKASK_DATA_DIR` | `kask.data_dir` | Resolves `mcp/nostr-relay/events`, `mcp/nostr-relay/cache`, and `mcp/nostr-relay/listener.json` |
| `HKASK_NOSTR_RELAY_PORT` | `kask.nostr.relay.port` | `0` (ephemeral loopback port) |
| `HKASK_NOSTR_RELAY_AUTHORS` | `kask.nostr.relay.allowed_authors` | Comma-joined `npub` or 64-hex public keys; empty admits zero events |
| `HKASK_NOSTR_RELAY_SYNC_RELAYS` | `kask.nostr.relay.sync_relays` | Comma-joined public `wss://` relays (`validate_sync_relay` rejects `ws://`, `localhost`, and private/loopback/link-local IP literals, surfacing skipped entries in `configuration_warnings`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/config.rs:102-114@validate_sync_relay`) |
| `HKASK_NOSTR_RELAY_CACHE_DAYS` | `kask.nostr.relay.cache_days` | Default `30`. Look-back window and age bound for the separate Following cache; `0` disables eviction. Invalid values warn and keep the default. |
| `HKASK_NOSTR_RELAY_WON_REQUIRE_FUNDING_PROOF` | `kask.nostr.relay.won_require_funding_proof` | Default `false`. When `true`, kind `4601` Commits must carry the structural `2-of-3-presigned-v1` funding descriptor; this is not on-chain verification. |
| `HKASK_NOSTR_RELAY_WON_ESCALATION_LIMIT` | `kask.nostr.relay.won_escalation_limit_per_author` | Default `0` (unlimited). Positive values cap admitted WoN Escalations per allowlisted author; one author's spam cannot suppress another party's alarm. |

Sync uses the same guarded transport as the Nostr client: each relay hostname is resolved once, every answer must be public, and only validated addresses are dialed with the original TLS SNI/Host. The former separate DNS preflight is removed; a hostname whose answer contains a non-public address fails at the connection itself (`kask/crates/hkask-mcp-server/src/nostr_transport.rs`).

## Tool catalog (6 tools)

All tool handlers live on `NostrRelayServer` in `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs`:

| Tool | Handler | PKO / DC-BIBO | Contract |
|------|---------|---------------|----------|
| `nostr_relay_status` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:408@NostrRelayServer::nostr_relay_status` | `pko:ProcedureExecution` / `bibo:Report` | Read-only status: listener state (`listening` or `down`), bound loopback URL, archived event count, allowlisted author count, configured sync relays, optional WoN policy (`won_require_funding_proof`, `won_escalation_limit_per_author`), WoN admission counters, `configuration_warnings`, and `ACCESS_LIMITS`. |
| `nostr_relay_query` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:483@NostrRelayServer::nostr_relay_query` | `pko:ProcedureExecution` / `dcterms:Dataset` | Queries local LMDB archive newest-first by optional `authors`, `kinds`, `references` (`e` tags), `search` text, `since`/`until`, and `limit` (`DEFAULT_QUERY_EVENTS = 20`, `MAX_QUERY_EVENTS = 100`). |
| `nostr_relay_sync` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:546@NostrRelayServer::nostr_relay_sync` | `pko:StepExecution` / `dcterms:Dataset` | Pull-only sync copying allowlisted authors' events from configured public `sync_relays` (or a named subset) into the local archive. Each author keeps independent per-relay `until` backfill cursors in `sync-state.json`; a relay that completes backfill switches to incremental `since` (`SYNC_OVERLAP_SECS = 300`). A bounded NIP-45 `COUNT` distinguishes a true short page from a relay result cap; reachable capped history advances, while an unreachable same-timestamp boundary is reported `stalled` rather than silently completed (`kask/mcp-servers/hkask-mcp-nostr-relay/src/sync.rs:309-527`, `kask/mcp-servers/hkask-mcp-nostr-relay/src/sync/state.rs:84-220`). `CONNECT_TIMEOUT = 10 s`, `FETCH_TIMEOUT = 30 s`, `MAX_EVENTS_PER_SYNC = 5,000`. Fan-out is bounded by `MAX_SYNC_RELAYS = 32` and `MAX_SYNC_AUTHORS = 500` (`kask/mcp-servers/hkask-mcp-nostr-relay/src/config.rs:14-17`), and incremental follow-up paging stops at `MAX_INCREMENTAL_FOLLOWUP_ROUNDS = 100` or `MAX_INCREMENTAL_FOLLOWUP_BUDGET = 600 s` (`kask/mcp-servers/hkask-mcp-nostr-relay/src/sync.rs:40-45`). A process-wide `try_lock` admits one sync at a time; a concurrent call returns `rate_limited` naming the in-progress sync instead of multiplying relay work (`kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:573-577`). |
| `nostr_relay_log` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs:596@NostrRelayServer::nostr_relay_log` | `pko:ProcedureExecution` / `bibo:Report` | Reads recent WebSocket and sync admission/refusal decisions newest-first (`DEFAULT_LOG_DECISIONS = 50`, max `200`). |
| `nostr_relay_cache_ingest` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs` | `pko:StepExecution` / `dcterms:Dataset` | Verifies complete NIP-01 events and stores them in the separate Following cache (max 200 per call). Refuses forged or truncated display rows by index; never writes the archive. |
| `nostr_relay_cache_query` | `kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs` | `pko:ProcedureExecution` / `dcterms:Dataset` | Reads the separate Following cache newest-first by optional `authors`, `kinds`, `since`, and `limit` (default 50, max 200). The configured retention window is always applied as a read bound. |

Dual-axis P5.4 ontology annotation is wired in `kask/mcp-servers/hkask-mcp-nostr-relay/src/ontology.rs:18-47`.

## Cross-links

- [MCP Server Registry](README.md) — fleet catalog
- [Nostr Client MCP Server Reference](nostr-client.md) — reads from and publishes to this local relay
- [Nostr Blossom MCP Server Reference](../../README.md#nostr-blossom-mcp-server-reference) — companion loopback Blossom media sidecar
- [Kask Settings Reference](../kask-settings.md#nostr-kasknostrsettings) — `kask.nostr.relay` settings
- `DIVERGENCE.md` D105 — the live seam record (the 2026-11-11 design proposal and admission-perimeter rulings are archived in git history)

## Footnotes

[^nip-01]: Nostr Implementation Possibilities. *NIP-01: Basic protocol flow description*. https://github.com/nostr-protocol/nips/blob/master/01.md
[^nip-09]: Nostr Implementation Possibilities. *NIP-09: Event Deletion Request*. https://github.com/nostr-protocol/nips/blob/master/09.md
[^nip-11]: Nostr Implementation Possibilities. *NIP-11: Relay Information Document*. https://github.com/nostr-protocol/nips/blob/master/11.md
[^nip-62]: Nostr Implementation Possibilities. *NIP-62: Request to Vanish*. https://github.com/nostr-protocol/nips/blob/master/62.md
