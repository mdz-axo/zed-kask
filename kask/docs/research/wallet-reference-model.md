---
title: "Wallet Reference Model — a quilted protocol & custody graph across Cashu NUTs, BOLT11, NWC, NIP-61, and WoN"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Wallet / Payments / Custody"
mds_categories: [domain, trust, lifecycle]
---

# Wallet reference model (quilted protocol & custody graph)

This document synthesizes the external protocol specifications and custody invariants that `hkask-mcp-wallet` (11 pinned tools), `hkask-wallet-core`, and the editor-hosted `kask_bridge::wallet_runtime` stitch together. Rather than inventing a proprietary payment model, the wallet **quilts five published protocol segments** behind one mandatory native human approval gate and one formally verified rolling spend-cap ledger.

**Provenance.** Authored 2026-12-27 under operator ruling R2 (Code Simplification Ratchet Cycle 4, Open Questions card `8fe56586-a7be-4fa5-9b44-c0dfc48e8abc`). Every specification cited below is directly implemented in `hkask-mcp-wallet`, `hkask-wallet-core`, and `kask/docs/reference/mcp-servers/wallet.md`; no citation is fabricated. The accepted 2026-12-27 revision is indexed in sealed `zk-ref-open` run `c7372037…`; this edited working-tree revision is a post-seal delta and must be re-synced before release.

---

## 1. The Quilted Protocol & Custody Graph

```mermaid
flowchart TD
    subgraph SegA [Segment A — Custody & Approval Boundary: Editor-Hosted Engine + Native GPUI Modal]
        A1[hkask-mcp-wallet\nThin MCP proxy over HKASK_INFERENCE_SOCKET\nZero secrets / zero DB keys in child] --> A2[kask_bridge::wallet_runtime\nSQLCipher proof store + BIP-39 / NUT-13 seed]
        A2 --> A3[kask_bridge::wallet_approval\nMandatory native GPUI modal, HMAC single-use receipt\nNo autopublish bypass; mainnet keychain belt T10]
        A3 --> A4[hkask-wallet-core RollingSpendLedger\n24h rolling cap + per_tx_cap_sats + max_fee_sats\nLean-pinned: wallet_spend_cap.lean]
    end

    subgraph SegB [Segment B — Cashu Ecash Protocol: NUT-04/05/07/08/09/11/12/13]
        B1[Receive: wallet_create_invoice NUT-04\nwallet_receive_ecash NUT-11 P2PK + NUT-12 DLEQ]
        B2[Spend: wallet_pay_invoice NUT-05 melt + NUT-08 change\nwallet_send_ecash bearer or NUT-11 P2PK]
        B3[Recovery: wallet_reconcile NUT-07 + CDK sagas\nwallet_restore_from_seed NUT-09 / NUT-13]
    end

    subgraph SegC [Segment C — Lightning & NWC: BOLT11 + NIP-47]
        C1[wallet_decode_payment\nPure-local BOLT11 / Lightning Address / cashuA/B decode]
        C2[kask_bridge::nwc_rail NIP-47\nBalance, receive invoice, lookup & reconcile only\nOutbound NWC spends permanently disabled: no pre-settlement fee cap]
    end

    subgraph SegD [Segment D — Nostr Nutzaps: NIP-61]
        D1[wallet_receive_ecash mint_url + proofs_json\nInbound kind:9321 P2PK redemption + ledger attribution]
        D2[wallet_send_ecash p2pk_pubkey\nOutbound P2PK-locked proofs → nostr_publish_nutzap]
    end

    subgraph SegE [Segment E — Work on Nostr Settlement: hkask-won]
        E1[wallet_won_settle child-local, no wallet keys\nVerifies tx against Condition + Commit + chain snapshot\nMandatory native approval; never signs or broadcasts]
    end

    A4 --> B2
    A2 --> B1 & B3
    A2 --> C2
    B1 --> D1
    B2 --> D2
    A3 --> E1
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-REF-WALLET-001
verified_date: 2026-12-28
verified_against: kask/mcp-servers/hkask-mcp-wallet/src/hkask_mcp_wallet.rs; kask/crates/kask_bridge/src/wallet_runtime.rs; kask/crates/kask_bridge/src/wallet_approval.rs; kask/crates/hkask-wallet-core/src/hkask_wallet_core.rs; kask/crates/hkask-won/src/hkask_won.rs
status: VERIFIED
-->

---

## 2. Segment Authority Table

| Segment | Published Specifications | Server Tools (`hkask-mcp-wallet`) | Custody & Approval Posture |
|---|---|---|---|
| **A. Custody & Spend Policy** | BIP-39 (mnemonic seed); SQLCipher encrypted proof store; HMAC-bound single-use native approval receipts | `wallet_status`, `wallet_balance`, `wallet_transactions` | Editor-hosted engine (`kask_bridge::wallet_runtime`); child never sees seed or DB passphrase; append-only `wallet_ledger` with `UNIQUE(idempotency_key)` and active `payment_hash` index (T8). |
| **B. Cashu Ecash** | Cashu NUT-04 (mint quote), NUT-05 (melt), NUT-07 (token state), NUT-08 (Lightning fee return), NUT-09 (restore signatures), NUT-11 (P2PK), NUT-12 (DLEQ), NUT-13 (deterministic secrets) | `wallet_create_invoice`, `wallet_receive_ecash`, `wallet_pay_invoice`, `wallet_send_ecash`, `wallet_reconcile`, `wallet_restore_from_seed` | Allowlisted mints only; `operation_lock` serializes fund-moving ops with `wallet_reconcile`; spends and seed restore require mandatory native modal approval. |
| **C. Lightning & NWC** | BOLT11 invoice encoding; NIP-47 Nostr Wallet Connect | `wallet_decode_payment` (local), `wallet_balance`, `wallet_create_invoice`, `wallet_reconcile` | Outbound NWC `pay_invoice` is permanently refused at both engine (`engine.rs:1234-1244`) and editor approval boundary (`wallet_approval.rs:566-575`) because NIP-47 lacks a pre-settlement fee-cap field. |
| **D. Nostr Nutzaps** | NIP-61 (`kind: 9321` nutzaps, `kind: 10019` receive info) | `wallet_receive_ecash` (`mint_url` + `proofs_json`), `wallet_send_ecash` (`p2pk_pubkey`) | Composes with `hkask-mcp-nostr-client::nostr_publish_nutzap`; proof swap & P2PK lock stay inside the wallet custody boundary. |
| **E. WoN Settlement** | Work on Nostr (`hkask-won`: Condition, Commit, settlement rows `satisfied`/`rejected`/`timeout`) | `wallet_won_settle` (child-local) | Verifies exact Bitcoin transaction & timelock against chain snapshot, then requests mandatory native approval; never signs or broadcasts; works while wallet DB is locked. |

---

## 3. Security Invariants & D/P Boundary

All 11 wallet tools are **deterministic (D)** operations — no probabilistic model judgment sits inside custody, policy, or settlement verification:

1. **Zero Secret Leakage to Child MCP Process:** `hkask-mcp-wallet` runs as a thin proxy over `HKASK_INFERENCE_SOCKET` (`server.rs::try_remote_call`). BIP-39 mnemonic, SQLCipher passphrase, NWC URI, and mainnet consent live exclusively in the editor process keychain.
2. **Fail-Closed Spend Policy (`T6`, `T8`, `T10`):** Every spend checks network/mainnet consent belt, per-transaction cap, 24-hour rolling cap (checked `u64` arithmetic), max fee cap, idempotency key uniqueness, and single-use HMAC-bound native GPUI approval.
3. **Crash-Safe Saga Reconciliation:** `wallet_reconcile` is serialized behind `operation_lock` so recovery cannot compensate an in-flight approval, resolves quote-indexed saga IDs before the still-incomplete guard, and leaves fresh `pending` rows without a saga ID untouched during `PENDING_WITHOUT_SAGA_GRACE_SECS` (300s).
4. **Ledger Hygiene:** `wallet_transactions` strips Lightning preimages (`row.preimage = None`) and never emits raw Cashu tokens or secrets.

---

## 4. Formal Spec Pins & Verification Oracles

| Layer | Oracle / Artifact | What It Pins |
|---|---|---|
| **Lean (Spend Cap & Amount Math)** | `kask/lean/wallet_spend_cap.lean` (+ `_negative_control.lean`) | Exact & ceiling `msat → sat` conversions (`toSatoshisExact_iff`, `toSatoshisCeil_bounds`), `prune` observational equivalence (`prune_preserves_spent`), `reserve` 24h daily-cap preservation & exact remaining-budget conservation (`reserve_preserves_daily_cap`), and `release` monotonicity (`release_monotone`) with `U64_MAX` overflow guards. |
| **Rust Integration & Simulation** | `kask/mcp-servers/hkask-mcp-wallet/tests/{proxy,tool_behavior,phase2_cashu_integration,phase3_nwc_integration,saga_simulation,won_settlement,won_settlement_tool}.rs` | Proxy isolation, spend-cap & mainnet gates, NUT-04/05/07/08/09/11/12/13 round-trips, crash-recovery saga simulation, and WoN verification. |
| **Surface & Ontology Pins** | `tool_surface_pin!` (`hkask_types::wallet_wire::WALLET_TOOL_NAMES`), `src/ontology.rs` | Exact 11-tool surface and P5.4 dual-axis ontology coverage. |

---

## 5. Open Gaps & Maintenance Rules

- **`zk-ref-open` Sync:** The accepted revision is in sealed run `c7372037…`. Re-run `zk-ref-open-sync` after this edit, verify the new seal, and keep the post-seal delta visible until the release is re-bound.
- **Surface Alignment:** The built server surface is documented in [`reference/mcp-servers/wallet.md`](../reference/mcp-servers/wallet.md).
