---
title: "Zotero Data Service Integration — Design & Implementation Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-28
version: "1.0.0"
status: "Proposed"
domain: "Research / Corpus Curation / Data Services"
mds_categories: [domain, composition, trust, lifecycle]
---

# Zotero Data Service Integration — Design & Implementation Plan

**This is a design and implementation plan only. Implementation is not yet authorized.**
Nothing in this document claims that `hkask-zotero`, `hkask-mcp-zotero`, or Zotero entries in `DATA_SERVICES` exist in the live tree today. Live HTTP calls against `api.zotero.org`, `localhost:23119/api/`, and Zotero's in-progress `zotero-mcp-stdio` (`zotero/zotero#6111`) have **not been run**.

---

## 1. Executive Summary & Architectural Decision

This plan specifies how to integrate **Zotero** into `zed-kask` as an optional **Data Service** backed by a deep domain crate (`kask/crates/hkask-zotero`), auto-wired MCP tooling, and a clean control-plane handoff to the embedded Ardia browser — while keeping `zk-ref-open`'s source-driven development (SDD) core canonical in Git and `{artifacts_dir}`.

### Core architectural rulings

1. **Keep `zk-ref-open` canonical in Git + `{artifacts_dir}` (never replace with Zotero).**
   - `zk-ref-open` is a hash-pinned, license-gated, read-only SQLCipher vector bundle (`kask/registry/zk-ref-open/bundle.json`, 311,827 passages in `fine.db`), governed by `kask/scripts/audit/zk-ref-license-gate.sh` (fail-closed 8-class D10 allowlist) and `zk-ref-open-sync`.
   - Under `deep-module`'s deletion test (`DM-1`), placing Zotero as `zk-ref-open`'s primary store evaluates to **`DELETE` (`prohibition`)**: it creates a second mutable source of truth outside Git, breaks offline SHA-256 determinism, and cannot replace the D10 allowlist gate.
   - Zotero's clean role for `zk-ref-open` is **downstream publication** (mirroring `zk-ref-open`'s curated bibliography, open links, and D10 tags to a shareable public Zotero Group) and optional **upstream reading/annotation** of external PDFs.

2. **Extract `kask/crates/hkask-zotero` for multi-topic literature curation and shared corpora.**
   - `build-corpus-pipeline` is intentionally a **folder-in → sealed-DB-out** engine (`.agents/skills/build-corpus-pipeline/SKILL.md`). It has no bibliographic metadata store, nested collections, PDF highlight/annotation layer, `?since=` upstream sync, or group-sharing protocol.
   - Under `deep-module`'s deletion test (`DM-1`), `hkask-zotero` evaluates to **`EXTRACT` (`guardrail`)**: hiding Zotero v3 optimistic locking (`If-Unmodified-Since-Version`), `Zotero-Server-ID` local partitioning, `Zotero-Write-Token` idempotency, 50-item batching, `Backoff`/`429` retry, `?since=` delta cursors, and D10-safe manifest projection behind a ≤7-function interface.

3. **Wire credentials and enablement through `Settings > Kask > Data Services` (`DATA_SERVICES`).**
   - Follow `zed-kask`'s native pattern: register Zotero in `kask_bridge::DATA_SERVICES` (`kask/crates/kask_bridge/src/inference_providers.rs`), store the scoped API key in the system keychain via `CredentialsProvider` (`HKASK_ZOTERO_API_KEY`), and let toggling the Zotero Data Service **on** automatically register/enable the Zotero MCP server in `BUILT_IN_MCP_SERVERS` with injected `HKASK_ZOTERO_*` env vars.

4. **Split control plane vs. data plane cleanly with Embedded Ardia.**
   - Zotero's Web API v3 has **no `POST /groups` endpoint**; creating a new Group Library, setting Public Open / Public Closed / Private visibility, managing invites, and minting scoped API keys are web-only actions on `zotero.org`.
   - **Embedded Ardia (human-in-the-panel)** owns those rare web-only control-plane actions (`zotero.org/groups/new`, `zotero.org/settings/keys/new`).
   - **`hkask-zotero` (Web API v3 + Local API v3)** owns all repeatable, batched, idempotent data-plane work (bulk publishing, `?since=` delta sync, citation/annotation retrieval).

5. **Coexist cleanly with Zotero's official `zotero-mcp-stdio` (`zotero/zotero#6111`).**
   - Zotero is building a first-party Rust stdio MCP shim (`github.com/zotero/mcp-stdio`, PR `zotero/zotero#6111`, targeting Zotero 10.1+) exposing 36+ desktop-interactive tools with native undo records, but it is **unmerged**, **desktop-only** (`127.0.0.1:23119/mcp`), and **does not support headless `api.zotero.org` or `HKASK_ZOTERO_API_KEY`**.
   - Do **not** duplicate Zotero's 36 desktop UI tools. Keep `hkask-mcp-zotero` focused on the 5 deep curation/sync/publish operations that work **headlessly today** (and offline via `localhost:23119/api/`), and allow optional side-by-side registration of `zotero-mcp-stdio` once Zotero 10.1+ ships.

---

## 2. Reference Models & Ontological Anchors

- **Authentication:** `cso:authentication` (CSO 3.5; verified via `onto_anchor("authentication")`) — governs scoped API key storage in `hkask-keystore` and least-privilege separation from full browser sessions.
- **Reference model:** `derived:reference_model` (ISO/IEC 7498-1:1994, RM-ODP) — governs `zk-ref-open` provenance and the negative pole against false provenance.
- **Source-driven development:** `kask/docs/research/source-driven-development-reference-models.md` (`DETECT → FETCH → IMPLEMENT → CITE`; Gotel & Finkelstein 1994 on trace-link decay; W3C PROV-DM `dcterms:provenance`).
- **Corpus storage & sealing:** `kask/docs/research/corpus-storage-reference-models.md` (three storage classes, SQLCipher seal invariant §5, `operator_owned` commentary).
- **Bibliographic & collection vocabularies:** `bibo:Document`, `bibo:Collection`, `cito:Citation`, `dcterms:license`, `dcterms:provenance` (aligned with Zotero's `rdf_bibliontology` and `rdf_dc` export formats).
- **Module depth:** `derived:deep_module` (Ousterhout 2018; ≤7 public functions operationalization).
- **Unanchored terms (disclosed, no invented tags):** `bibliography` and `corpus` return `resolution: null` from `onto_anchor`; Zotero data-service integration itself is `unanchored_in_zk_ref_open` and grounded by direct inspection of Zotero's v3 API documentation and `zed-kask` code.

---

## 3. Non-Goals (Explicit Exclusions)

- **Not replacing Git / `{artifacts_dir}` for `zk-ref-open`.** Sealed bundle builds always read SHA-256-pinned flat files and pass `zk-ref-license-gate.sh`.
- **Not building a full OAuth 1.0a login flow inside Zed.** Scoped Web API keys (`zotero.org/settings/keys/new`) stored in `hkask-keystore` are strictly simpler and lower-risk. Revisit OAuth only if/when Zotero ships OAuth 2.1 for remote `zotero.org/mcp`.
- **Not automating Zotero Group creation through DOM scraping.** Group creation is a one-time human click in Embedded Ardia (`zotero.org/groups/new`).
- **Not deploying a self-hosted Zotero `dataserver` stack.** Deferred unless an explicit institutional air-gapped group-sync requirement emerges.
- **Not duplicating Zotero's 36 desktop UI tools** (`zotero_open`, `zotero_select`, `zotero_merge_items`, etc.) — leave interactive desktop control to Zotero's official `zotero-mcp-stdio`.

---

## 4. Component Architecture

```mermaid
flowchart TD
    UI[Settings > Kask > Data Services] -->|D9b keychain| KEY[hkask-keystore: HKASK_ZOTERO_API_KEY]
    UI -->|toggle ON + kask.zotero settings| CAT[kask_bridge: BUILT_IN_MCP_SERVERS]
    KEY -->|injected env| MCP[hkask-mcp-zotero]
    CAT -->|auto-spawns| MCP
    CRATE[kask/crates/hkask-zotero] -->|5 deep ops| MCP
    MCP -->|Local API v3: localhost:23119/api/| DESK[Zotero Desktop: PDFs, highlights, saved searches]
    MCP -->|Web API v3: api.zotero.org| CLOUD[Public & Private Zotero Groups]
    MCP -->|materialized folder + manifest| CORP[hkask-mcp-corpus / build-corpus-pipeline]
    MCP -->|CSL / BIBO / annotations| CUR[Curator & Research / Writing Skills]
    ARDIA[Embedded Ardia Browser Panel] -.->|one-time web-only admin| ADMIN[zotero.org/groups/new & settings/keys/new]
```

### 4.1 Core Domain Crate: `kask/crates/hkask-zotero`

Designed to pass `deep-module`'s `DM-2` gate (**5 public functions ≤ 7**, **1 `ZoteroConfig`**, **1 `ZoteroError`**, no single-implementor trait):

- **Core operation:** *Sync and project Zotero libraries/groups (local or cloud) into grounded citations, annotations, and flat corpus manifests.*
- **Transport:** One concrete HTTP v3 client parameterized by endpoint (`Endpoint::Local { base_url: "http://localhost:23119/api/" }` vs. `Endpoint::Web { base_url: "https://api.zotero.org" }`), sending `Zotero-API-Version: 3`, handling:
  - `Zotero-Server-ID` caching and `412`/`428` invalidation (Zotero 10+ local API),
  - `If-Modified-Since-Version` / `304 Not Modified` and `?since=<version>` incremental polling,
  - `If-Unmodified-Since-Version` and `Zotero-Write-Token` (32-char idempotency token) on writes,
  - 50-item/collection batching with per-index `successful`/`unchanged`/`failed` parsing,
  - `Backoff` header honoring and exponential backoff on `429 Too Many Requests` / `503` (max ≤4 concurrent Web API requests).

**Public interface (5 functions):**

| Function | Purpose | Local API | Web API v3 |
|---|---|---|---|
| `search_items` | Query items by `q`, `qmode`, `tag`, `itemType`, `collection_key`, or local `search_key` | Yes (incl. saved searches) | Yes (unauth for public groups) |
| `get_item_with_annotations` | Fetch item metadata, child notes, PDF highlights/annotations, and local `file://` attachment path (`file/view/url`) when available | Yes | Yes (metadata/notes/annotations; cloud files if authorized) |
| `sync_collection_delta` | Fetch changes since `last_synced_version` for a bound `ZoteroSubscription`, materialize open/authorized sources into a staging dir, and return a deterministic delta manifest for `build-corpus-pipeline` | Yes | Yes |
| `export_citations` | Export items in `csljson`, `bibtex`, `biblatex`, `rdf_bibliontology`, `rdf_dc`, or formatted CSL `bib` (`style`, `locale`) | Yes | Yes |
| `publish_manifest_batch` | Idempotently create collections and upsert items/tags/notes (batches of 50) into an existing target library/group from a `zk-ref-open` or corpus manifest | Yes (Zotero 10+ local auth) | Yes (scoped write key) |

**Unified config & error:**
- `ZoteroConfig` (validated at construction): endpoint preference (`LocalFirst`, `WebOnly`, `LocalOnly`), optional `user_id`, optional `api_key` (never logged/printed), `max_concurrency` (capped at 4 for Web API), `timeout_secs`.
- `ZoteroError`: `Unauthorized`, `Forbidden { local_api_disabled: bool }`, `NotFound`, `VersionConflict { current_version: Option<u64> }`, `ServerIdMismatch`, `RateLimited { retry_after_secs: u64 }`, `LicenseGateRejected { violations: Vec<String> }`, `GroupCreationUnsupported`, `Transport(String)`.

### 4.2 Multi-Corpus Subscription Binding (Closing the `grill-me` Isolation Gap)

To prevent cross-topic pollution and embedding-model drift when curating multiple bodies of literature, each Zotero-backed corpus is bound by an explicit, persisted **`ZoteroSubscription`** record (stored under `{artifacts_dir}/zotero-mcp/subscriptions.json`):

```json
{
  "subscription_id": "dist-sys-2026",
  "library": { "kind": "group", "id": "5432109" },
  "collection_key": "9KH9TNSJ",
  "endpoint_mode": "web_public",
  "server_id": null,
  "last_synced_version": 412,
  "corpus_binding": {
    "entity_ref_prefix": "corpus:dist-sys:",
    "db_path": "<artifacts_dir>/corpus-mcp/dist-sys/fine.db",
    "staging_dir": "<artifacts_dir>/zotero-mcp/staging/dist-sys-2026/"
  },
  "file_policy": "metadata_and_open_links_only"
}
```

Invariants:
- **1-to-1 isolation:** Each subscription targets exactly one `(entity_ref_prefix, db_path, staging_dir)`.
- **Partitioned version cursors:** Local API versions are partitioned by `Zotero-Server-ID` and never compared against Web API versions.
- **Immutability of sealed bundles:** `sync_collection_delta` writes only to `staging_dir` and emits a delta plan; it never mutates a sealed `.db` in place (`corpus-storage-reference-models.md` §5).

### 4.3 D10 Licensing & Copyright Safety Gate

Zotero's **Public Open** groups forbid file attachments at Zotero's server boundary (`zotero.org/support/groups`), while **Public Closed** and **Private** groups allow files. To prevent accidental redistribution of publisher-rights PDFs:
- `publish_manifest_batch` defaults to **`metadata_and_links_only`** (bibliographic fields, DOIs/open URLs, D10 license tags such as `d10:cc_open`, `d10:operator_owned`, and `run_id` provenance notes — zero file uploads).
- Uploading any file attachment requires an explicit opt-in flag **and** a verified passing receipt from `kask/scripts/audit/zk-ref-license-gate.sh` (or an explicit `private_personal_library` confirmation when writing to the user's own non-shared library).

### 4.4 Core Kask Settings, `DATA_SERVICES`, and MCP Auto-Wiring

Verified touchpoints in `zed-kask`:

1. **`kask/crates/kask_bridge/src/inference_providers.rs`**
   - Add `DataServiceDescriptor` entry to `DATA_SERVICES`:
     - `env_var: "HKASK_ZOTERO_API_KEY"`
     - `credential_key: "zotero"`
     - `label: "Zotero (bibliographic library & shared group corpora)"`
     - `dashboard_url: "https://www.zotero.org/settings/keys/new"`
     - `shows_in_ui: true`
   - Update governance test `data_services_are_the_live_set` (`inference_providers.rs:630+`).
2. **`crates/settings_content/src/settings_content.rs`** (and `kask_bridge` settings struct)
   - Add `pub zotero: Option<KaskZoteroSettingsContent>` under `KaskSettingsContent`:
     - `enabled: bool` (default `false`)
     - `user_id: Option<String>` (numeric Zotero user ID, non-secret)
     - `default_group_id: Option<String>` (optional default publish/browse group)
     - `endpoint_mode: "local_first" | "web_only" | "local_only"` (default `"local_first"`)
     - `local_api_url: Option<String>` (default `"http://localhost:23119/api/"`)
3. **`crates/settings_ui/src/pages/kask_page/data_services.rs` & `crates/settings_ui/src/pages/kask_page.rs`**
   - `data_services.rs` renders the Zotero keychain row automatically from `kask_bridge::DATA_SERVICES`.
   - Add the Zotero enable toggle + non-secret fields (`user_id`, `default_group_id`, `endpoint_mode`) in the Data Services UI (or linked sub-section) and update `data_services_search_aliases_are_the_live_set` (`kask_page.rs:854+`).
   - Clicking `dashboard_url` (`https://www.zotero.org/settings/keys/new`) opens in Embedded Ardia (or system browser) so the user can mint a scoped key in seconds.
4. **`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`, `env.rs`, `tests.rs`**
   - Add `BuiltinMcpServer` entry `"zotero"` (`binary: "hkask-mcp-zotero"`):
     - `credentials: &["HKASK_ZOTERO_API_KEY"]`
     - `config_env: &["HKASK_DATA_DIR", "HKASK_ARTIFACTS_DIR", "HKASK_ZOTERO_ENABLED", "HKASK_ZOTERO_USER_ID", "HKASK_ZOTERO_DEFAULT_GROUP_ID", "HKASK_ZOTERO_ENDPOINT_MODE", "HKASK_ZOTERO_LOCAL_API_URL"]`
   - Gate auto-enablement on `kask.zotero.enabled == true` so turning the Data Service toggle on automatically starts/registers `hkask-mcp-zotero` in `ContextServerStore`, and turning it off unloads it cleanly.

### 4.5 Thin MCP Server: `kask/mcp-servers/hkask-mcp-zotero`

Exposes 6 narrow tools mapping 1-to-1 onto `hkask-zotero` + subscription management:
1. `zotero_search` → `search_items`
2. `zotero_get_item` → `get_item_with_annotations`
3. `zotero_export_citations` → `export_citations`
4. `zotero_subscription_manage` → list/create/remove `ZoteroSubscription` bindings
5. `zotero_sync_delta` → `sync_collection_delta` (stages delta files/manifest for `build-corpus-pipeline`)
6. `zotero_publish_manifest` → `publish_manifest_batch` (with `dry_run: bool` default `true` and D10 gate enforcement)

---

## 5. Phased Implementation Plan

### Phase 0 — Operator Setup (Web-Only Control Plane via Embedded Ardia)
- **Actions:**
  1. Open `https://www.zotero.org/groups/new` in Embedded Ardia and create the target group (e.g., `zk-ref-open`, **Public Open** for metadata+links with zero storage quota, or **Public Closed** if open-licensed PDFs will be attached).
  2. Open `https://www.zotero.org/settings/keys/new` and mint a **scoped API key** restricted to that group (plus optional read-only personal library access).
  3. Record numeric `user_id` and `group_id`.
- **Exit criterion:** Group exists on `zotero.org` and scoped key is ready for keychain entry.

### Phase 1 — `kask/crates/hkask-zotero` (Core Domain Crate, Offline-Tested)
- **Deliverables:**
  - New workspace crate `kask/crates/hkask-zotero` implementing the 5 public functions, `ZoteroConfig`, `ZoteroError`, `ZoteroSubscription`, and manifest mappers (`ACQUISITIONS.tsv` + `license-map-zkref-open.tsv` + `census-zkref-open-sha256*.txt` → Zotero collections/items).
  - Unit & wiremock integration tests covering: Local vs. Web endpoint switching, `Zotero-Server-ID` `412`/`428` handling, `?since=` delta cursors, 50-item batching, `Zotero-Write-Token` idempotency, `Backoff`/`429` retry, and fail-closed D10 rejection of disallowed file uploads.
- **Verification:** `cargo test -p hkask-zotero` + `cargo clippy -p hkask-zotero --all-targets`.

### Phase 2 — Core Settings, `DATA_SERVICES`, and `hkask-mcp-zotero` Auto-Wiring
- **Deliverables:**
  - `DATA_SERVICES` descriptor + `KaskZoteroSettingsContent` + Settings UI toggle/fields.
  - `kask/mcp-servers/hkask-mcp-zotero` binary wired into `BUILT_IN_MCP_SERVERS` (`catalog.rs`) and env filtering (`env.rs`), auto-enabled when `kask.zotero.enabled == true`.
  - Update governance tests (`data_services_are_the_live_set`, `data_services_search_aliases_are_the_live_set`, MCP credential allowlist tests).
- **Verification:**
  - `cargo test -p kask_bridge -p settings_ui -p hkask-mcp-zotero`
  - Manual toggle check: enable Zotero in Settings → Kask → Data Services, verify `hkask-mcp-zotero` starts with `HKASK_ZOTERO_API_KEY` injected and unloads cleanly when toggled off.

### Phase 3 — `zk-ref-open` Downstream Publisher & Dry-Run Verification
- **Deliverables:**
  - Add an optional post-seal publish step to `.agents/skills/zk-ref-open-sync/SKILL.md` calling `zotero_publish_manifest` (`dry_run: true` first, operator-approved live batch push second) to sync `zk-ref-open`'s collections, citations, open links, D10 tags, and `run_id` notes into the public `zk-ref-open` Zotero Group.
- **Verification:**
  - Dry-run manifest count matches `census-zkref-open-sha256*.txt` exactly; zero file attachments in `metadata_and_links_only` mode; live read-back via unauthenticated `GET https://api.zotero.org/groups/<group_id>/items?v=3`.

### Phase 4 — Multi-Topic Literature Curation (`?since=` Sync → `build-corpus-pipeline`)
- **Deliverables:**
  - Document the Zotero-to-corpus handoff in `.agents/skills/build-corpus-pipeline/SKILL.md` (subscribe to a public or private Zotero group/collection → `zotero_sync_delta` stages files/DOIs → `build-corpus-pipeline` converts, chunks, embeds, and seals under the bound `(entity_ref_prefix, db_path)`).
  - End-to-end test on 1 public Zotero group ("corpus recipe") and 1 local Zotero collection with PDF annotations.
- **Verification:**
  - Second `zotero_sync_delta` call returns `304 Not Modified` / 0 delta items; adding 1 item to the collection stages only that 1 item; cross-corpus isolation verified across two distinct `db_path` bindings.

### Phase 5 (Deferred / Optional) — Coexistence with Official `zotero-mcp-stdio`
- **Trigger:** `zotero/zotero#6111` merges and ships in Zotero 10.1+.
- **Deliverables:** Optional detection of Zotero's installed `zotero-mcp-stdio` binary in Settings → Kask → Data Services for users who also want desktop-interactive UI tools (`zotero_open`, `zotero_get_context`), without replacing `hkask-mcp-zotero`'s headless Web API v3 / corpus-sync workflows.

---

## 6. Risk Register & Falsifiers

| Risk | Mitigation | Falsifier / Early-Warning Signal |
|---|---|---|
| **Dual source of truth for `zk-ref-open`** | One-way publish (`Git/census → Zotero Group`); Zotero is never read back as `zk-ref-open`'s authority. | Any edit to `zk-ref-open` originates in Zotero without a Git commit + `zk-ref-license-gate.sh` pass. |
| **Copyright / D10 violation on shared group** | Default `metadata_and_links_only`; file uploads hard-gated on `zk-ref-license-gate.sh` receipt. | Any non-allowlisted PDF uploaded to a group library. |
| **Web API rate limiting (`429` / `Backoff`)** | Cap concurrency at ≤4, honor `Backoff`/`Retry-After`, batch writes in 50s, use `If-Modified-Since-Version`. | Sustained `429` responses during a 534-item `zk-ref-open` sync (~11 batch requests). |
| **Local vs. Web version collision** | Partition cursors by `Zotero-Server-ID` vs. `web`; discard cached local versions on `412`. | Delta sync misses or duplicates items after switching machines/profiles. |
| **Over-engineering / unused surface (H5)** | Ship Phases 1–3 with ≤6 MCP tools; measure real usage on 1 public group + 2 research tasks before expanding. | Fewer than 2 real workflows use Zotero sync/annotations within 30 days → pause expansion. |

---

## 7. Open Operator Decisions Before Authorization

1. **`zk-ref-open` Zotero Group type:** **Public Open** (metadata + open links + D10 tags, zero storage quota, zero copyright exposure) vs. **Public Closed** (also hosts open-licensed PDFs against your Zotero storage quota)? *Recommendation: Public Open.*
2. **Initial MCP server placement:** Dedicated **`hkask-mcp-zotero`** child server (clean toggle lifecycle in `BUILT_IN_MCP_SERVERS`, isolates Zotero deps from `research`) vs. starting with read-only tools inside `hkask-mcp-research`? *Recommendation: Dedicated `hkask-mcp-zotero` since write/publish and stateful `?since=` subscriptions are in scope.*
3. **Phase 1 target:** Build both **Local API + Web API v3** together in `hkask-zotero` (same v3 wire format, parameterized by base URL) so both offline desktop reading and headless group publishing work from day one? *Recommendation: Yes — minimal extra code because both speak v3.*
