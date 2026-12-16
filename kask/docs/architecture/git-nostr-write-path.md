---
title: "Git-Nostr Write Path and Signing/Receipt Contract"
audience: [developers, architects, agents]
last_updated: 2026-12-16
version: "0.1.0"
status: "Active"
domain: "Architecture"
mds_categories: [domain, composition, trust, lifecycle]
---

# Git-Nostr Write Path and Signing/Receipt Contract

## Decision

Git-Nostr is Rust-native. There is no Go toolchain, `git-nostr.dev` runtime
dependency, `git-remote-nostr` helper, `GIT_NOSTR_SIGNER_SOCKET`, or signing
credential in a Git child. NIP-34 metadata and Git object transport are separate
concerns:

- `hkask-git-nostr` parses `nostr://` references and builds/validates NIP-34
  events.
- `hkask-mcp-nostr-client` resolves verified `30617` announcements to their
  advertised clone URLs, reads relay state, and publishes editor-signed events.
- The editor runs ordinary Git against the selected object store. The Nostr URL
  remains the repository identity; repository-local
  `url.<base>.insteadOf` / `pushInsteadOf` entries select the transport
  endpoint. No global Git config is mutated.
- `hkask-mcp-git-nostr` owns the managed operation lifecycle and durable
  receipts. The Git panel is a client of the same tools.

The Go helper is not needed for terminal convenience either: the panel clones
through the operation service. A future Rust `git-remote-nostr` binary may
reuse the same library if terminal-level `git clone nostr://` compatibility is
required, but it is not on the product path.

## Write path

1. A panel action or MCP caller invokes a `git_nostr_*` tool with an optional
   idempotency key.
2. `hkask-mcp-git-nostr` creates a durable operation (`queued`), serializes it
   per repository, and returns the operation id immediately.
3. The runner marks it `running` and executes the workflow:
   - resolve the verified announcement through `nostr-client`;
   - run Git with `NOSTR_SECRET_KEY` / `NOSTR_CLIENT_KEY` removed, prompts
     disabled, and an explicit protocol allowlist;
   - publish NIP-34 events through `nostr-client`, which crosses to the editor
     over the existing `SignNostrGitNip34` IPC;
   - record object push, ref-state, PR revision, announcement, and patch stages
     independently.
4. The editor applies the existing approval and private/public leak gates and
   signs in-process. The key never enters the MCP server or a Git child.
5. `nostr-client` broadcasts the signed event, reads it back by id, and returns
   per-relay outcomes. The operation record stores event ids, relay outcomes,
   read-back, and a redacted result.
6. A stage failure after a successful object push leaves the operation
   `reconciling`, never a generic success. Retry is allowed only for
   `failed`, `cancelled`, or `reconciling` operations; it creates a linked
   operation and re-checks remote state first.

## Receipt contract

`mcp/git-nostr/operations/operations.json` stores one record per operation:

| Field | Meaning |
| --- | --- |
| `id`, `kind`, `state` | Identity and `queued` / `running` / `succeeded` / `failed` / `cancelled` / `reconciling` |
| `repo_key`, `repo_path`, `repository`, `object_store` | Serialization key, local path, Nostr coordinate, and backing object store |
| `idempotency_key`, `retry_of`, `attempts` | Replay identity and retry lineage |
| `request` | Redacted request; tokens, passwords, credential fields, and URL userinfo are removed before persistence. A parser-rejected URL keeps its scheme/host with `[redacted]@` in place of userinfo; a parsed URL whose credentials cannot be stripped becomes `[redacted-url]` (`kask/mcp-servers/hkask-mcp-git-nostr/src/store.rs:415-461`) |
| `progress`, `stages` | Timestamped progress and per-stage `pending` / `running` / `succeeded` / `failed` / `skipped` outcomes. Writes go through `update_logged`; a failed persist logs and rolls the in-memory record back (`store.rs:286-327`) |
| `event_ids`, `relay_outcomes`, `read_back` | Signed event ids, per-relay accept/refusal, and read-back evidence |
| `result`, `error` | Redacted structured result or failure text |
| `created_at`, `started_at`, `finished_at` | Lifecycle timestamps |

Restart marks any `queued` or `running` record `reconciling` and never replays
it automatically. Replaceable events (`30617`, `30618`) are safe to republish;
PR and patch operations additionally deduplicate against existing author/repo
events before publishing.

## Backup contract

`git_nostr_backup` mirrors the real object database (`git clone --mirror`),
including all refs and HEAD, copies Git-LFS objects when `git-lfs` is
available, records submodule endpoints as independent object stores, retains
Nostr/PR metadata and branch associations, and verifies with `git fsck
--full`. `git_nostr_backup_status` compares source and mirror refs and reports
freshness. `git_nostr_restore` clones from the independent mirror into a fresh
directory, restores every branch/tag/notes ref, verifies connectivity, restores
LFS objects, and reapplies branch/PR associations. Neither path contacts
GitHub.

## Verification

- `cargo test -p hkask-mcp-git-nostr` — tool contract, real-Git backup/restore
  and freshness, loopback-relay clone/init/push/PR/patch workflows, partial
  publication `reconciling`, retry recovery, and custom provisioning.
- `cargo test -p git_ui nostr_remote_ui::tests` — local `insteadOf` /
  `pushInsteadOf` transport and secret scrubbing.
- `cargo test -p fs git_clone_scrubs_signing_secrets` and
  `cargo test -p git test_remote_command_scrubs_nostr_signing_env` — hostile
  environment coverage.
- `bash kask/scripts/check-mcp-registration.sh`,
  `check-mcp-config-env.sh`, `check-mcp-readme-counts.sh`,
  `check-mcp-tool-tests.sh`, `check-string-errors.sh`,
  `check-docs-frontmatter.sh`, `check-docs-count-gate.sh`,
  `check-diagram-registry-parity.sh`.