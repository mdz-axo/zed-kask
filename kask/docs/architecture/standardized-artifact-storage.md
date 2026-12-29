---
title: "Standardized Artifact Storage"
audience: [developers, architects, operators, agents]
last_updated: 2026-12-29
version: "2.7.0"
status: "Active"
domain: "Lifecycle"
mds_categories: [lifecycle, composition, trust]
---

# Standardized Artifact Storage

> **Status:** Required. All persistent artifacts produced or consumed by
> zed-kask's built-in MCP servers, user skills, user agent files, and
> archived chat threads MUST conform to this layout.
>
> **Authority:** `kask/crates/hkask-types/src/agent_paths.rs` is the canonical
> path-primitive module. `resolve_data_dir()` / `resolve_under_data_dir()`
> and `resolve_artifacts_dir()` / `resolve_under_artifacts_dir()` are the
> only sanctioned resolvers.
>
> **D-seam:** D28 (archived-threads + skills relocation). See `DIVERGENCE.md`
> D28 and D1.
>
> **Related:** [`zed-host-architecture-plan.md`](zed-host-architecture-plan.md)
> §13 (the kask/ vs upstream-Zed invariant).

## 0. The storage requirement (normative)

There are exactly two rooted trees, split by what the artifact IS:

1. **Infrastructure tree (hidden).** `resolve_data_dir()` →
   `~/.local/share/zed-kask/` (Linux). This tree holds ONLY databases and
   machine state — SQLCipher/SQLite DBs, journals, agent state, skills,
   threads. Nothing the user is meant to open, read, or take elsewhere
   goes here. Layout: `mcp/{server_id}/{purpose}.db` via `mcp_server_db`.

2. **Artifacts tree (visible).** `resolve_artifacts_dir()` → the user's
   Documents directory with a `zk-data` subfolder:
   `~/Documents/zk-data/` (Linux/macOS). This tree holds EVERY artifact
   file and output the MCP servers and the system produce for the user —
   reports, generated media, corpus cache
   files, bundles, exports. Layout: `zk-data/{server}-mcp/{artifact-type}/` via
   `mcp_artifacts_subdir(server_id, artifact_type)` +
   `resolve_under_artifacts_dir`. The `{server}` segment is the server's
   root name (`research`, `corpus`, `media`, `experimentation`, ...) with an
   `-mcp` suffix; `{artifact-type}` is the human-readable artifact class
   (`reports`, `generated`, `cache`, `image-cache`, `bundles`).

**Producer-named layout (operator ruling 2026-09-24).** Every artifact folder
names what produced it, so the user can tell from the folder name alone which
server, skill, or review wrote a file, what kind of file it is, and which run
it came from:

| Folder | Producer | Written by |
|---|---|---|
| `{server}-mcp/{artifact-type}/` | an MCP server tool | `mcp_artifacts_subdir` route |
| `skills/{skill-name}/{date}-{run}/` | one skill run; carries `manifest.json` (skill, thread, time, inputs, outputs) | the skill, per its `SKILL.md` |
| `nostr-listening/{UTC run}/` | registered listening-session exception: evidence, coverage, report, schema archive, and the panel's reader handoff | `listening` skill and `crates/nostr_panel/src/reader.rs:358-379` |

| `agent-traces/` | removed 2026-10-31 with the D70 `/trace` retirement | — |

Nothing is written at the top level of the tree or in an agent-invented folder except the registered `nostr-listening/{UTC run}/` user-research archive above. New top-level routes require an operator-ruled exception in this table; they are not silently accepted as conventions.

**Readable names (operator ruling 2026-09-26).** Every folder a server or skill creates under this tree has a functional name that says what it holds and when it was made — `{YYYY-MM-DD}-{subject}` (e.g. `2026-09-26-viridien`, `2026-09-18-what-if-staging-drill`) — never a UUID, hash or random id. Machine ids belong inside the artifact's metadata. Servers build names with `agent_paths::functional_dir_name` and de-duplicate same-day names with `agent_paths::unique_child_name` (`-2`, `-3`). Media files the gallery indexes still carry id-based file names inside `media-mcp/generated/`; the gallery, not the folder, is how media is found.

**Skill source companions.** `.agents/skills/<name>/` is source, not a run
folder. A non-`SKILL.md` companion belongs there only when a live consumer
references it (`SKILL.md`, code, tests, docs, or a receipt fence); runtime residue and
unreferenced companions fail `check-skill-artifact-hygiene.sh`. Registry `.j2`
templates belong under `kask/registry/templates/<name>/`, not beside the skill.
The operational `{data_dir}/skills/` tree holds seeded skills and registry
state, not agent run output.

**Cleanup (operator ruling 2026-09-26).** A skill run cleans up after itself before it reports done. Durable results go only to the folders above. Temporary state the run creates — kanban boards, scratch files, `/tmp` staging, partial or cancelled jobs — is deleted by the run; anything deliberately kept is listed in the run's report with the reason. A superseded run's folder is deleted once its successor is recorded, not left in place. Each deletion inside this tree is appended to `INDEX-moves-2026-09-24.log`.
**Cleanup evidence.** Build directories are removed only with their rebuild
instructions recorded; PID files only after a process-liveness check; empty
directories only after verifying they have no entries. Legacy runs without a
`manifest.json` are reported for owner review, never backfilled with invented
metadata.

The `Gemba walk` kanban board is the single worklist and review record for
alerts and skill proposals. Executing skills file proposal cards; only the
operator (or Curator under a recorded grant) decides and verifies them. The
review does not write a parallel filesystem worklist.

**Enforcement.** `contain_for_write` confines an MCP server's writes into the
artifacts tree to its own `{server}-mcp/` folder: `run_stdio_server` records
the owner from the binary name via `set_artifact_owner`
(`kask/crates/hkask-mcp-server/src/server/validation.rs:455@set_artifact_owner`), and a write to the
tree's top level or another server's folder is rejected
(`contain_for_write`, `kask/crates/hkask-mcp-server/src/server/validation.rs:619@contain_for_write`). Reads may use the
whole tree (one server's output is another's input). The write itself is an
atomic same-directory temp-file rename: the shared `ContainedWriter` refuses a
final-component symlink, replaces a pre-existing hardlink instead of writing
through it, preserves an existing destination's mode, and gives new files
`0600` (`kask/crates/hkask-mcp-server/src/server/validation.rs:16-38`,
`:566-616`). Pinned by
`artifact_writes_are_confined_to_the_owning_server`
(`kask/crates/hkask-mcp-server/src/server/validation/tests.rs:231@artifact_writes_are_confined_to_the_owning_server`). The built-in
agent file tools (`read_file`, `list_directory`, `create_directory`, `write_file`,
`edit_file`, `delete_path`, `copy_path`, `move_path`) resolve the visible
artifacts root (`KASK_ARTIFACTS_DIR_OVERRIDE` / `kask_artifacts_dir`, wired from
`KaskSettings::resolved_artifacts_dir` in `crates/zed/src/main.rs`): reads and
listings span the whole tree, while mutating file tools allow non-MCP routes
such as `skills/{name}/{date}-{run}/` directly and refuse `{server}-mcp/` writes
by naming the owning MCP server.

**Existing folders.** `~/Documents/zk-data/INDEX.md` indexes every folder with
its producer. The pre-ruling corpus runs and their sealed reference were
deleted 2026-09-29 under the operator's replan: the capabilities-reasoner
corpus is rebuilt fresh from the 88-file Researcher library, and its runs
follow this ruling from the start.
**Legacy top-level entries.** Entries created before the producer-named ruling,
or before the write-path checks existed, are indexed in `INDEX.md` with their
producer and status. They stay in place when moving would break absolute
references, sealed manifests, media indexes, or user ownership; this is not
permission for new top-level or agent-invented folders. The local audit reports
them without mutating them.

`INDEX-moves-2026-09-24.log` records every move that was made.

The classification test for any new artifact produced by an MCP server:
**would the user ever want to open this file, copy it elsewhere, or back it
up by hand?** If yes, it is an artifact and MUST go under
`{server}-mcp/{artifact-type}/` in the visible tree. Skill runs instead use
`skills/{skill-name}/{date}-{run}/` as specified above; agent files and
archived threads use their own routes in §2. If the output is a database or
machine-maintained state that only the system reads and writes, it is
infrastructure and stays in the hidden tree. When in doubt, the artifact goes
in the visible tree — hiding user-facing output is the failure mode this
requirement exists to prevent.

**Self-healing (the chosen protection posture):** every code path that
resolves an artifact or DB location MUST `create_dir_all` its parent before
writing, so a user accidentally deleting or moving a directory cannot break
the system — the directory is recreated on the next write or server start.
Deletion of an artifact file by the user is always tolerated: servers never
require an artifact file to exist, and they never delete user artifacts
themselves.

**Decision record — artifact protection (2026-08-28).** Three postures were
considered for the visible tree:

1. **Self-healing only** (chosen). Directories and files stay normally
   permissioned; the system recreates missing directories and tolerates
   missing files. Chosen for simplicity and usability: the canonical
   structure plus self-healing is understandable at a glance, and artifacts
   are regenerable outputs — the authoritative state lives in the hidden
   databases.
2. **Write-once file protection** (deferred). `chmod 0444` each artifact
   immediately after write: users can read and copy but not accidentally
   modify. Rejected for now because it does not prevent deletion (the
   directory must stay writable so servers can add new files) and it
   assumes artifacts are never rewritten in place — an assumption that
   must be audited across every writer before it is safe. Revisit only if
   accidental-modification incidents occur; the audit precondition is that
   every artifact writer produces a new file per artifact, never an
   in-place edit.
3. **OS-level snapshots/backup** (operator-side, out of scope for the
   codebase). The only posture that protects against deletion. Operators
   who need deletion protection should run btrfs/ZFS snapshots, Timeshift,
   or a periodic `tar` of `~/Documents/zk-data/`.

Because the MCP servers run as the same user, no filesystem permission
scheme can distinguish server writes from user writes — this is why the
posture decision is a trade-off rather than a hard guarantee.

## 0.1 Operational checks

- `bash kask/scripts/check-skill-artifact-hygiene.sh` — project skill source:
  referenced companions only; no runtime residue or misplaced `.j2` templates.
- `bash kask/scripts/check-skill-artifact-hygiene-selftest.sh` — real-tree
  positive control plus temporary negative fixtures. CI discovers it through
  the `check-*-selftest.sh` loop in `.github/workflows/kask-invariants.yml`.
- `bash kask/scripts/audit/zk-data-layout-audit.sh` — read-only report of
  noncanonical top-level entries, direct skill-family files, missing run
  manifests, runtime residue, and empty directories under the effective
  artifacts root. It never moves or deletes. `ZK_DATA_DIR` is a test-only
  override; production resolution follows §1.

## 1. Root

All kask internal data (databases, traces, MCP state, skills, threads) lives under a single data root, resolved by
`hkask_types::agent_paths::resolve_data_dir()`
(`kask/crates/hkask-types/src/agent_paths.rs`):

| Precedence | Path (Linux) |
|---|---|
| 1 | `$HKASK_DATA_DIR` |
| 2 | `$XDG_DATA_HOME/zed-kask` |
| 3 | `$HOME/.local/share/zed-kask` |
| 4 | current working directory (fallback, warns) |

macOS: `~/Library/Application Support/zed-kask`. Windows: `%LOCALAPPDATA%\zed-kask`.

User-facing artifacts (reports, screens, exports, transaction files,
corpus cache files) are stored separately in a visible directory. The
effective editor/agent resolution is `KaskSettings::resolved_artifacts_dir()`:

| Precedence | Source |
|---|---|
| 1 | non-empty `kask.artifacts_dir` setting |
| 2 | `HKASK_ARTIFACTS_DIR` |
| 3 | `hkask_types::agent_paths::resolve_artifacts_dir()` |

The low-level resolver used by step 3 has its own precedence:

| Precedence | Path (Linux) |
|---|---|
| 1 | `HKASK_ARTIFACTS_DIR`, only when absolute or `.`-prefixed |
| 2 | `dirs::document_dir()/zk-data` (`XDG_DOCUMENTS_DIR` or the platform documents directory) |
| 3 | `$HOME/Documents/zk-data` when `document_dir()` is unavailable and `HOME` is set |
| 4 | current working directory + `zk-data` (warns) |

The two roots, the classification rule (databases = hidden infrastructure;
artifact files and outputs = visible `{server}-mcp/` routes), and the
self-healing/protection posture are specified normatively in §0 — this
section only defines the resolution precedence.

`KaskSettings::mcp_env()` emits both `HKASK_DATA_DIR` and
`HKASK_ARTIFACTS_DIR`; `build_mcp_server_env` filters them through each
`BuiltinMcpServer.config_env` allowlist before child launch
(`kask/crates/kask_bridge/src/mcp_servers/env.rs:801-819@filter_config_env_for_server`, allowlists at `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`). Servers therefore
receive only the roots they actually resolve.

## 2. Artifact-class → path mapping

```mermaid
flowchart TD
    R{Artifact classification}
    R -->|database or machine state| D[Hidden data root]
    R -->|user-facing file or export| A[Visible artifacts root]

    D --> AG[agents/{name}/]
    D --> MC[mcp/{server_id}/]
    D --> SK[skills/{name}/]
    D --> TH[threads/threads.db]

    A --> CA[corpus-mcp/cache]
    A --> ME[media-mcp/generated]
    A --> ZO[zotero-mcp/]
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-ARTIFACT-001
verified_date: 2026-12-28
verified_against: kask/crates/hkask-types/src/agent_paths.rs:63-89,120-154,157-229,276-312; kask/crates/kask_bridge/src/mcp_servers/catalog.rs:5-23,28-534
status: VERIFIED
-->

| Artifact class | Root | Subdir pattern | Naming rule | Programmatic contract |
|---|---|---|---|---|
| MCP servers | `{data_dir}` | `mcp/{server_id}/` | `server_id` matches `BUILT_IN_MCP_SERVERS[].id` (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:36@BUILT_IN_MCP_SERVERS`); files named `{purpose}.db` | `mcp_server_db(server_id, purpose)` (`kask/crates/hkask-types/src/agent_paths.rs:169`) or `mcp_server_subdir(server_id, subdir)` (`kask/crates/hkask-types/src/agent_paths.rs:188`) |
| User skills | `{data_dir}` | `skills/{skill_name}/` | `skill_name` sanitized via `sanitize_name()` (`kask/crates/hkask-types/src/agent_paths.rs:237-267`); files: `SKILL.md`, `*.j2` | `resolve_under_data_dir(Path::new("skills/{skill_name}/"))` |
| User agent files | `{data_dir}` | `agents/{agent_name}/` | `agent_name` via `sanitize_name()`; the path helper computes `{agent_name}.db`, but the runtime opens only `agents/curator/curator.db` and `curator-private.db`, not a per-user memory DB | `agent_dir(name)` (`kask/crates/hkask-types/src/agent_paths.rs:159`) + `agent_db(name)` (`kask/crates/hkask-types/src/agent_paths.rs:227`) |
| Archived chat threads | `{data_dir}` | `threads/` | files: `threads.db` (SQLite) | `resolve_under_data_dir(Path::new("threads/threads.db"))` |
| User-facing MCP outputs | `{artifacts_dir}` | `{server}-mcp/{artifact-type}/` | readable purpose names such as `reports`, `cache`, `image-cache`, `generated`, `bundles` | `resolve_under_artifacts_dir(mcp_artifacts_subdir(server_id, artifact_type))` (`kask/crates/hkask-types/src/agent_paths.rs:154-156,211`) |

Zotero subscription bindings are internal machine state, not user-facing
output: `SubscriptionStore::under_data_dir` writes
`{data_dir}/mcp/zotero/subscriptions.json`
(`kask/crates/hkask-zotero/src/subscription.rs:41-49`). Its delta-sync
`staging_dir` is the user-visible output and follows the artifacts route.

## 3. Ownership principle

An artifact lives under the class subdir of the entity that owns it.
Ownership is determined by: **which agent or MCP server produces and
consumes this artifact?**

### Agent model

The system has three agent classes:

1. **User agent** — the human user. Provisioned by `provision_agent`.
   Has an `agents/{username}/` directory for agent-scoped artifacts. The
   former per-user memory DB is not a runtime store: `crates/zed/src/main.rs:1888-1905`
   discards the provisioning DB path and opens `agents/curator/curator.db`
   independently. `agent_paths.rs` may still compute a legacy path shape,
   but no memory subsystem uses it. The user is the sovereign party — all
   kask artifacts ultimately serve the user's agency.

2. **Curator agent** — the system's cybernetic regulator. Hardcoded name
   `"curator"`. Has `agents/curator/curator.db` (memory + regulation +
   escalation). The curator is an in-process agent (`Agent::Curator`,
   D2) that escalates *to the user* rather than acting autonomously.

3. **Corpus/style stores** — tool-supplied corpus DB paths are opened by the
   corpus server and are not provisioned agent directories. This document does
   not assign a future canonical location that the current resolvers do not
   enforce.

The `agent_db(name)` path helper (`kask/crates/hkask-types/src/agent_paths.rs:227`)
computes `{name}.db`. The runtime's live memory stores are the curator's
`agents/curator/curator.db` and `curator-private.db`; the historical per-user
`{username}.db` path is not opened by `crates/zed/src/main.rs` and must not be
documented as a memory location.

### Ownership rules

- If the artifact is owned by an **agent** (user-scoped, identity-bound),
  it lives under `agents/{agent_name}/`.
- If the artifact is owned by an **MCP server** (server-scoped, not
  identity-bound), it lives under `mcp/{server_id}/`.
- If the artifact is owned by the **user** (not server-scoped, not
  agent-scoped — e.g., skills, chat threads), it lives under the flat
  class dir (`skills/`, `threads/`).

Within the owner's subtree, the naming rule is:
- `{purpose}.db` for SQLite databases
- `{purpose}.json` for JSON artifacts
- `{purpose}/` for directories of binary artifacts (e.g., `adapters/`,
  `cache/`, `transactions/`, `sources/`)

The `{purpose}` name must be human-readable and identify what the artifact
is for, not its format.

### Binary artifacts

Binary and file artifacts (cached corpus text, generated media) are owned
by the MCP server that produces them. They are user-facing outputs and live
under the visible artifacts dir at `{server}-mcp/{artifact-type}/`:

| File artifact | Owner | Path |
|---|---|---|
| Corpus cache files | corpus server | `corpus-mcp/cache/` (artifacts dir) |
| Generated media | media server | `media-mcp/generated/` (artifacts dir) |

No training server or runtime model-training store exists. The removed
training server stopped owning or opening `mcp/training/` on 2026-10-17, and
its dormant files were deleted on 2026-10-18. The separate direct-model-edit
instrument does write run-scoped adapter GGUFs through
`gguf_writer::write_f32_gguf` (`kask/crates/dme-harness/src/lora.rs:340-354`).
Those experiment outputs belong under
`{artifacts_dir}/skills/direct-model-edit/{date}-{run}/` with a manifest, not
in a training database or an editor-loaded model directory
(`.agents/skills/direct-model-edit/SKILL.md:327`).

### Agent DBs that MCP servers read

Some agent DBs are read by MCP servers (e.g., the curator's `curator.db`
is read by the curator MCP server). These are **agent artifacts** (owned
by the agent), not MCP-server artifacts. They stay under
`agents/{agent_name}/`. The MCP server reads them via an env-var override
(e.g., `HKASK_CURATOR_DB`) injected by `mcp_env()`, not by resolving
under `mcp/{server_id}/`.

## 4. Naming convention

- **Folders:** human-readable, kebab-case, sanitized via `sanitize_name()`
  (`agent_paths.rs:209-241`). An operator `ls {data_dir}/` sees the four
  class names: `agents/`, `mcp/`, `skills/`, `threads/`.
- **Files:** `{purpose}.db` for databases, `{artifact}.json` for JSON
  artifacts, `SKILL.md` / `*.j2` for skills. The filename
  identifies the artifact's purpose without reading its contents.
- **No opaque IDs at the browse level:** server IDs, tool names, skill names,
  and agent names are all human-readable strings, not UUIDs.

## 5. Shared-vs-parallel decision per class

| Class | Decision | Rationale |
|---|---|---|
| MCP servers | Parallel within class (`mcp/{server_id}/`) | Each server owns distinct DBs and credentials — per-entry `credentials`/`config_env` allowlists on `BUILT_IN_MCP_SERVERS` (`mcp_servers/catalog.rs:28-534@BUILT_IN_MCP_SERVERS`); server-ID segment enables browse-by-server. |
| User skills | Shared (flat `skills/{skill_name}/`) | Skills are user-owned, not server-scoped. The skill tool resolves them through the D28 `GLOBAL_SKILLS_DIR_OVERRIDE` hook (`crates/agent_skills/agent_skills.rs:1314-1324`). |
| User agent files | Shared (flat `agents/{agent_name}/`) | Agents are user-scoped, not server-scoped (`agent_paths.rs:159`). |
| Archived chat threads | Shared (flat `threads/`) | Threads are user chat history, not server-scoped. |

## 6. Archived threads path

**Upstream path (replaced):** `paths::data_dir().join("threads").join("threads.db")`
→ `~/.local/share/zed-kask/threads/threads.db`
(`crates/agent/src/db.rs`).

**Canonical kask path:** `resolve_under_data_dir(Path::new("threads/threads.db"))`
→ `~/.local/share/zed-kask/threads/threads.db`.

Pre-release: no back-compat window. The kask path is always used once
`set_threads_db_path_override` is wired (early in `main.rs`, user-independent).
The `None` arm in `ThreadsDatabase::new` is a defensive fallback for the
pre-wiring window only. No content transformation — the on-disk SQLite
format is unchanged; only the path relocates.

## 7. D-seam discipline

Every new or moved path in this layout is pinned by a test asserting the
location is used (per `.rules` zed-kask integration traps). The layout
helpers are pinned in `hkask-types` itself:
`agent_db_follows_agents_class_layout`,
`mcp_server_db_follows_mcp_class_layout`,
`mcp_server_subdir_handles_empty_and_nested`, and
`all_layout_helpers_resolve_under_one_root`
(`kask/crates/hkask-types/src/agent_paths.rs:347-377`). The archived-
threads migration is D-seam D28: an edit to `crates/agent/src/db.rs`
(upstream file) + `crates/agent/src/agent.rs` (upstream file) +
`crates/zed/src/main.rs` (upstream file), carrying `// zed-kask: D28`
comments and pinned by `test_threads_db_override_hook_round_trips`
(`crates/agent/src/db.rs:1282`), with the override wired at
`crates/zed/src/main.rs:676-678`. The `crates/agent` crate does NOT depend
on `hkask-types` — the path is passed through a global
`Mutex<Option<PathBuf>>` hook (`set_threads_db_path_override`,
`crates/agent/src/agent.rs:3139`), preserving the §13.1 invariant that
upstream crates don't depend on kask crates.
