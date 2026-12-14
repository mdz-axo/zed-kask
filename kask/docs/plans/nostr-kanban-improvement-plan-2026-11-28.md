---
title: "Nostr Kanban (NIP-100) Phase 1 & Phase 2 Improvement Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-09
version: "0.2.1"
status: "Active"
domain: "Nostr / Kata-Kanban integration"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr Kanban (NIP-100) Phase 1 & Phase 2 Improvement Plan

> **Lifecycle status note (IS vs. OUGHT):** **Phase 1 Implemented** (commits `3180947`, `ac7f932`, `771c514`, `4d76b20`, `51147e4`, `980e172`, `a218ec5`, 2026-11-28; rebuilt & live-verified on PIDs `67654`/`67833`/`67860`). **Phase 2** remains **OUGHT — deferred** until Phase 1 settles in live use.

**Scope.** Review and plan the opt-in Nostr Kanban capability for `zed-kask` using the `refactor-architecture` methodology (`ra-explore` → `ra-deepen` → `ra-audit` → `ra-strangle` preview), anchored on `derived:kanban` (Ohno, 1988; Anderson, 2010 — operator ruling 2026-10-14) and Kanbanstr's de-facto community spec **`NIP-100`** (`kind: 30301` Board, `kind: 30302` Card) composed with **NIP-22** (`kind: 1111` Comments) and **NIP-34** (`kind: 1621`/`1617` Tracker Cards):
- **Phase 1 (`Strong` recommendation):** Pure, zero-network NIP-100 codec & leak gate (`kask/crates/hkask-kanban-nostr`), editor-gated signing (`hkask-nostr-signer` + `kask_bridge`), relay transport via `hkask-mcp-nostr-client`, local relay admission/replacement pins (`hkask-mcp-nostr-relay`), and opt-in per-board visibility/export/import on `hkask-kata-kanban` + `kanban_panel`.
- **Phase 2 (`Speculative` — defer until Phase 1 & Git-on-Nostr Stage 1 settle):** Bidirectional multi-author sync with a local governance firewall, multiplexed single-`REQ` live watcher (honoring strfry's 20-subscription cap), and NIP-34 ↔ NIP-100 tracker cards.

---

## 1. Standing Co-Research & Values Tests

- **Co-Research Bench Test** (`kask/docs/architecture/core/co-research-environment.md`): *Does this deepen the human's seat at the bench, or automate the human out of it?*
  - **Phase 1 (Pass):** Deepens the PI's seat by enabling intentional, per-board publication of public research/engineering boards (e.g., an Open Questions or public roadmap board) and on-demand import of external NIP-100 boards, while keeping private boards, `Algedonic review`, and canonical goals strictly local.
  - **Phase 2 (Conditional):** Multi-author sync passes **only** with a hard local-governance firewall ensuring remote `30302` events can never satisfy `done_requires_verification` or overwrite `reserved: true` operator tasks.
- **Values Discernment Test** (`kask/docs/architecture/core/magnifica-humanitas.md`): *Does this make human life more human?*
  - Yes for explicit, operator-approved public sharing (V1 dignity, V3 accountability, V4 subsidiarity, V7 the positive limit of private-by-default). Streaming ephemeral internal agent chatter onto permanent public relays would fail this test and is prohibited.

---

## 2. Ground-Truth Baseline (IS)

### 2.1 External Protocol Landscape
- **No merged official Kanban NIP** exists in `nostr-protocol/nips` (PRs numbered `NIP-100` there cover unrelated topics).
- **De-facto community spec:** Kanbanstr's **`NIP-100` (`draft`, `optional`)** (`github.com/vivganes/kanbanstr/blob/main/NIP-100.md`), implemented by Kanbanstr, `nostr-bbs-core::kanban` (Rust), `DreamLab-AI/nostr-rust-forum` (relay-enforced approval columns), and `arbadacarbaYK/gittr`:
  - **`kind: 30301` (Addressable Kanban Board):** `d`, `title`, `description`, `alt` (NIP-31), `["col", "<col-id>", "<name>", "<order>"]`, `p` tags for maintainers. Only the creator edits the board; maintainers add/edit cards.
  - **`kind: 30302` (Addressable Kanban Card):** `d`, `title`, `description`, `alt`, `s` (column/status), `rank` (ordering), `u` (URL attachments), `p` (assignees), `["a", "30301:<creator-hex>:<board-d>", "<relay>"]`.
  - **Tracker cards (`kind: 30302` with `k` + `e`/`a`):** Track another Nostr event (e.g., NIP-34 issue `kind: 1621` or patch `kind: 1617`) and inherit its `s` status.
  - **Card links:** `["i", "kanban:<creator>:<board-d>:<card-d>", "<forward-label>", "<reverse-label>"]`.
  - **Comments:** Standard composition via **NIP-22 (`kind: 1111`)** targeting the `30302` card's `A`/`a` coordinate.
- **Operational lessons from live Nostr listening (2026-11-28):**
  - Operators explicitly warn against streaming ephemeral local workflow state to public relays (event `66811e35…`).
  - `relay.primal.net` (strfry) caps WebSocket connections at 20 subscriptions and silently refuses new `REQ`s via an un-keyed `NOTICE` even while `OK: true` accepts events (Nostr Compass #50 / Amber PR #649) — any future live watcher must multiplex into one shared `REQ` per relay.

### 2.2 Frozen Crate Inventory (`ra-explore` Step 1)

Enumerated from root `Cargo.toml` workspace members:

#### In-Scope Crates (8)
| Package Name | Path | Verified Live Role (IS) |
| --- | --- | --- |
| `hkask-kata-kanban` | `kask/crates/hkask-kata-kanban` | Domain types (`Board` at `kask/crates/hkask-kata-kanban/src/kanban/types/board.rs:12-30`, `Task` & `Comment` at `kask/crates/hkask-kata-kanban/src/kanban/types/task.rs:9-110`), SQLCipher service, Mermaid export/import (`kask/crates/hkask-kata-kanban/src/kanban/mermaid.rs:1-41`). |
| `hkask-mcp-kata-kanban` | `kask/mcp-servers/hkask-mcp-kata-kanban` | Local SQLCipher MCP server (`Cargo.toml:8-26`). Zero network/WebSocket deps; never links `hkask-nostr-signer`. |
| `hkask-mcp-nostr-client` | `kask/mcp-servers/hkask-mcp-nostr-client` | Relay I/O (`relays.rs`, `read.rs`), NIP-19 (`identifiers.rs`), NIP-22 `kind: 1111` threads (`thread.rs`), `host/sign_nostr_note` consumer. Never links `hkask-nostr-signer`. |
| `hkask-mcp-nostr-relay` | `kask/mcp-servers/hkask-mcp-nostr-relay` | Loopback LMDB relay (`src/admission.rs:25-30` rejects only DM kinds `[4, 13, 14, 1059]`; admits allowlisted authors). |
| `hkask-nostr-core` | `kask/crates/hkask-nostr-core` | Public Nostr primitives (NIP-01 event IDs, BIP-340 verification, NIP-19). Holds no keys. |
| `hkask-nostr-signer` | `kask/crates/hkask-nostr-signer` | **Editor-process-only** NIP-49 decryption + BIP-340 signing (`src/sign.rs:13-91` closed kind constants, including NIP-34 repository, contribution, status, and Git-service-list kinds). |
| `kask_bridge` | `kask/crates/kask_bridge` | Editor IPC dispatch (`src/inference_ipc_server.rs:1019-1095`, `1516-1527`) and signing admission/approval (`src/nostr_signing.rs:35-345`). |
| `hkask-ipc-wire` | `kask/crates/hkask-ipc-wire` | Shared wire enums (`InferenceMethod`, `InferenceParams`). |

#### Supporting Crates (6)
| Package Name | Path | Relevance |
| --- | --- | --- |
| `hkask-git-nostr` | `kask/crates/hkask-git-nostr` | **Sibling precedent:** pure, zero-network NIP-34 codec + Private-vs-Public leak gate (`Cargo.toml:6-16`). |
| `kanban_panel` | `crates/kanban_panel` | GPUI Kanban panel (`board_picker.rs`, `fetch.rs`, `task_actions.rs`). |
| `hkask-kanban-widget` | `crates/hkask-kanban-widget` | Inline chat Kanban widget. |
| `nostr_panel` | `crates/nostr_panel` | GPUI Nostr viewer/composer/relay panel. |
| `settings_content` | `crates/settings_content` | `kask.nostr` public settings schema (`kask.nostr.git` precedent). |
| `settings_ui` | `crates/settings_ui` | Settings → Kask → Nostr UI (`src/pages/kask_page/nostr.rs`). |

---

## 3. Architectural Friction, Deletion Test & Candidates (`ra-explore`)

### 3.1 Observed Friction Points
1. **F1 — Per-Kind Signing IPC Proliferation (`high`, Signal 1 & 2):** `kask/crates/kask_bridge/src/inference_ipc_server.rs:1019-1095` already dispatches **13** separate `InferenceMethod::SignNostr*` variants, each with its own `InferenceParams` field and `admit_*` wrapper in `nostr_signing.rs`. Adding NIP-34 (6 kinds) and NIP-100 (`30301`/`30302`) repeats the same 4-file boilerplate.
2. **F2 — Network & Custody Bleed Risk into `hkask-mcp-kata-kanban` (`high`, Signal 4 & 6):** `hkask-mcp-kata-kanban/Cargo.toml:8-26` has zero WebSocket/TLS dependencies and no signing grant. Embedding relay I/O directly inside it would duplicate `hkask-mcp-nostr-client`'s relay/SSRF/outbox stack and widen the network surface onto the server holding canonical goals and `Algedonic review`.
3. **F3 — Domain Impedance Mismatch & Governance Boundary (`high`, Signal 4):** `Board` (`owner: WebID`, `done_requires_verification`, `ColumnDef::wip_limit`, closed `TaskStatus`) and `Task` (`criteria`, `advances`, `verification`, `kata_state`, `reserved`, local-path `deliverables`) carry invariants NIP-100 does not model. Local paths in `Task.deliverables` would leak host paths if serialized naively to `u` tags.
4. **F4 — Serialization Seam Coupling (`medium`, Signal 3 & 5):** Placing NIP-100 cryptographic verification inside `hkask-kata-kanban` (beside `kask/crates/hkask-kata-kanban/src/kanban/mermaid.rs:1-41`) would pull `hkask-nostr-core` into the local Kanban domain crate even when Nostr is disabled.

### 3.2 Deletion Test Results
| Suspected / Proposed Module | Deletion Test Result | Verdict |
| --- | --- | --- |
| **`hkask-kanban-nostr`** (pure codec + leak gate, sibling of `hkask-git-nostr`) | Deleting it forces NIP-100 tag encoding, BIP-340 verification, `WebID`/pubkey mapping, and `Algedonic review` / local-path leak guards to reappear across 4 callers (`hkask-mcp-kata-kanban`, `hkask-mcp-nostr-client`, `kask_bridge`, `kanban_panel`). | **`earns-keep`** |
| **Per-kind `SignNostrKanban*` IPC methods** | Deleting dedicated wire methods in favor of a single typed `NostrSignPayload` enum eliminates 4-file boilerplate per kind while keeping `hkask-nostr-signer`'s closed kind allowlist intact. | **`pass-through`** |
| **Embedded relay client inside `hkask-mcp-kata-kanban`** | Deleting it and routing relay I/O through `hkask-mcp-nostr-client` eliminates duplicate WebSocket/SSRF/outbox code entirely. | **`pass-through`** |
| **Phase 2 live multi-author sync engine** | Deleting it in Phase 1 removes distributed conflict-resolution complexity with zero impact on solo publish + remote read-only import. | **`pass-through` (Phase 1)**; `earns-keep` only if multi-author collaboration is explicitly required |

### 3.3 Ranked Deepening Candidates
| Rank | Candidate | Recommendation | ADR Conflict |
| --- | --- | --- | --- |
| **1 (Top)** | **Phase 1:** `hkask-kanban-nostr` pure codec/leak gate + editor signing + `hkask-mcp-nostr-client` transport + opt-in local board metadata (`4` vertical slices) | **`Strong`** | None (aligns with editor-only custody, private-by-default, and `hkask-git-nostr` precedent) |
| **2** | Consolidate `kask_bridge` / `hkask-ipc-wire` `SignNostr*` dispatch into one typed payload enum (preserving `host/sign_nostr_note` and operator approval) | **`Worth exploring`** | None |
| **3** | **Phase 2:** Multi-author sync + local governance firewall + multiplexed single-`REQ` watcher + NIP-34 tracker cards | **`Speculative` (defer)** | Touches `done_requires_verification` & `reserved` — requires explicit firewall ADR |

---

## 4. Multi-Perspective Assessment & Duplication Audit (`ra-audit`)

### 4.1 Perspective A — Security, Custody & Privacy (P1, P2, P4)
- **Custody invariant:** Neither `hkask-mcp-kata-kanban` nor `hkask-mcp-nostr-client` may ever link `hkask-nostr-signer` (pinned via `cargo tree` negative checks).
- **Hard Local-Only Leak Gate (enforced in `hkask-kanban-nostr`):**
  1. Refuse any board with `visibility == Local` (default for all existing and new boards).
  2. Refuse `"Algedonic review"` and any board with `done_requires_verification == true` by default.
  3. Strip canonical goal citations (`Task::advances`) and `kanban_goal_*` records; never serialize them.
  4. Strip non-`https://` entries from `Task::deliverables` before emitting NIP-100 `u` tags (prevents local `/home/...` path disclosure).
  5. Refuse `Task::reserved == true` cards unless explicitly opted in; honor whole-server Nostr refusal on privacy-marked threads.
- **Untrusted remote content:** All fetched `30301`/`30302`/`1111` fields carry the mandatory `content_trust` untrusted-data boundary (prompt-injection defense).
- **Phase 2 governance firewall:** Verify BIP-340 signatures, filter authors to `{board_creator} ∪ board_maintainers`, and demote any remote `s: Done` move on a verification-gated board into `Review` (`awaiting_local_verification`).

### 4.2 Perspective B — Domain & Ontology Mapping (`Board`/`Task`/`Comment` ↔ NIP-100/NIP-22/NIP-34)
| `hkask-kata-kanban` Field | NIP-100 / Nostr Wire Form | Interop Behavior |
| --- | --- | --- |
| `Board.id` / `name` | `kind: 30301`, `["d", "<id>"]`, `["title", "<name>"]` | Native NIP-100 |
| `Board.columns[i]` | `["col", "<col_id>", "<name>", "<pos>"]` + additive `["kask:col_wip", "<col_id>", "<n>"]` & `["kask:col_status", "<col_id>", "<wire>"]` | Kanbanstr reads columns; `zed-kask` round-trips WIP & status |
| `Task.id` / `board_id` | `kind: 30302`, `["d", "<task_id>"]`, `["a", "30301:<creator_hex>:<board_d>", "<relay>"]` | Native NIP-100 |
| `Task.title` / `description` / `status` | `["title", ...]`, `["description", ...]`, `["s", "<col_name>"]`, `["kask:status", "<wire>"]` | Native NIP-100 |
| `Task.deliverables` / `labels` / `assignee` | `["u", "<https_url>"]` (HTTPS-only), `["t", "<label>"]`, `["p", "<hex_pubkey>"]` (if mapped) | Native NIP-100 (local paths & `WebID` stripped) |
| `Task.criteria` / `kata_state` | Readable Markdown sections (`## Acceptance Criteria`, `## Improvement Kata`) in `content` + optional `kask:kata` tag | Human-readable in any client; lossless in `zed-kask` |
| `Comment` | **NIP-22 `kind: 1111`** targeting `["A", "30302:<pubkey>:<card_d>"]`, `["K", "30302"]`, `["P", "<pubkey>"]` | Native NIP-22 (`nostr_thread` / `nostr_publish_reply` already support it) |
| **Phase 2:** NIP-34 Issue/PR | `kind: 30302` tracker card: `["k", "1621"]` (or `"1617"`), `["e", "<event_id>", "<relay>"]` | Native NIP-100 tracker card |

### 4.3 Perspective C — Duplication Classification, RDF Triples & Architecture Diagram

| Operation | Surfaces / Siblings | Classification | Deletion Test | Action |
| --- | --- | --- | --- | --- |
| NIP-34 vs NIP-100 codec & leak gate | `hkask-git-nostr` vs `hkask-kanban-nostr` | **Surface-only (domain-distinct)** | Distinct specs (`30617` vs `30301`), share `hkask-nostr-core` | Create sibling `hkask-kanban-nostr` crate |
| Per-kind Nostr signing IPC | `hkask-ipc-wire`, `inference_ipc_server.rs`, `nostr_signing.rs` | **Divergent / Pass-through (13+ siblings)** | Boilerplate vanishes under one typed payload enum | Candidate 2 (optional cleanup) or 2 minimal arms for Phase 1 |
| Board export/import | `hkask-kata-kanban/src/kanban/mermaid.rs` vs `hkask-kanban-nostr` | **Divergent** | Keep separate to avoid pulling crypto into `hkask-kata-kanban` | Keep `mermaid.rs` untouched |
| Relay WebSocket I/O & SSRF policy | `hkask-mcp-nostr-client` vs (avoided in `hkask-mcp-kata-kanban`) | **Identical (if duplicated)** | Eliminated by keeping relay I/O solely in `hkask-mcp-nostr-client` | Route all relay I/O via `hkask-mcp-nostr-client` |
| Local relay kind admission | `hkask-mcp-nostr-relay/src/admission.rs` | **Identical** | Already admits non-DM kinds for allowlisted authors | Add `30301`/`30302` pin tests only |

```turtle
<kask/crates/hkask-kata-kanban/src/kanban/types/board.rs> :defines :Board ;
    :enforces :done_requires_verification .
<kask/crates/hkask-kata-kanban/src/kanban/types/task.rs> :defines :Task, :Comment ;
    :enforces :reserved, :kata_state, :criteria, :deliverables .
<kask/crates/hkask-git-nostr/Cargo.toml> :precedentFor :hkask_kanban_nostr ;
    :dependsOn <kask/crates/hkask-nostr-core/Cargo.toml> ;
    :excludes <kask/crates/hkask-nostr-signer/Cargo.toml> .
<kask/crates/kask_bridge/src/inference_ipc_server.rs> :dispatches :SignNostrNote ;
    :exhibits :PerKindIpcProliferation .
<kask/mcp-servers/hkask-mcp-nostr-relay/src/admission.rs> :admits :NonDmKindsForAllowlistedAuthors ;
    :rejects :DmKinds_4_13_14_1059 .
```

```mermaid
flowchart TD
    UI[kanban_panel / settings_ui]
    KMCP[hkask-mcp-kata-kanban\nLocal SQLCipher Only\nNo Network, No Signer]
    NMCP[hkask-mcp-nostr-client\nRelays, NIP-19, NIP-22\nNo Signer]
    NREL[hkask-mcp-nostr-relay\nLoopback LMDB\nAdmits 30301 / 30302]
    KDOM[hkask-kata-kanban\nBoard, Task, Kata, Mermaid]
    KNOS[hkask-kanban-nostr\nPure NIP-100 Codec +\nPrivacy/Path Leak Gate]
    CORE[hkask-nostr-core\nNIP-01 ID, BIP-340 Verify, NIP-19]
    BRDG[kask_bridge\nIPC + Operator Approval Prompt]
    SIGN[hkask-nostr-signer\nEditor Process Only]

    UI --> KMCP
    UI --> NMCP
    KMCP --> KDOM
    KMCP -. optional export/import .-> KNOS
    NMCP --> KNOS
    NMCP --> CORE
    NMCP --> NREL
    NMCP -->|host/sign_nostr_note IPC| BRDG
    KNOS --> CORE
    KNOS --> KDOM
    BRDG --> SIGN
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-PLAN-NIP100-001
verified_date: 2026-12-09
verified_against: kask/crates/hkask-kanban-nostr/Cargo.toml; kask/mcp-servers/hkask-mcp-kata-kanban/src/hkask_mcp_kata_kanban.rs; kask/mcp-servers/hkask-mcp-nostr-client/src/hkask_mcp_nostr_client.rs
status: VERIFIED
-->

### 4.4 Five-Force Constraint Classification → Magna Carta Mapping
| Force | Rule | Magna Carta |
| --- | --- | --- |
| **Prohibition** | No MCP server may link `hkask-nostr-signer` or hold secret keys. | **P4** (Clear Boundaries) |
| **Prohibition** | Never publish local-default boards, `Algedonic review`, canonical goals, local-path deliverables, or privacy-marked thread content to public relays. | **P1** (User Sovereignty), **P2** (Affirmative Consent) |
| **Prohibition** | Remote Nostr card events must never bypass `done_requires_verification` or overwrite `reserved: true` operator tasks. | **P1**, **P4** |
| **Guardrail** | Keep `hkask-mcp-kata-kanban` free of WebSocket/relay networking; route all relay traffic through `hkask-mcp-nostr-client` / `hkask-mcp-nostr-relay`. | **P4**, **P0** (Least Action) |
| **Guideline** | Mirror `hkask-git-nostr` as a pure-codec crate and compose NIP-100 (`30301`/`30302`) + NIP-22 (`1111`) with additive `kask:*` tags. | **P3** (Generative Space) |
| **Evidence** | Live Nostr audit (`66811e35…`), Amber PR #649 (strfry 20-sub cap), Kanbanstr `NIP-100.md`, `nostr-bbs-core::kanban`. | Grounding |
| **Hypothesis** | Phase 1 opt-in publish/import delivers ~80% of co-research value at ~25% of Phase 2's distributed-sync complexity. | Testable via Phase 1 |

### 4.5 Reference Model Alignment (`R1–R8`) & Interaction-Pattern Hardening

Audited against `kask/docs/research/kanban-board-reference-models.md:213-223` (`R1–R8`) and `crates/kanban_panel/src/{board_picker.rs,fetch.rs,task_actions.rs}`:

1. **R1 / R2 / R6 — Foreign `title` validation & immutable `d`-tag across renames:**
   - `kanban_board_import_nip100` validates and trims remote `30301` `title` tags at the service boundary (refuses blank; enforces `KANBAN_BOARD_NAME_MAX_CHARS = 128` with a surfaced warning if truncated).
   - A published local board's NIP-100 `d` tag is permanently anchored to `Board.id` (never derived from `Board.name`). Calling `kanban_board_update` to rename the board updates `["title", "<new_name>"]` and marks `nostr_publication.dirty = true` without breaking any `30302` card's `#a` coordinate.
2. **R7 & `fetch.rs:76-89` — Select-after-import & monotonic `changes` counter:**
   - `kanban_board_import_nip100` and Nostr refresh writes increment SQLCipher's monotonic `changes` counter so `kanban_panel`'s `tasks_should_refetch(last_seen_changes, response.changes)` gate always repaints updated cards/comments.
   - Panel-initiated imports register the returned `board_id` with `pending_board_to_select` so the newly imported board opens immediately (`R7`).
3. **R5 & Closed 5-Status Lifecycle (`kask/crates/hkask-kata-kanban/src/kanban/mermaid.rs:49-50`, `kask/crates/hkask-kata-kanban/src/kanban/types/board.rs:50-66`) — Foreign NIP-100 column policy:**
   - ≤5 foreign columns without `kask:col_status`: map positionally into `TaskStatus::STANDARD_ORDER`.
   - >5 foreign columns: refuse by default with a clear error naming the 5-status bound (with an optional explicit fold mode that surfaces a lossiness warning — never silent truncation).
   - Cards with an unrecognized `s` tag land in the first column with a surfaced `unmapped_status` warning; remote card counts exceeding a column's `wip_limit` surface an over-WIP indicator rather than aborting import.
4. **Service-layer Read-Only Mirror Guard (not UI-only):**
   - Imported remote boards are stamped `BoardMode::ReadOnlyMirror` in `hkask-kata-kanban` (matching the structural seam discipline of `done_requires_verification` and `reserved`).
   - All mutation tools (`kanban_task_create`, `kanban_task_move`, `kanban_task_update`, `kanban_task_delete`, `kanban_task_claim_next`, `kanban_board_update`) refuse `ReadOnlyMirror` boards at the service seam with a typed error, and `kanban_task_claim_next` skips them automatically so agents never claim work off external public boards.
5. **R8 — Local board deletion vs. public relay permanence:**
   - `kanban_board_delete` deletes local SQLCipher rows and tasks (`R8`), and for `NostrPublic` boards `kanban_panel` explicitly discloses *"Deletes local copy only; already-published Nostr events remain on public relays"* with an optional, best-effort NIP-09 (`kind: 5`) deletion request.
6. **Card `rank` & Comment Deduplication (`kask/crates/hkask-kata-kanban/src/kanban/types/task.rs:9-110`):**
   - Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub nostr_event_id: Option<String>` on `Comment` so re-fetching NIP-22 `kind: 1111` comments is idempotent and never duplicates existing comments.
   - Emit deterministic ascending `rank` values (`10, 20, 30…` by creation order, or an optional `#[serde(default)] pub rank: Option<i64>` on `Task`) so external NIP-100 clients preserve column order.
7. **Two-Server Orchestration, Partial-Publish Receipts & Disabled-Server Fallback (`kanban_panel`):**
   - `kanban_panel` orchestrates the two-hop flow via `shared_tool_invoker()` across `kata-kanban` and `nostr-client`:
     - *Publish:* `kata-kanban::kanban_board_export_nip100` → `nostr-client::nostr_publish_kanban_board` (+ cards) → `kata-kanban` records per-event/per-relay sync receipts and updates `last_synced_at` only for confirmed events (partial failures stay visibly retryable).
     - *Import:* `nostr-client::nostr_fetch_kanban_board(naddr)` → `kata-kanban::kanban_board_import_nip100(bundle)`.
   - When `nostr-client` is disabled (e.g., on privacy-marked threads or in settings), `kanban_panel` cleanly hides/disables Nostr actions rather than surfacing raw tool-not-found errors.

---

## 5. Strangler-Fig Migration Plan (`ra-deepen` & `ra-strangle` Preview)

*Execution is gated on operator `RA-1` approval; one domain per commit.*

### Phase 1 — 4 Surgical Vertical Slices
1. **Slice 1A — `kask/crates/hkask-kanban-nostr` (Pure NIP-100 Codec & Leak Gate)**
   - Dependencies: `hkask-nostr-core`, `hkask-kata-kanban`, `hkask-types`, `serde`, `thiserror`. Zero network, zero signer.
   - Public operations: `encode_board_event`, `encode_card_event`, `decode_board_event` (verifies BIP-340 + `30301` + R1 title bounds), `decode_card_event` (verifies BIP-340 + `30302` + `#a` match + foreign-column mapping).
   - Unit/property tests: refuses `Local` boards, refuses `"Algedonic review"`, strips local file-path deliverables, strips canonical goal citations, enforces >5-column refusal/warning policy, pins immutable `d`-tag across renames, and round-trips columns/WIP/rank/Kata state losslessly.
2. **Slice 1B — Editor-Side Signing (`hkask-nostr-signer` + `hkask-ipc-wire` + `kask_bridge`)**
   - Add `KANBAN_BOARD_KIND = 30_301` and `KANBAN_CARD_KIND = 30_302` to `hkask-nostr-signer/src/sign.rs` with strict required-tag validation.
   - Route through `kask_bridge/src/nostr_signing.rs` behind `host/sign_nostr_note` and the native preview/approval prompt (when `autopublish == false`).
3. **Slice 1C — Relay Transport & Local Relay Pins (`hkask-mcp-nostr-client` + `hkask-mcp-nostr-relay`)**
   - Add `nostr_publish_kanban_board`, `nostr_publish_kanban_card` (returning per-relay OK + read-back receipts for partial-publish recovery), and `nostr_fetch_kanban_board` (by `naddr` or `(creator, d-tag)`, fetching `30301` + `#a` `30302` + optional `1111` comments) in `hkask-mcp-nostr-client`.
   - Add `30301`/`30302` admission and LMDB addressable-replacement pin tests to `hkask-mcp-nostr-relay/src/admission.rs`.
4. **Slice 1D — Local Board Opt-In, Read-Only Guard & Panel Wiring (`hkask-kata-kanban` + `hkask-mcp-kata-kanban` + `kanban_panel`)**
   - Add `#[serde(default)] pub nostr_publication: Option<NostrBoardLink>` (default `Local`, immutable `d_tag`, `dirty` flag on rename/edit) and `BoardMode::ReadOnlyMirror` service-seam refusal to `hkask-kata-kanban`; add `Comment.nostr_event_id` for idempotent NIP-22 comment dedup; bump the monotonic `changes` counter on every Nostr import/refresh.
   - Add `kanban_board_export_nip100` / `kanban_board_import_nip100` tools (mirroring Mermaid export/import; `hkask-mcp-kata-kanban` stays 100% offline).
   - Wire `kanban_panel` (`board_picker.rs` sub-labels, `render_toolbar` status pill, `pending_board_to_select` on import, two-server `shared_tool_invoker()` orchestration with partial-publish receipts, R8 delete-permanence disclosure, and clean disabled fallback when `nostr-client` is unavailable).

### Phase 2 — Deferred Roadmap (Only After Phase 1 Settles)
- **Slice 2A — Maintainer Auth & Local Governance Firewall:** Pull `30302` updates from `{creator} ∪ maintainers`, resolve concurrent edits by `(created_at, id)`, and structurally demote remote `s: Done` moves on verification-gated boards into `Review`.
- **Slice 2B — Multiplexed Single-`REQ` Live Watcher:** One shared `REQ` per relay (honoring strfry's 20-sub cap) with visible `NOTICE` surfacing.
- **Slice 2C — NIP-34 ↔ NIP-100 Tracker Cards:** Render `30302` tracker cards (`k: 1621`/`1617`) linked to `hkask-git-nostr` issues/PRs.

---

## 6. Verification Plan (`ra-verify` & `RA-2` Gate)

- `cargo check -p hkask-kanban-nostr -p hkask-kata-kanban -p hkask-mcp-kata-kanban -p hkask-nostr-signer -p kask_bridge -p hkask-mcp-nostr-client -p hkask-mcp-nostr-relay`
- `cargo test -p hkask-kanban-nostr -p hkask-nostr-signer -p hkask-mcp-nostr-relay -p hkask-mcp-nostr-client --features test-fixture`
- `./script/clippy` clean on all touched crates
- Custody pins: `hkask-mcp-kata-kanban` and `hkask-mcp-nostr-client` must NOT link `hkask-nostr-signer`; `kask_bridge` must link `hkask-nostr-signer` (positive control)
- MCP gates: `bash kask/scripts/check-mcp-servers.sh && bash kask/scripts/check-mcp-registration.sh && bash kask/scripts/check-mcp-tool-tests.sh`
- Deterministic `RA-2` `lisp_eval` over `verification_report` and `checklist` must yield `overall_status = "pass"`.

---

## 7. Operator Decision Gate (`RA-1`)

Please signal one of:
1. **`proceed_to_refactor`** — approve Phase 1 (Candidate 1), and choose **(a)** minimal `SignNostrKanban*` IPC arms or **(b)** Candidate 2 IPC consolidation first.
2. **`need_more_data`** — e.g., run a live NIP-100 interop check against Kanbanstr with a throwaway key/relay first.
3. **`defer_or_reject`** — park until Git-on-Nostr Stage 1 finishes (optionally recording an ADR).
