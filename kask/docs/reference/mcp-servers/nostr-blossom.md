---
title: "Nostr Blossom MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-27
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr Blossom MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-nostr-blossom`
**Tools:** 3 — `nostr_blossom_status`, `nostr_blossom_list`, `nostr_blossom_log` (pinned by `tool_surface_is_exactly_3_registered_tools` in `src/hkask_mcp_nostr_blossom.rs`).
**Registration:** built-in server `id: "nostr-blossom"`, `binary: "hkask-mcp-nostr-blossom"` in `BUILT_IN_MCP_SERVERS` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:475-492`).

Local content-addressed Nostr Blossom media sidecar implementing BUD-01 / BUD-02 / BUD-06 / BUD-13 with streaming upload, range requests, immutable caching, reference-counted deletion, allowlist enforcement, and quota tracking.

## Security & Read-Only MCP Surface

- **Zero credentials in child:** `credentials: &[]` in `catalog.rs`.
- **Read-only MCP tools:** All 3 MCP tools are strictly read-only inspection surfaces (`no_tool_writes_policy_or_deletes_events`); media uploads and mirroring cross through the authenticated HTTP sidecar and `hkask-mcp-nostr-client` (`nostr_blossom_archive`, `nostr_blossom_mirror`).
- **Crash-safe refcounted storage:** Staging writes use distinct files per writer, last-owner deletes unlink before finalizing with retryable tombstones on unlink failure, and `storage::prop_tests::blob_store_refcount_quota_and_disk_files_conserve` pins refcount/quota/disk conservation.

## Tool Surface (3 tools)

| Tool | Role | Dual-Axis Ontology | Summary |
|---|---|---|---|
| `nostr_blossom_status` | Read-only | `pko:ProcedureExecution` / `bibo:Report` | HTTP listener address, blob count, disk usage, quota, optional `public_base_url`, allowlisted author count, and access limits |
| `nostr_blossom_list` | Read-only | `pko:ProcedureExecution` / `bibo:Report` | Blobs stored in the local sidecar, newest first, optionally filtered by owning author (`npub` or 64-char hex) |
| `nostr_blossom_log` | Read-only | `pko:ProcedureExecution` / `bibo:Report` | Recent admission, upload, and delete decisions kept in memory (up to 200, newest first) |

## Reference Model & Verification

- **Reference model:** [`research/nostr-reference-model.md`](../../research/nostr-reference-model.md) (Segment F — BUD-02/BUD-13 + NIP-92).
- **Oracles:** `cargo test -p hkask-mcp-nostr-blossom --lib` (26 unit/integration/property tests), `tool_surface_pin!` (3 tools), and `src/ontology.rs` (`dual_axis_annotate!`).
