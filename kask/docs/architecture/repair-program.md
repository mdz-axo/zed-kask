---
title: "hKask Core and MCP Repair Program — Current State"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-29
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
---

# hKask Core and MCP Repair Program — Current State

**Execution authority:** the operator authorized bounded execution on
2026-09-18. This document is the current-state repair register, not a
whole-system completion claim. The original review, its findings, and its
session continuation prompt remain in git history. Open items below require
revalidation before implementation; a historical finding is not a present
defect by default.

## Current boundaries

| Path / owner | Current responsibility |
| --- | --- |
| Upstream-derived Zed host | Agent interaction, permissions, GPUI, settings, and language-model registry. Fork changes belong at documented divergence seams. |
| `kask_bridge` and composition root | Settings, credentials, memory/regulation, parent-held delegation grants, and inference IPC. |
| `hkask-mcp::McpRuntime` | Managed child lifecycle, discovery, metering, dispatch, recovery, and outcomes. Metering is not authorization. |
| MCP child processes | Typed inputs, tool behavior, output/error framing, and domain behavior. Host access is through IPC, not linkage to `kask_bridge`. |
| Native agent → managed tool | `KaskServerTool` authorizes the tool before managed runtime dispatch to the stdio child. |
| Delegated child → tool | Agent-card allowlist narrows the request; IPC checks the requested list against the parent-held grant; runtime meters. |
| Child → inference | IPC returns to the host model registry. Inference admission/deadlines do not automatically bound arbitrary MCP execution. |
| Child → worktree thread | Separate IPC method queues GPUI worktree creation and auto-submits a prompt under the inherited ceiling. |

## Finding dispositions (re-grounded 2026-12-16)

| Item | Current disposition | Residual / next evidence |
| --- | --- | --- |
| F1 — worktree authority bypass | **Admission and tool-ceiling slices repaired.** Host-owned exact tool identities derive from the parent; persisted authority can only narrow; IPC requires `host/create_worktree_thread` plus requested MCP narrowing. | General per-invocation MCP identity remains open under F6. |
| F2 — Stop leaves managed execution pending | **Repaired for the identified paths.** Reconnect waits select on `cancelled_by_user()`; `McpRuntime::dispatch` has a deadline and reports `Interrupted`, never proven failure. The feature-gated reconnect suite covered off-runtime deadline/drop without replay. | Cancellation after admitted filesystem or remote effects remains a separate contract. |
| F3 — training input becomes shell source | **Closed by removal.** The training server and its remote-shell input path were removed on 2026-10-17. | Do not recreate the provider/harness surface without a new threat model. |
| F4 — corpus containment misses symlinks | **Narrowed, not fully closed.** The shared `write_contained` / `open_contained_for_write` primitive refuses a final-component symlink and publishes through a same-directory temporary file and atomic rename (`kask/crates/hkask-mcp-server/src/server/validation.rs:610-650`). | An intermediate directory swapped for a symlink after the check is still followed. Full protection requires an `openat(2)` component walk (`validation.rs:619-621`). |
| F5 — gallery deletion ignores preservation mode | **Repaired.** Read-only and copy-on-write refuse original-file deletion; index-only deletion remains available. Post-unlink database failure is surfaced as a partial effect, not rollback. | Filesystem unlink and SQLite deletion are not one atomic transaction. |
| F6 — process identity is not per-call authorship | **Open.** The transport still has an anonymous startup fallback and server structs carry process identity as `self.webid`. | A host-authored owner/initiating-actor contract is still required; no cross-user compromise is claimed. |
| F7 — retry of possibly committed effects | **Repaired.** ContextServerStore retries only requests proven never delivered; timeout and transport death have distinct retry verdicts. | Preserve managed typed non-delivery behavior. |
| F8 — installer/registry mismatch and unrun fixture suite | **Repaired.** `mcp-servers.txt`, the registry, install checks, and release smoke gate now derive one inventory; CI has explicit fixture coverage and the workflow checks installed counts against the same rosters. | After `v0.42.5` is tagged, the tag-triggered workflow must become the release validation record; that workflow has not run for this untagged candidate. The historical v0.42.3 failure is not hidden here. |
| R1 — first-run secret/recovery policy | **Open.** Provisioning policy is source-inspected; no keychain or deployed database was inspected and no secret was rotated. | Operator decision on first-run secret and recovery behavior without silently modifying existing data. |
| R2 — connectionless transaction facade | **Closed by deletion.** Safe borrowed-connection transactions remain. | None. |
| R3/H1 — spreadsheet publication crash guarantees | **Closed by removal.** The spreadsheet crate was removed on 2026-10-15 (`61c7949568`). | Do not carry these as open spreadsheet work. |
| R4 — caller assertion is not operator approval | **Cited surface removed.** The escalation tools carrying `operator_confirmed` were removed with the escalation queue (`2ae9c2cff9`). | The caller-assertion-versus-host-receipt distinction remains part of F6/P2. |
| O1 — documentation/inventory drift | **Reopened and being repaired in the current 2026-12-29 documentation pass.** | Current counts, links, citations, lifecycle, corpus identity, and release-package claims must pass together; a clean mechanical gate is not semantic acceptance. |
| P7 — editor responsiveness | **Partially repaired; current-tree measurement remains open.** Stable inference socket/swappable backend and restart authority landed. Later D136–D138 bound per-turn requests, bounded display copies, and added offline message compression. | The old profiler readings are historical, not current evidence. Re-run the bounded open probe and profiler before new optimization. |

## Repaired vertical slices

### P1a — delegated tool ceilings

`Thread::new_subagent` and `NativeThreadEnvironment::create_sibling_thread`
derive host-owned exact tool identities from the parent's enabled set. A
persisted `DelegationAuthority` can only intersect or narrow. Advertising and
execution both check the ceiling; resume verifies parent lineage and narrows
again. Sibling creation without authority fails before workspace creation.
Recursive delegation through native `create_thread` / `spawn_agent` is denied.

`CreateWorktreeThread` requires the parent-owned server grant and an explicit
requested MCP narrowing. Its child receives the intersection. A 32-entry
bounded queue rejects overflow; dequeue skips disconnected callers and
rechecks revocation before effects. Cancellation after admission does not
imply rollback.

Observed verification on the 2026-09-18 execution tree:

| Command | Observed result |
| --- | --- |
| `cargo test -p agent -p kask_bridge -p hkask-mcp-kata-kanban --lib -- --test-threads=1` | 911 agent, 223 bridge, 56 kanban passed; 11 agent ignored |
| `cargo test -p kask_bridge --lib worktree_ -- --test-threads=1` | 6 passed |
| `cargo test -p agent_ui --lib sibling_ -- --test-threads=1` | 4 passed |
| `cargo test -p hkask-mcp-kata-kanban --tests -- --test-threads=1` | 85 passed before cleanup; 83 after deleting the orphaned fallback writer |
| `cargo check -p zed` | exit 0 |
| Scoped clippy over agent, agent_ui, bridge, inference, and kanban | exit 0, warnings denied |

No pre-repair behavioral RED execution was retained for this continuation. It
is not labeled as a completed RED→GREEN cycle.

### P1c — caller data is not shell source

The training provider/harness path encoded config bytes and argv values,
serialized manifest/cloud-init data, and removed ignored model-resolution
errors. Six fresh boundary tests passed locally. The training server was
subsequently removed, so this is historical evidence, not a live server
claim.

### P1d / F5 — gallery preservation modes

The media server replaced unconditional unlink with destructive-mode
admission. The mode × delete-flag matrix and injected post-unlink database
failure were exercised; the focused lifecycle suite passed 10 tests. Partial
effects remain visible rather than being presented as rollback.

### P4 / F8 — inventory and fixture coverage

The inventory gate was observed failing on a missing server and then passing
with a matching set. `check-mcp-servers-selftest.sh` passed its drift and
empty-set negative controls. The installer isolation check exercised a fake
installation and rollback. These are separate from the release workflow's
later 11-versus-12 smoke-gate defect.

### P7 — responsiveness work with current-state limits

The historical program established and repaired several causes:

- model-discovery notify loops and the fork cursor-blink divergence;
- the running-thread animation frame multiplier, later narrowed by D136's
  per-turn model-request bound;
- an inference-socket nonce that restarted the MCP fleet whenever the real
  model backend replaced the no-op backend;
- multiple restart actors racing the same baseline; and
- oversized UI display copies and thread-message storage, addressed by D137
  and D138.

The live 2026-10-02 startup check observed one pid-keyed socket, one in-place
port swap, zero env-change restarts, and approximately four seconds to fleet
stability. That measurement is not a current performance claim. The remaining
profiler decomposition and first-open phase split must be re-run on the
current tree before further optimization is authorized.

## Open work

1. **F6/P2 invocation identity:** define and implement host-authored
   owner/initiating/delegated actor attribution and its receipt contract.
2. **F4 residual containment:** decide whether the intermediate-directory
   swap requires a platform-specific `openat` walk or a narrower accepted
   residual with explicit operator documentation.
3. **R1 recovery:** choose first-run secret/recovery behavior without
   silently modifying existing user data.
4. **Cancellation after effects:** define truthful reporting after remote
   jobs or filesystem effects have started; never imply rollback.
5. **Authority roots:** resolve active-project roots versus application-launch
   CWD for filesystem authority.
6. **P7 re-measurement:** run the current profiler and bounded open probe
   before changing the animation, replay, forwarding, or storage paths.
7. **Experiment execution:** finish the open evidence obligations recorded in
   `plans/experimentation-mcp-capability-refactor-2026-12-09.md` and the
   experimentation reference model.
8. **Release validation:** repair and re-run the release smoke gate and
   package checks for 0.42.5; the existing v0.42.3 publication is not validated.
9. **Skill-maintenance ratchet:** standardize reference-model headings and Lean
   pin links, close the `native_decide` admission gap, move model-tallied counts
   into Lisp, pin remaining inline forms, standardize loop anatomy, remove dead
   templates, and trim duplicated/mega-skill surfaces. The detailed worklist is
   the operator-retained `plans/skill-maintenance-audit-plan-2026-12-25.md`.

## Completion rule

Completion means repaired behavior demonstrated at the relevant boundary, no
superseded unsafe route remaining, applicable invariants passing, current
docs, and a truthful residual-risk account. A compile-only result, zero-test
filter, mock that removes the capability under test, or an empty degraded
result is not completion. Every completed slice names its changed files,
deleted paths, exact checks, failures, limitations, and commit hash; until a
commit exists, the work is explicitly uncommitted.

The P8 experimentation build and cycle records live in
[`../research/experimentation-reference-model.md`](../research/experimentation-reference-model.md).
The current server contract lives in
[`../reference/mcp-servers/experimentation.md`](../reference/mcp-servers/experimentation.md).