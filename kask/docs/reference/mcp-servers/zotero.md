---
title: "Zotero MCP Server (`hkask-mcp-zotero`) — Reference"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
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
- **Input & path containment (`c22792b81a`):** `validate_subscription_id` and `validate_zotero_key` reject traversal/path-injection inputs; `staging_dir` and `bundle_json_path` enforce canonical root containment; `web_api_url` and `local_api_url` are parsed strictly with `url::Url`, refuse embedded userinfo credentials, and require HTTPS or an exact loopback host (`kask/crates/hkask-zotero/src/types.rs:204-238`).
- **Bulkhead, pagination & retry (`c22792b81a`):** `ZoteroConfig.max_concurrency` is enforced via a `tokio::sync::Semaphore` bulkhead; `/children`, `/collections`, and `?since=` sync loops are bounded by `MAX_SYNC_PAGES`; `PATCH` updates preserve existing collection memberships; `429`/`503` responses honor `Retry-After`/`Backoff` headers with bounded transient retries (`MAX_TRANSIENT_RETRIES`, `MAX_RETRY_AFTER_SECS`); `EndpointMode::LocalFirst` applies a 30-second cooldown (`LOCAL_FALLBACK_COOLDOWN`) with `tracing::warn!` on local-API unavailability before falling back to Web API.
- **Dual library targets:** `LibraryTarget::User { user_id }` (`/users/<id>`) and `LibraryTarget::Group { group_id }` (`/groups/<id>`).
- **D10 fail-closed publish safety:** `build_zk_ref_open_manifest` checks every census entry against the 8-class D10 allowlist before publishing; `publish_manifest_batch` defaults to `metadata_and_links_only` (zero file uploads) and `dry_run: true`.
- **Idempotent 50-item batching & non-destructive contractions:** Writes use `Zotero-Write-Token` + `If-Unmodified-Since-Version` against `web_api_url` (never mixing local Desktop versions with Web API writes), honor `Backoff` headers, and contract retired sources by removing collection membership and tagging `zk-ref-open:contracted` rather than deleting items.
- **Partitioned `?since=` cursors & atomic persistence:** `SubscriptionStore` persists atomically (tempfile + rename) to `{data_dir}/mcp/zotero/subscriptions.json` (preserving `last_synced_at` on `Upsert`), with cursors partitioned by `"web"` vs. `"local:<Zotero-Server-ID>"` and a dynamic run-records directory; `sync_collection_delta` paginates full deltas into the configured `staging_dir` and never mutates a sealed SQLCipher DB in place. Subscription bindings are internal machine state (D28), not user-visible artifacts.

## Tool Surface (6 Tools)

Pinned by `tool_surface_pin!` over build-generated `TOOL_NAMES` (`tool_names.gen.rs`) in `kask/mcp-servers/hkask-mcp-zotero/src/hkask_mcp_zotero.rs` with closed `#[serde(deny_unknown_fields)]` schemas, `RateLimited`/`Unavailable` MCP error mapping (`src/server.rs`), and `dual_axis_annotate!` P5.4 ontology annotations (`src/ontology.rs`):

| Tool | Purpose |
|---|---|
| `zotero_search` | Search items in a user or group library by query, tag, item type, or collection |
| `zotero_get_item` | Fetch one item plus its child notes, PDF highlights/annotations, and attachments |
| `zotero_export_citations` | Export 1–50 item keys in `csljson`, `bibtex`, `biblatex`, `rdf_bibliontology`, `rdf_dc`, or `bib` |
| `zotero_subscription_manage` | `list`, `upsert`, or `remove` persisted Zotero-to-corpus subscription bindings |
| `zotero_sync_delta` | Paginated `?since=` incremental sync into a corpus staging manifest |
| `zotero_publish_manifest` | D10-validated 1:1 `zk-ref-open` manifest publisher (`dry_run: true` default) |
