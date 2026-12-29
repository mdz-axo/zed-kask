---
title: "Git-Nostr MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Git-Nostr MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-git-nostr`
**Tools:** 24 — pinned by `tool_surface_is_exactly_24_registered_tools` (`src/hkask_mcp_git_nostr.rs`).
**Registration:** built-in server `id: "git-nostr"`, `binary: "hkask-mcp-git-nostr"` in `BUILT_IN_MCP_SERVERS` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:441-474`).

Managed Rust-native Git-on-Nostr (NIP-34) operations with a durable `queued` / `running` / `succeeded` / `failed` / `cancelled` / `reconciling` lifecycle, per-repository lock serialization, idempotent retry, editor-gated NIP-34 signing, panel-visible redacted receipts, and independent bare object-store backup/restore. A global bulkhead admits four concurrent operations and refuses new work once 32 are active or queued; queue saturation is an explicit error rather than unbounded task growth (`kask/mcp-servers/hkask-mcp-git-nostr/src/server.rs:70-71,186-191,253-259`).

## Security & Key Isolation

- **Zero credentials in child:** `credentials: &[]` in `catalog.rs`. Signing stays in the editor over `HKASK_INFERENCE_SOCKET`; Git child processes are scrubbed so they never inherit Nostr signing secrets (`git_children_do_not_inherit_nostr_signing_secrets`).
- **Redacted durable receipts:** Hosting access tokens (`git_nostr_login`) and credentialed URLs are redacted before storage (`store::tests::redacts_secrets_and_credentialed_urls`).
- **Repository-local config only:** `git_nostr_set_push_url` and `git_nostr_clone` write repository-local `url.<push>.pushInsteadOf` / `insteadOf` entries and never mutate global Git config.

## Tool Surface (24 tools)

| Category | Tools |
|---|---|
| **Operation Lifecycle (5)** | `git_nostr_operation_list`, `git_nostr_operation_status`, `git_nostr_operation_cancel`, `git_nostr_operation_retry`, `git_nostr_operation_receipt` |
| **Repository & Hosting (9)** | `git_nostr_repository_status`, `git_nostr_login`, `git_nostr_create`, `git_nostr_init`, `git_nostr_clone`, `git_nostr_fork`, `git_nostr_announce`, `git_nostr_set_push_url`, `git_nostr_fetch` |
| **Sync & Collaboration (7)** | `git_nostr_pull`, `git_nostr_push`, `git_nostr_pr_open`, `git_nostr_pr_update`, `git_nostr_pr_checkout`, `git_nostr_send_patch`, `git_nostr_am` |
| **Independent Backup (3)** | `git_nostr_backup`, `git_nostr_backup_status`, `git_nostr_restore` (`git fsck --full` verified) |

## Reference Model & Verification

- **Reference model:** [`research/nostr-reference-model.md`](../../research/nostr-reference-model.md) (Segment D — NIP-34).
- **Oracles:** `cargo test -p hkask-mcp-git-nostr --lib -- --list` (29 listed unit tests on 2026-12-29), `tool_surface_pin!` (24 tools), and `src/ontology.rs` (`dual_axis_annotate!`).
