---
title: "Git Nostr MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-16
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Git Nostr MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-git-nostr`
**Tools:** 24 — `git_nostr_operation_list`, `git_nostr_operation_status`, `git_nostr_operation_cancel`, `git_nostr_operation_retry`, `git_nostr_operation_receipt`, `git_nostr_repository_status`, `git_nostr_clone`, `git_nostr_fetch`, `git_nostr_pull`, `git_nostr_push`, `git_nostr_login`, `git_nostr_init`, `git_nostr_create`, `git_nostr_announce`, `git_nostr_fork`, `git_nostr_set_push_url`, `git_nostr_pr_open`, `git_nostr_pr_update`, `git_nostr_pr_checkout`, `git_nostr_send_patch`, `git_nostr_am`, `git_nostr_backup`, `git_nostr_backup_status`, `git_nostr_restore` (pinned by `tool_surface_is_exactly_24_registered_tools`).

**Auto-start:** Yes by default with the built-in fleet (`id: "git-nostr"`, `binary: "hkask-mcp-git-nostr"`). Disabled by default on privacy-marked threads via `DEFAULT_PRIVATE_THREAD_DISABLED_SERVERS`.

## Boundary

The server is the managed operation owner for Rust-native NIP-34 Git. It holds
no Nostr key and passes none to Git children. NIP-34 signing stays in the
editor over the existing `SignNostrGitNip34` IPC; relay I/O, verified
repository reduction, and private/public routing stay in
`hkask-mcp-nostr-client`. Git object transport is ordinary Git against the
object store advertised by a verified `30617` announcement, using
repository-local `url.<base>.insteadOf` / `pushInsteadOf` entries so the
`nostr://` URL remains the identity. No Go toolchain, external helper, or
`GIT_NOSTR_SIGNER_SOCKET` is involved.

## Write path and receipt contract

A panel action or MCP caller invokes a `git_nostr_*` tool with an optional
idempotency key. `hkask-mcp-git-nostr` persists a queued operation, serializes
it per repository, and returns its id. The runner then:

1. resolves the verified announcement through `nostr-client`;
2. runs ordinary Git against the advertised object store with signing secrets
   removed, prompts disabled, and an explicit protocol allowlist;
3. publishes NIP-34 events through `nostr-client`, which crosses to the editor
   over `SignNostrGitNip34` for the existing approval and privacy gates;
4. records object push, ref-state, PR revision, announcement, and patch stages
   independently; and
5. stores signed event ids, per-relay outcomes, read-back evidence, and a
   redacted result.

The Nostr key never enters the MCP server or a Git child. A stage failure
after a successful object push leaves the operation `reconciling`, never a
generic success. Retry is permitted only for `failed`, `cancelled`, or
`reconciling` operations and creates a linked operation after re-checking
remote state. A future Rust `git-remote-nostr` binary may reuse the same
library for terminal-level `git clone nostr://`; it is not on the current
product path.

`mcp/git-nostr/operations/operations.json` stores one record per operation:

| Field | Meaning |
| --- | --- |
| `id`, `kind`, `state` | Identity and `queued` / `running` / `succeeded` / `failed` / `cancelled` / `reconciling` |
| `repo_key`, `repo_path`, `repository`, `object_store` | Serialization key, local path, Nostr coordinate, and backing object store |
| `idempotency_key`, `retry_of`, `attempts` | Replay identity and retry lineage |
| `request` | Redacted request; URL userinfo and credential fields are removed before persistence |
| `progress`, `stages` | Timestamped progress and per-stage `pending` / `running` / `succeeded` / `failed` / `skipped` outcomes |
| `event_ids`, `relay_outcomes`, `read_back` | Signed event ids, per-relay accept/refusal, and read-back evidence |
| `result`, `error` | Redacted structured result or failure text |
| `created_at`, `started_at`, `finished_at` | Lifecycle timestamps |

Restart marks any `queued` or `running` record `reconciling` and never replays
it automatically. Replaceable events (`30617`, `30618`) are safe to republish;
PR and patch operations additionally deduplicate against existing author/repo
events before publishing.

## Durable lifecycle

Operations persist at `mcp/git-nostr/operations/operations.json` under the
resolved data directory. Each record carries `queued`, `running`,
`succeeded`, `failed`, `cancelled`, or `reconciling` state, per-stage outcomes
(`object_push`, `ref_state`, `pr_revision`, `announcement`, `patch`,
`object_mirror`, `verification`), event ids, per-relay outcomes, read-back,
and redacted request/result data. Per-repository semaphores serialize work;
idempotency keys return the existing operation; cancellation kills the
supervised Git child; restart marks interrupted work `reconciling` rather than
replaying a side effect. Retries create a linked operation and re-check remote
state first.

Progress, stage, and terminal-state writes go through `update_logged`, which
logs a failed update instead of discarding it; a failed persist rolls the
in-memory record back so a caller cannot read a state the disk never saw
(`kask/mcp-servers/hkask-mcp-git-nostr/src/store.rs:286-327`). URL userinfo
redaction fails closed: a URL the parser rejects keeps its scheme/host with
`[redacted]@` in place of userinfo, and a parsed URL whose credentials cannot
be stripped becomes `[redacted-url]` — neither persists the secret
(`store.rs:415-461`).

## Hosting

`kask.nostr.git.default_backing_host` selects `github`, `gitlab`, or `custom`.
GitHub and GitLab use their HTTP APIs with tokens stored in the user's Git
credential helpers (`git credential approve`), never in settings or operation
records. GitHub's API base defaults to `https://api.github.com`; the operator
override `HKASK_GIT_NOSTR_GITHUB_API_URL` (forwarded through the catalog's
`config_env`, not a `kask.nostr.git` setting) points the same code path at a
GitHub Enterprise instance or a verification fake. Custom provisioning creates
a real bare repository over SSH (`custom_ssh_target` + `custom_repo_root`) or
on the local filesystem, with `custom_clone_base_url` /
`custom_push_base_url` as the advertised endpoints.

`tests/hosting_api.rs` verifies both providers' login, plan, and provision
paths against a loopback fake REST server: URL construction, `Bearer` and
`PRIVATE-TOKEN` auth headers, user/org repository creation, namespace
resolution, form encoding, and API error mapping. Live GitHub/GitLab calls
remain unexecuted pending credentials and explicit authorization.

## Backup and restore

`git_nostr_backup_status` compares the independent mirror's branch/tag tips and
HEAD against the source and reports missing, stale, and extra refs with a
verification timestamp, so mirror freshness is observable without a restore.

`git_nostr_backup` mirrors the actual Git object database (`git clone
--mirror`), all refs and HEAD, copies Git-LFS objects when `git-lfs` is
available, records submodule endpoints as independent object stores, retains
Nostr announcement/ref-state/PR/patch metadata, and verifies with `git fsck
--full`. `git_nostr_restore` clones from the independent mirror into a fresh
directory, verifies refs/HEAD/connectivity, restores LFS objects, and reapplies
branch/PR associations. Neither operation contacts GitHub.

## Validation

- `cargo test -p hkask-mcp-git-nostr` — tool contracts, real-Git
  backup/restore and freshness, loopback-relay clone/init/push/PR/patch
  workflows, partial publication `reconciling`, retry recovery, and custom
  provisioning.
- `cargo test -p git_ui nostr_remote_ui::tests` — local `insteadOf` /
  `pushInsteadOf` transport and secret scrubbing.
- `cargo test -p fs git_clone_scrubs_signing_secrets` and
  `cargo test -p git test_remote_command_scrubs_nostr_signing_env` — hostile
  environment coverage.
- `kask/scripts/check-mcp-registration.sh`,
  `check-mcp-config-env.sh`, `check-mcp-readme-counts.sh`,
  `check-mcp-tool-tests.sh`, `check-string-errors.sh`,
  `check-docs-frontmatter.sh`, `check-docs-count-gate.sh`, and
  `check-diagram-registry-parity.sh`.