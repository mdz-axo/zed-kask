---
title: "Zotero MCP Server (`hkask-mcp-zotero`) — Reference"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-28
version: "0.42.5"
status: "Active"
domain: "Research / Corpus Curation / Data Services"
mds_categories: [domain, composition, trust, lifecycle]
---

# Zotero MCP Server (`hkask-mcp-zotero`)

**Diataxis type:** Reference
**Design authority:** `kask/crates/hkask-zotero` + `kask/mcp-servers/hkask-mcp-zotero` + `.agents/skills/zotero/SKILL.md` (superseding the 2026-12-28 implementation plan archived in git history)

`hkask-mcp-zotero` is a thin 6-tool MCP server backed by the deep domain crate `kask/crates/hkask-zotero`, speaking Zotero Local API v3 (`http://localhost:23119/api`) and Web API v3 (`https://api.zotero.org`). It keeps `zk-ref-open` canonical in Git + `{artifacts_dir}` while providing downstream bibliographic mirroring, library/group search, PDF annotation reading, citation export, and partitioned `?since=` delta syncs into `build-corpus-pipeline`.

## Credentials & Settings (`Data Services`)

- **OS Keychain slot:** `kask://credentials/zotero` (`kask_bridge::DATA_SERVICES`, `env_var: "HKASK_ZOTERO_API_KEY"`, `dashboard_url: "https://www.zotero.org/settings/keys/new"`). Rendered automatically under **Settings > Kask > Data Services → Zotero**.
- **Optional credential delivery:** `HKASK_ZOTERO_API_KEY` is marked optional at server startup so public groups and Zotero Desktop local reads work keyless; private libraries and writes fail closed with `permission_denied` naming **Settings > Kask > Data Services** when absent.
- **Config env allowlist (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`):** `HKASK_DATA_DIR`, `HKASK_ARTIFACTS_DIR`, `HKASK_ZOTERO_USER_ID`, `HKASK_ZOTERO_DEFAULT_GROUP_ID`, `HKASK_ZOTERO_ENDPOINT_MODE`, `HKASK_ZOTERO_LOCAL_API_URL`.

## Domain Invariants (`hkask-zotero`)

- **Deep module (`DM-2`):** 1 validated `ZoteroConfig` (redacts `api_key` in `Debug`), 1 unified `ZoteroError`, and 5 public operations on `ZoteroClient`.
- **Dual library targets:** `LibraryTarget::User { user_id }` (`/users/<id>`) and `LibraryTarget::Group { group_id }` (`/groups/<id>`).
- **D10 fail-closed publish safety:** `build_zk_ref_open_manifest` checks every census entry against the 8-class D10 allowlist before publishing; `publish_manifest_batch` defaults to `metadata_and_links_only` (zero file uploads) and `dry_run: true`.
- **Idempotent 50-item batching & non-destructive contractions:** Writes use `Zotero-Write-Token` + `If-Unmodified-Since-Version` against `web_api_url` (never mixing local Desktop versions with Web API writes), honor `Backoff` headers, and contract retired sources by removing collection membership and tagging `zk-ref-open:contracted` rather than deleting items.
- **Partitioned `?since=` cursors:** Stored in `{artifacts_dir}/zotero-mcp/subscriptions.json` partitioned by `"web"` vs. `"local:<Zotero-Server-ID>"`; `sync_collection_delta` paginates full deltas into `staging_dir` and never mutates a sealed SQLCipher DB in place.

## Tool Surface (6 Tools)

Pinned by `tool_surface_pin!` in `kask/mcp-servers/hkask-mcp-zotero/src/hkask_mcp_zotero.rs` with closed `#[serde(deny_unknown_fields)]` schemas and dual-axis P5.4 ontology annotations (`src/ontology.rs`):

| Tool | Purpose |
|---|---|
| `zotero_search` | Search items in a user or group library by query, tag, item type, or collection |
| `zotero_get_item` | Fetch one item plus its child notes, PDF highlights/annotations, and attachments |
| `zotero_export_citations` | Export 1–50 item keys in `csljson`, `bibtex`, `biblatex`, `rdf_bibliontology`, `rdf_dc`, or `bib` |
| `zotero_subscription_manage` | `list`, `upsert`, or `remove` persisted Zotero-to-corpus subscription bindings |
| `zotero_sync_delta` | Paginated `?since=` incremental sync into a corpus staging manifest |
| `zotero_publish_manifest` | D10-validated 1:1 `zk-ref-open` manifest publisher (`dry_run: true` default) |
