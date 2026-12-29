---
title: "Nostr Reference Model — a quilted protocol & key-isolation graph across all four Nostr MCP servers"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Composition / Decentralized Publishing & Git"
mds_categories: [domain, composition, trust, lifecycle]
---

# Nostr reference model (quilted protocol & key-isolation graph)

This document synthesizes the external protocol specifications and key-isolation invariants shared across all **four Nostr MCP servers** (`hkask-mcp-nostr-client` — 31 tools, `hkask-mcp-nostr-relay` — 6 tools, `hkask-mcp-git-nostr` — 24 tools, and `hkask-mcp-nostr-blossom` — 3 tools; **64 pinned tools total**). Consolidating all four sibling servers into one quilted graph keeps their shared custody, SSRF, and verification invariants unified while spending one docs slot.

**Provenance.** Authored 2026-12-27 under operator ruling R2 (Code Simplification Ratchet Cycle 5, Open Questions card `0768b208-fc95-403a-abc5-2f076ecf4e54`). Every NIP, BUD, and tool count below is verified against the live server crates and `kask/docs/reference/mcp-servers/nostr-{client,relay}.md`; no citation is fabricated. The accepted 2026-12-27 revision is indexed in sealed `zk-ref-open` run `c7372037…`; this edited working-tree revision is a post-seal delta and must be re-synced before release.

---

## 1. The Quilted Four-Server Graph

```mermaid
flowchart TD
    subgraph SegA [Segment A — Key Isolation & Signing Custody: NIP-01 + NIP-19 + NIP-49]
        A1[Editor Keychain\nNIP-49 ncryptsec + password\nkask_bridge::nostr_signing] -->|HKASK_INFERENCE_SOCKET\nhost/sign_nostr_note & zap| A2[Child MCP Processes\nZero credentials; never link hkask-nostr-signer\nVerify only via hkask-nostr-core]
    end

    subgraph SegB [Segment B — Client Reads, Publishing & Search: hkask-mcp-nostr-client, 31 tools]
        B1[Read-only: NIP-01/05/10/22/50/65\naccount, decode, fetch_events, thread,\nprofile, author_relays, notifications]
        B2[Editor-signed Publish: NIP-02/09/10/13/18/22/23/25/51/84\nnote, reply, article, reaction, repost,\nhighlight, profile, follows, list, deletion]
        B3[Value & Work: NIP-57 zaps, NIP-61 nutzaps,\nNIP-100 Kanbanstr, WoN kinds 39101-39103/4601-4603]
    end

    subgraph SegC [Segment C — Local Relay & Sync: hkask-mcp-nostr-relay, 6 tools]
        C1[Local Archive + Separate Following Cache\nstatus, query, sync, log, cache_ingest, cache_query\nAllowlist admission; DM kinds 4/13/14/1059 refused]
    end

    subgraph SegD [Segment D — Git over Nostr: hkask-mcp-git-nostr, 24 tools]
        D1[NIP-34 Repositories, PRs & Patches\ncreate, init, clone, fork, announce, fetch, pull, push,\npr_open/update/checkout, send_patch, am, backup/restore]
    end

    subgraph SegE [Segment E — Media Sidecar: hkask-mcp-nostr-blossom, 3 tools]
        E1[BUD-02 / BUD-13 + NIP-92 imeta\nstatus, list, log + client archive/mirror\nRefcounted blob store, quota & allowlist]
    end

    A2 --> B1 & B2 & B3 & D1
    B1 <--> C1
    B2 --> C1
    B2 <--> E1
    B3 -.->|Verified BOLT11 / P2PK proofs| W[hkask-mcp-wallet]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REF-NOSTR-001
verified_date: 2026-12-28
verified_against: kask/crates/kask_bridge/src/nostr_signing.rs; kask/mcp-servers/hkask-mcp-nostr-client/src/server.rs; kask/mcp-servers/hkask-mcp-nostr-relay/src/server.rs; kask/mcp-servers/hkask-mcp-git-nostr/src/hkask_mcp_git_nostr.rs; kask/mcp-servers/hkask-mcp-nostr-blossom/src/hkask_mcp_nostr_blossom.rs
status: VERIFIED
-->

---

## 2. Segment Authority Table

| Segment | Published Specifications | Owning Server & Surface | Consuming Skills / Consumers |
|---|---|---|---|
| **A. Identity & Signing Boundary** | NIP-01 (events & Schnorr signatures), NIP-19 (bech32 `npub`/`note`/`nevent`/`nprofile`/`naddr`), NIP-05 (opt-in HTTPS identity check), NIP-49 (`ncryptsec` key encryption) | Shared across all 4 servers (`hkask-nostr-core` in children; `hkask-nostr-signer` in editor only) | All Nostr skills (`listening`, `speaking`, `gemba-walk`) |
| **B. Social, Threads, Lists & Search** | NIP-02 (follows), NIP-09 (deletion), NIP-10/22 (replies/comments), NIP-13 (PoW), NIP-18 (reposts), NIP-23 (long-form Markdown), NIP-25 (reactions), NIP-50 (search), NIP-51 (mute/bookmark/search lists), NIP-65 (outbox relays), NIP-84 (highlights) | `hkask-mcp-nostr-client` (31 tools, `tool_surface_is_exactly_31_registered_tools`) | `listening` (read-only), `speaking` (explicit approval / autopublish policy) |
| **C. Value & Work Coordination** | NIP-57 (Lightning zaps `9734`/`9735`), NIP-61 (Cashu nutzaps `9321`/`10019`), NIP-100 (Kanbanstr `30301`/`30302`), WoN (Work on Nostr `39101`/`39102`/`4601`/`39103`/`4602`/`4603`) | `hkask-mcp-nostr-client` (`nostr_prepare_zap`, `nostr_publish_nutzap`, `nostr_publish_kanban`, `nostr_publish_won`) | `speaking`, `kanban-task-management`, `hkask-mcp-wallet` |
| **D. Local Relay & Cache** | NIP-01 websocket relay protocol + allowlisted archive + separate Following cache (`NostrLmdb`) | `hkask-mcp-nostr-relay` (6 tools) | `listening`, `hkask-mcp-nostr-client` |
| **E. Git over Nostr** | NIP-34 (`30617` announcement, `30618` ref-state, `1617` patch, `1618`/`1619` PR/update, `1621` issue, `1630`–`1633` status) | `hkask-mcp-git-nostr` (24 tools, `tool_surface_is_exactly_24_registered_tools`) + `nostr_resolve_git_repository` / `nostr_publish_git_*` | Git-Nostr workflows; supervised operations with redacted receipts |
| **F. Blossom Media Sidecar** | Blossom BUD-02 (`PUT /upload`), BUD-13, NIP-92 (`imeta` tags) | `hkask-mcp-nostr-blossom` (3 tools, `tool_surface_is_exactly_3_registered_tools`) + `nostr_blossom_{archive,mirror}` | `speaking`, `listening` |

---

## 3. Security Invariants & D/P Boundary

All 64 Nostr tools execute **deterministic (D)** cryptographic, protocol, and storage operations; untrusted event content and tags are treated strictly as data, never instructions:

1. **Zero Secret Key in Child Processes:** `hkask-mcp-nostr-client` receives `credentials: &[]` and never links `hkask-nostr-signer`. Deletions (`kind: 5`), follow lists (`kind: 3`), articles (`kind: 30023`), profiles (`kind: 0`), replaceable lists, and zaps/nutzaps **always** require native editor approval regardless of `kask.nostr.autopublish`.
2. **Direct-Message Refusal:** DM kinds (`4`, `13`, `14`, `1059`) are unconditionally refused at the query boundary.
3. **SSRF-Validated Public `wss://` / `https://` Policy:** Outbox relays (NIP-65), search relays (`kind: 10007`), scoped relays, NIP-05 lookups, and LNURL-pay endpoints are SSRF-validated against private/loopback ranges with bounded responses and no redirects.
4. **Canonical NIP-57 `description_hash` Verification:** `nostr_prepare_zap` strictly verifies `description_hash` and `amount_msat` on the returned BOLT11 invoice with zero trailing-bit ambiguity (pinned in Lean).

---

## 4. Formal Spec Pins & Verification Oracles

| Layer | Oracle / Artifact | What It Pins |
|---|---|---|
| **Lean (NIP-57 Bit-Packing)** | `kask/lean/nostr_fe5_packing.lean` (+ `_negative_control.lean`) | `fromBase_injective`, `fe5_canonical_injective` (zero 4-bit padding guarantees unique 52-word 5-bit encoding of 256-bit `description_hash`), and concrete collision witness `non_zero_padding_collides`. |
| **Rust Unit & Integration Pins** | `hkask-mcp-nostr-client`, `hkask-mcp-nostr-relay` (57 lib tests including sync and WoN policy), `hkask-mcp-git-nostr` (29 lib tests + credential redaction), `hkask-mcp-nostr-blossom` (26 lib + refcount/quota prop tests) | Key isolation, SSRF bounds, relay sync cursor stability, Git child env scrubbing, Blossom refcount/tombstone conservation, and `tool_surface_pin!` across all 4 servers. |
| **Dual-Axis Ontology** | `src/ontology.rs` (`dual_axis_annotate!`) in all 4 servers | Complete P5.4 PKO + DC/BIBO coverage over all 64 tools. |

---

## 5. Open Gaps & Maintenance Rules

- **MCP Reference Docs:** `kask/docs/reference/mcp-servers/git-nostr.md` and `nostr-blossom.md` now exist. Keep their tool counts, resilience bounds, and registration ranges aligned with the live servers.
- **Cross-Sibling Consolidation Candidate:** `wire_event` is currently defined independently in `hkask-mcp-nostr-client/src/read.rs:588` and `hkask-mcp-nostr-relay/src/server.rs:128`.
- **`zk-ref-open` Sync:** The accepted revision is in sealed run `c7372037…`. Re-run `zk-ref-open-sync` after this edit, verify the new seal, and keep the post-seal delta visible until the release is re-bound.
