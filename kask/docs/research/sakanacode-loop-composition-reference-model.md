---
title: "SakanaCode — Agent-to-Model Loop Composition Reference Model"
audience: [architects, developers, agents]
last_updated: 2026-12-29
version: "0.2.0"
status: "Active"
domain: "Composition"
mds_categories: [composition, trust]
---

# SakanaCode — Agent-to-Model Loop Composition Reference Model

Reference model origin: **SakanaCode** (https://github.com/SakanaAI/SakanaCode),
Apache-2.0 (its `LICENSE`), studied at commit
`f6c0b241f203d505901baf38079b37bab2cdf048` (depth-1 clone, 2026-12-14; user
guide `docs/USER_GUIDE.md`). Copyright 2026 Sakana AI K.K. The origin work
self-labels as "Experimental Software" (README); the composition studied here
is what the code is, and it is strong.

Stands in for: the agent-to-model interaction loop composition for zed-kask's
Curator harness — how the turn loop, per-leg hooks, tool dispatch, steering,
and audit receipts are wired across agent, model, tools, and human gates.
Elevated to **design authority** by operator ruling 2026-12-14 ("SakanaCode
should be treated as a design authority and reference model"). This document is
operator-authored (this project) and grounds every load-bearing claim in the
origin work's `file:line`; it quotes the origin only in short attributed
excerpts. Origin citations are relative to the origin tree; `apply.rs`, whose
basename has no local twin, is cited as a pinned permalink so the local
docs-citation gate does not read it as a dead local path. This document supersedes the recorded reference-model gap
(`unanchored_in_zk_ref_open` for agent-loop composition, 2026-12-14).

## 1. Authority status and scope

The authority covers **loop composition**: the shape of the turn loop, the
completeness of the per-leg sensing vocabulary, per-leg audit receipts, the
steering/queue model, and the driver/host split. It does not override host-side
safety enforcement — the authority itself keeps policy host-side — and it does
not settle zed-kask-specific capability choices (those need local evidence).
Conformance to this model means: a deviation from it needs justification;
adoption of its patterns needs only the ruling.

## 2. Reference architecture: host owns state, components compose the loop

Four roles, each a separate contract surface (all citations from the commit
above):

- **Host (`Session`)** — owns the event loop, conversation store, sandbox
  policy, steering mailbox, and per-leg middleware invocation:
  `core/src/session.rs`. The host is the deep module: `call_llm`
  (`session.rs:1221`) and `call_tool` (`session.rs:1299`) hide streaming,
  middleware, output caps, and policy from the loop driver.
- **Engine** — the loop driver itself, a *swappable component*:
  `core/wit/engine/engine.wit` (`handle-submission` world). The builtin
  implementation is `core/src/engine/builtin.rs`; the dispatch is
  `EngineImpl::Builtin | Wasm` (`core/src/engine.rs:37-171`, `main_loop:112`).
- **Middleware** — per-leg event components:
  `core/wit/middleware/middleware.wit` (`handle` over an event envelope; host
  primitives `simple-call-llm`, `get-state`/`set-state`); reducer plumbing
  `core/src/middleware/runtime.rs:389-578`; per-session persisted state
  (`runtime.rs:42-62`).
- **Tools** — policy-confined components: `core/wit/tool/tool.wit`. The host
  mediates destructive operations: "Deletion goes through the host so every
  destructive operation is policy-checked host-side — the host does not rely
  on the module's own scope check" (`tool.wit`, `remove-file` doc).

The **tiny-driver-over-deep-host** pattern is the core structural lesson: the
builtin turn loop is ~50 lines (`builtin.rs:81-122`) — per iteration: drain
steering, check compaction, call the model, record, and either end the turn or
run the tool batch in parallel — with all complexity behind `Session`.

## 3. The loop-composition model

Working four-leg cycle (sense → compare-against-set-point → act → re-sense;
the project's task-anchored definition; `derived:cybernetic_feedback_loop`
resolves on the derived rung):

| Leg | SakanaCode behavior | Anchor |
|-----|---------------------|--------|
| Turn-start sense | `turn_start` event to all middleware: input + history count | `middleware/types.rs:66`; fired `session.rs:998` |
| Pre-request compare+act | `reduce_model_request`: middleware may rewrite messages/tools or short-circuit the model call; actions size-capped (`MAX_REWRITE_BYTES`), priority-ordered, audited | `session.rs:1230`; [apply.rs L26–L135](https://github.com/SakanaAI/SakanaCode/blob/f6c0b241f203d505901baf38079b37bab2cdf048/core/src/middleware/apply.rs#L26-L135) |
| Model call | `client.stream`; usage recorded; `ContextWindowExceeded` marks the compact limit full | `session.rs:~1250-1270` |
| Post-response sense | `reduce_model_response`: reply rewrite, audited | `session.rs:1278` |
| Tool before/after | `reduce_tool_before` can block (gate audit); `reduce_tool_after` rewrites result+media with the host's own edits run inside the pass; per-edit actor log (`ToolResultEdit`) | `session.rs:1308`, `session.rs:1363`; `types.rs:141-180` |
| Turn-end sense | `turn_end` carries final reply + context tokens + **cumulative usage**; `turn_cancel` is a distinct event | `types.rs:75-100`; `session.rs:1012`, `session.rs:767` |
| Steering (human gate) | Steering mailbox drained at the top of **every** iteration; pending mail keeps the turn open; queue is the default and steering is an explicit per-message opt-in | `builtin.rs:84-86`, `builtin.rs:106-110`; `session.rs:1193`, `session.rs:675`; `builtin.rs:20-27` |
| Audit receipts | Every middleware **action** (applied/rejected) is stamped into a per-point audit appended to the durable session transcript | `session.rs:346-353` (`record_middleware` → `Record::middleware`); `middleware/audit.rs` |

Boundedness: the builtin loop has **no per-turn model-request cap** (it runs
until no tool calls and an empty mailbox). zed-kask's
`MAX_MODEL_REQUESTS_PER_TURN = 200` is the stronger local invariant and is kept.

## 4. zed-kask conformance (comparative study, 2026-12-14)

Adopted (steps 1-3 implemented in `7c45f74334`; step 4 implemented 2026-12-15 in `d9d8886683`..`f5c52e95f6`):

1. Complete the hook vocabulary by **deleting** the never-invoked
   `AfterModelResponse` leg (declared-only vocabulary is a fidelity defect —
   the reference fires every declared leg).
2. Audit **actions only**; a hook veto gets an attribution receipt at its
   consumption site (the reference stamps applied/rejected actions to the
   transcript; continues are the silent default).
3. Turn-end sensing carries **usage + end state** and covers cancellations;
   the completed-only drift policy is an explicit hook-side rule (the reference
   has a distinct `turn_cancel`; its `turn_end` carries cumulative usage).
4. (Implemented 2026-12-15, commits `d9d8886683`..`f5c52e95f6`)
   Extract the turn-loop driver — the tiny-driver-over-deep-host shape —
   into `crates/agent/src/turn_loop.rs`: the `run_turn` driver plus eight
   named legs (`preflight_delegation`, `compact_if_needed`,
   `resolve_model_and_request`, `inject_request_context`,
   `stream_completion_events`, `handle_refusal_fallback`,
   `process_tool_results`, `handle_request_error`). No trait: the
   authority's own shape is a concrete host (`Arc<Session>`), and the
   essentialist ESS-1 binding condition resolved the same way — per-leg
   functions over `WeakEntity<Thread>` are directly testable without a
   substitutable host. Every leg was a structure-only commit with the
   full agent suite serial-green between commits and unchanged
   assertions; the D36 source-structure pin moved with its arm.

Rejected **under the authority** (evidence-backed deviations):

- Swappable engine / per-project hook activation: the authority keeps policy
  host-side; zed-kask's private-inference gate, delegation budgets, and IFC
  must stay host-enforced. Adopting the swappability surface would have been
  the deviation (`tool.wit` precedent above).
- The steering mailbox: the reference ships it as opt-in, never default; the
  operator's lived disturbance class is stop-then-redirect (operator ruling
  2026-12-14: in-turn composed redirects are not a real human capability at
  agent speed). Rejected on local evidence, consistent with the reference's
  queue-first default.

## 5. Citation index (origin commit `f6c0b241`)

`engine.wit` (handle-submission world, host primitives incl. `call-llm`,
`call-tool`, `queue-input`, `start-steering`, `drain-mailbox`,
`try-close-mailbox`); `middleware.wit`; `tool.wit`;
`core/src/engine.rs:37-171`; `core/src/engine/builtin.rs:12-122`;
`core/src/session.rs:346,558,620,675,767,998,1012,1193,1221,1230,1278,1299,1308,1363`;
`core/src/middleware/types.rs:66,75,91,107,116,124,141`;
[core/src/middleware/apply.rs L26](https://github.com/SakanaAI/SakanaCode/blob/f6c0b241f203d505901baf38079b37bab2cdf048/core/src/middleware/apply.rs#L26);
`core/src/middleware/runtime.rs:42-62,159,389`;
`std_modules/output_limit/src/lib.rs` (tool-result cap announced in-band);
`docs/USER_GUIDE.md` (Steer vs Queue, permission modes, `--engine` flag,
`[runtime.middleware_activation]`).

Study artifacts (2026-12-14 session): comparative codegraphs, DM-1/EssS-1
gate receipts, and the loop-property analyses under
`/tmp/sakanacode-curator-study/` (session-scoped; this document is the durable
distillation).
