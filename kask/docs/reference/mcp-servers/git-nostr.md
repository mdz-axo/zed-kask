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

- `cargo test -p hkask-mcp-git-nostr`
- `kask/scripts/check-mcp-registration.sh`
- `kask/scripts/check-mcp-config-env.sh`
- `kask/scripts/check-mcp-readme-counts.sh`
- `kask/scripts/check-mcp-tool-tests.sh`