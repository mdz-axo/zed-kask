# hkask-mcp-kata-kanban

Kata-Kanban workflow coordination MCP server — task management with WIP limits, authenticated self-claim, kata prompts, and Regulation observability.

## Tools

Twenty-nine registered tools (pinned against the live `tool_router()` by
`tool_surface_is_exactly_29_registered_tools` in `src/hkask_mcp_kata_kanban.rs`).

### Board management
| Tool | Description |
|------|-------------|
| `kanban_board_create` | Create a new kanban board with optional custom columns; `done_requires_verification` gates Done behind `kanban_task_verify` (always stamped for the reserved "Gemba walk" name; the retired legacy name is refused with a teaching error) |
| `kanban_board_list` | List all kanban boards owned by the caller, with the change counter; a board row that fails to decode is reported in `undecodable_boards`; a board whose Done column is reachable only through `kanban_task_verify` carries `done_requires_verification: true` |
| `kanban_board_update` | Rename a kanban board (owner only); the name is the board's addressing key |
| `kanban_board_delete` | Delete a kanban board and all its tasks |
| `kanban_board_export` | Export a kanban board as mermaid kanban markdown |
| `kanban_board_import` | Import current-format mermaid kanban markdown as one atomic board aggregate; every section requires explicit `%% kanban column status: <wire-status>` metadata. Refused, with nothing created, when a column lists more tasks than the WIP limit it declares or a task title is blank |
| `kanban_board_export_nip100` | Export an opted-in board and its eligible tasks as unsigned Kanbanstr NIP-100 (`kind: 30301` Board + `kind: 30302` Card) events behind the privacy/path leak gate |
| `kanban_board_import_nip100` | Cryptographically verify and import signed Kanbanstr NIP-100 (`kind: 30301` + `kind: 30302`) JSON events as a local `ReadOnlyMirror` board |

### Task CRUD
| Tool | Description |
|------|-------------|
| `kanban_task_create` | Create a new task on a kanban board; `advances` cites the goal criteria the task serves (validated against the goal, captured as documentation) |
| `kanban_task_update` | Update editable fields on a task (title, description, criteria, priority, labels, `advances` citations); only the task owner can edit |
| `kanban_task_list` | List tasks on a kanban board, optionally filtered by status; `view=compact` returns token-frugal one-struct summaries with Done capped at 20 and operator-reserved tasks skipped, both disclosed by count |
| `kanban_task_move` | Move a task to a new column (status transition); on verification-gated boards (e.g. the Gemba walk board), Done is reachable only via `kanban_task_verify` |
| `kanban_task_assign` | Claim an unassigned task as the authenticated caller (no arbitrary-agent assignment; the caller's identity is the assignee) |
| `kanban_task_claim_next` | Pull the next claimable task: one transaction assigns the caller and moves the oldest unassigned Ready task to In Progress, skipping operator-reserved tasks and honoring the In Progress WIP limit (replay-protected by an optional idempotency key) |
| `kanban_task_verify` | Record caller-supplied task-owner verification evidence for a Review task and move it to Done (criteria guide work but do not gate completion). The evidence is not a native human acceptance; goal closure carries that authority separately. |
| `kanban_task_reopen` | Reopen a completed task (Done → InProgress); refused when In Progress is at its WIP limit or the board has no In Progress column |
| `kanban_task_delete` | Delete a task and its board index entry (task owner only) |
| `kanban_task_unassign` | Remove a task's assignee (task owner only) |

Task mutations transform the current stored task inside the existing
`HMemStore::update_value_atomic` transaction, rather than replacing an earlier
snapshot. Independent changes (including comments, status, deliverables,
assignment, editable fields, verification, reopening and spawn configuration)
preserve one another. Task authorization and lifecycle checks use the current
value; a deleted task returns not-found instead of being recreated. Conflicting
scalar edits follow commit order, and transitions invalidated by an earlier
commit are rejected. Task/index identity is unchanged.

WIP admission runs inside the task transaction: the sibling-task count is read
through the same `IMMEDIATE` transaction that commits the move
(`update_value_atomic_with_reads`), so two concurrent movers into a full column
cannot both pass the count. An indexed task row that is missing or fails to
decode is surfaced — listings report it (`undecodable_tasks`), and the WIP
admission refuses the move naming the row, because an unreadable row can only
undercount and undercounting over-admits. Goal-citation lookups remain outside
the task transaction (a nested pool acquisition would deadlock the connection
the transaction already holds).

### Goals

Goals are verification-primary canonical records: original explicit criteria,
stable criterion IDs, a specification digest, and append-only histories. Work
closure (accomplished/stop) and human outcome (achieved/not achieved/unknown)
are distinct from worker progress and independent criterion assessment.

| Tool | Description |
|------|-------------|
| `kanban_goal_create` | Declare 1–4 explicit criteria and their source; optionally freeze a prospective forecast |
| `kanban_goal_judge` | Check a worker verdict against the frozen criteria (exact criterion coverage; done requires every criterion passed). The verdict is validated, not stored: the goal, its revision and its recall record are unchanged (read-only) |
| `kanban_goal_get` | Complete caller-owned specification and lifecycle history (assessor artifact bytes elided unless `include_evidence: true`) |
| `kanban_goal_list` | Compact rows by default (id, truncated text, derived state, counts envelope); `view="full"` for full records with artifact bytes elided; `status=open\|closed` filter; `limit` (default 100, overflow disclosed) |

Human closure and corrections are **native-only**; worker actor strings never
grant human authority. The service owns assessment claim/expiry/conditional
finalization behind one operation, rather than exposing a worker subprotocol.
Exact consented local-file contents or failure receipts are frozen before a
fresh blinded assessment. No fetched evidence means Unknown without inference;
support/contradiction must cite fetched digest-matched IDs. Failures retry
without reopening human closure.

Forecasts are optional and prospectively frozen. Only human acceptance resolves
them; there are no scheduled file-digest or arbitrary machine resolvers. Original
closure time must fall inside the declared horizon/deadline window. Corrections
relabel that event without moving its time. Unknown is unscored; baseline loss
zero has undefined skill. Human and assessor labels remain separate.

Recall has one current memory per goal, atomically published with its vector
using existing semantic write/revision facilities. A current revision and last
indexed revision replace full-snapshot logs and per-event receipts. Publication
and acknowledgment are protected by the canonical revision transaction; failed
acknowledgment retries after restart without appending another memory record.
Delivery never deletes canonical history.

Only schema version 3 is accepted. `goal_list(owner)` returns `Vec<Goal>` after
filtering caller ownership before decoding; the host scan returns owner-grouped
vectors. Invalid current records and query failures remain visible errors, not
omitted rows or a separate rejection channel. Obsolete goal rows and projections
are discarded by an explicit one-time reset, with no runtime migration, archive,
or backward compatibility contract. No reset execution is claimed here.
See [the exact ownership boundary](GOAL_INTERFACE.md).

### Communication
| Tool | Description |
|------|-------------|
| `kanban_task_comment` | Add a comment to a task (feedback thread for subagent↔agent communication) |
| `kanban_task_comments_since` | Fetch task comments starting from an index; `total_count` is the task's comment count, the next cursor |
| `kanban_task_add_deliverable` | Attach a deliverable (file path or URL) to a task as work output |

### Kata prompts
| Tool | Description |
|------|-------------|
| `kanban_task_kata_prompt` | Return the task's current state framed for one kata stage, with a pointer to the `kata-improvement` skill that holds the method; `stage` selects `coaching`, `improvement`, or `practice` (`sub_problem` required for `practice`). Read-only |
| `kanban_task_kata_record` | Record durable kata state (a non-empty target condition, the focus obstacle, last experiment with prediction and outcome) — the prompt reads it back, so a new session continues the routine instead of restarting from zero. `focus_obstacle`: omit to keep, `null` to clear |

### Agent spawning
| Tool | Description |
|------|-------------|
| `kanban_task_spawn` | Queue a worktree-isolated subagent thread for a task (task owner only; needs the editor's IPC bridge and the `host/create_worktree_thread` grant for this server under `kask.mcp.delegated_tools`, refused `permission_denied` without it). `delegated_skills` are named in the child's prompt. The task gets a comment only once the thread is queued |

## Closed vocabularies

Status (`backlog`, `ready`, `in_progress`, `review`, `done`), listing view
(`full`, `compact`), priority (`low`, `medium`, `high`, `critical`, or an empty
string to clear), kata stage (`coaching`, `improvement`, `practice`) and goal
verdict (`done`, `continue`, `blocked`) are strings whose accepted values each
tool's input schema enumerates. Padding, wrapping quotes and case are
tolerated; any other value is refused as `invalid_argument` naming the set.

## Who may read and write

Mutations check the caller. Task changes need the task's owner or assignee;
delete, verify, reopen, unassign, update and spawn need the owner. Board
rename, delete and export need the board's owner. Goals are owner-scoped
throughout.

Task reads do **not** check the caller, and neither does creating a task on a
board: `kanban_task_list`, `kanban_task_comments_since`,
`kanban_task_kata_prompt` and `kanban_task_create` answer any caller who holds
the id. This is deliberate (operator ruling 2026-11-11) and pinned by
`task_reads_and_task_creation_are_open_to_any_caller`.

In production the distinction is moot: the bridge passes `HKASK_WEBID` only to
the curator server, so this server runs as one fixed identity and every caller
is the owner of everything. What separates the operator's tasks from an
agent's is the operator-reserved marker, not ownership. If callers are ever
given distinct identities, the four tools above are where one caller could
read or add to another's board, and this section is the place to revisit.

## Configuration

| Variable | Description |
|----------|-------------|
| `HKASK_KANBAN_DB` | Kanban database file (defaults to `{kask_data_dir}/mcp/kata-kanban/kanban.db`) |
| `HKASK_DB_PASSPHRASE` | SQLCipher encryption passphrase |

## Regulation Spans

All tools emit `reg.tool.*` spans through the MCP framework. Domain spans:
`reg.kata` (kata prompt generation and kata-state recording,
`src/kanban/service_impl/kata.rs`) and `hkask.kanban` (board/task lifecycle
mutations — `board_created`, `board_renamed`, `board_imported`,
`task_created`, `task_moved`, `task_assigned`, `task_verified`,
`src/kanban/service_impl/service.rs`).

## Quick Start

```bash
# The server starts automatically with the zed-kask editor
# Or standalone:
hkask-mcp-kata-kanban
```
