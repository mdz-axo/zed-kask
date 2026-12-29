---
title: "Wallet MCP Server (`hkask-mcp-wallet`) — Reference"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "0.42.5"
status: "Active"
domain: "Wallet / Payments"
mds_categories: [domain, composition, trust, lifecycle]
---

# Wallet MCP Server (`hkask-mcp-wallet`)

**Diataxis type:** Reference
**Divergence seam:** `D110`
**Design authority:** `DIVERGENCE.md` D110 and this reference (the 2026-11-19 Cashu/Lightning design proposal and threat model are archived in git history)

`hkask-mcp-wallet` is a Tier-0 financial MCP server providing Cashu e-cash (CDK `=0.18.3`, NUT-04/05/07/08/09/11/12/13/19) and Lightning (NIP-47 NWC executed editor-side behind `LightningRail`).

## Trust Boundaries & Custody

- **Zero launch credentials (`credentials: &[]`):** No secret enters `hkask-mcp-wallet`'s launch environment.
- **Editor-hosted engine:** the CDK engine, proof store, SQLCipher passphrase, and spend-capable NUT-13 seed live in the editor process (`kask_bridge::wallet_runtime`). The MCP server is a thin proxy for custody-bearing tools over `HKASK_INFERENCE_SOCKET`; it never opens the wallet DB and never receives either secret. The former `WalletDbUnlock` IPC and seed-export path are removed.
- **OS Keychain slots (editor-only, `kask_bridge::credentials`):**
  - `kask://credentials/wallet_seed_mnemonic` — BIP-39 12/24-word mnemonic; the editor derives the 64-byte NUT-13 seed and passes it to the editor-hosted engine.
  - `kask://credentials/wallet_db_passphrase` — 32-byte hex SQLCipher key used by the editor-hosted engine.
  - `kask://credentials/wallet_nwc_uri` — NIP-47 `nostr+walletconnect://` URI read exclusively by `kask_bridge::nwc_rail` (`hkask-mcp-wallet` does not link `nwc`).
  - `kask://credentials/wallet_mainnet_consent` — Keychain-backed mainnet consent belt (T10) written by Settings → Kask → Wallet.
- **Mandatory native GPUI spend approval:** every spend crosses into `kask_bridge::wallet_approval` for a native modal showing rail, network, exact sats, max fee, destination, and remaining 24h cap. **No `autopublish` bypass exists.** No active window = refusal with zero keychain reads. Approval receipts are HMAC-bound and single-use; the rolling 24h reservation ledger persists under the wallet data dir.
- **Proxy authorization:** the child may call the editor-hosted wallet tools only with the parent-granted `host/wallet_db_unlock` proxy authority; the editor revalidates the typed tool name and arguments. `wallet_decode_payment` and `wallet_won_settle` remain child-local because they need no wallet keys.
- **D100 Private-Thread Perimeter:** `"wallet"` is in `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS`.

## Storage (D28)

`<data_dir>/mcp/wallet/wallet.db` — SQLCipher-encrypted SQLite (`chmod 0600` on Unix, WAL mode, `synchronous = FULL`) holding:
- CDK wallet tables (`cdk-sql-common` adapted onto workspace `rusqlite@0.32`).
- Append-only `wallet_ledger` audit table with `UNIQUE(idempotency_key)` and partial unique active outbound `payment_hash` index (T8).

## Tool Surface (11 Tools)

Pinned by `tool_surface_pin!` against `hkask_types::wallet_wire::WALLET_TOOL_NAMES` with dual-axis P5.4 ontology annotations (`src/ontology.rs`):

| Tool | Class | PKO / DC-BIBO | Purpose |
|------|-------|---------------|---------|
| `wallet_status` | Read-only (proxied to editor engine) | `pko:ProcedureExecution` / `bibo:Report` | Network, `mainnet_enabled`, caps, allowlisted mints, NWC label, DB unlock state, pending reconciliation count |
| `wallet_balance` | Read-only (proxied) | `pko:ProcedureExecution` / `bibo:Report` | Per-mint Cashu balances (confirmed/pending/reserved) and editor-queried NWC balance |
| `wallet_transactions` | Read-only (proxied) | `pko:ProcedureExecution` / `dcterms:Dataset` | Paginated `wallet_ledger` query (never emits raw tokens or secrets) |
| `wallet_decode_payment` | Read-only (local) | `pko:ProcedureExecution` / `bibo:Report` | Pure-local decode of BOLT11, Lightning Address, or Cashu `cashuA`/`cashuB` token |
| `wallet_reconcile` | Repair (non-spending) | `pko:StepExecution` / `bibo:Report` | CDK incomplete saga recovery, NUT-07 pending proof check, paid NUT-04 mint issuance, and NWC `lookup_invoice` reconciliation over `pending`, `reconciling`, and `awaiting_approval` rows. Serialized with every fund-moving operation by the engine's `operation_lock`, so recovery cannot compensate a saga while its approval is in flight (`kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:348`, `:608-612`). For a quote-bearing row whose saga id was not persisted, the effective saga id is resolved through the quote index **before** the still-incomplete guard; a stale local `Unpaid` quote therefore cannot release a payment hash while the mint-side melt is unresolved (`kask/mcp-servers/hkask-mcp-wallet/src/engine/recovery.rs:81-150`). One unreachable mint does not abort the remaining mints or the NWC pass: per-mint failures are returned in `mint_errors`, NWC lookup failures in `nwc_errors`, and successful partial reports are retained (`kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:729-738,1175-1185,1247-1265,1322-1329`). |
| `wallet_create_invoice` | Receive (non-spending) | `pko:StepExecution` / `dcterms:Dataset` | Create BOLT11 receive invoice via Cashu NUT-04 mint quote or editor-side NWC `make_invoice` |
| `wallet_receive_ecash` | Receive (non-spending) | `pko:StepExecution` / `dcterms:Dataset` | Allowlist check, NUT-12 DLEQ verification, NUT-11 P2PK redemption, and proof swap |
| `wallet_pay_invoice` | **Spend (approval-gated)** | `pko:StepExecution` / `dcterms:Dataset` | BOLT11 validation (T6), idempotency (T8), native editor approval, and Cashu NUT-05 melt (+ NUT-08 change). NWC payments are disabled: NIP-47 has no pre-settlement fee-cap field and every spend intent carries a hard max fee, so the engine refuses `rail = "nwc"` before writing a ledger row or requesting approval (`kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:1234-1244`). The editor approval boundary independently refuses NWC spends (`kask/crates/kask_bridge/src/wallet_approval.rs:566-575`, `:778-781`). NWC remains available for balance, receive invoices, lookup, and reconciliation of legacy rows. |
| `wallet_send_ecash` | **Spend (approval-gated)** | `pko:StepExecution` / `dcterms:Dataset` | Idempotency (T8), native editor approval, bearer or NUT-11 P2PK-locked Cashu token creation. Approval mismatches and declines cancel the prepared send; successful cancellation terminalizes the row, failed cancellation leaves it `reconciling` for `wallet_reconcile` (`kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:169-194`, `:1617-1649`). |
| `wallet_restore_from_seed` | Recovery (approval-gated) | `pko:StepExecution` / `bibo:Report` | NUT-09 / NUT-13 deterministic restore across allowlisted mints after native confirmation |
| `wallet_won_settle` | **Spend (approval-gated)** | `pko:StepExecution` / `dcterms:Dataset` | Verifies a WoN settlement transaction against its Condition and Commit and a caller-supplied chain snapshot, then requests mandatory native editor approval of the exact transaction. Does not sign or broadcast, and needs no wallet keys, so it works while the wallet DB is locked (`kask/mcp-servers/hkask-mcp-wallet/src/server.rs`, `src/won_settlement.rs`). |

**Balance and mint resilience.** `wallet_balance` is per-mint fault-isolated: a mint that cannot be read appears in `mints` with an `error` field and zero balances, and the report totals exclude it rather than failing the whole read (`kask/mcp-servers/hkask-mcp-wallet/src/engine.rs:850-927`). A configured NWC balance-query failure is surfaced as `nwc_error`, distinct from `nwc_configured: false` (`engine.rs:931-953`). Every Cashu mint call is bounded by `HKASK_WALLET_MINT_TIMEOUT_SECS` (default 30 s) through `TimeoutMintConnector` (`engine.rs:73-98`, `:104-230`), and mint DNS resolution has its own deadline; the CDK default transport has no request timeout of its own.

**Error fidelity across IPC.** Remote wallet calls preserve `invalid_argument`,
`permission_denied`, `failed_precondition`, `not_found`, and other typed MCP
kinds instead of collapsing them into retryable `unavailable` responses.
Approval-specific `Conflict`, `PolicyDenied`, and `InvalidArgument` codes use
the same mapper as the local approval path. An unrecognized future code is
reported as an explicit internal/unknown failure, not as a transient outage;
legacy leading-`[CODE]` messages retain the same anti-spoofing and
transport-vs-definite-refusal rules.
