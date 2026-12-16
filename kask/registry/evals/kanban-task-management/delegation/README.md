# Bounded Delegation Evals

**Status:** Phase 1 eval surface plus Phase 2A native pre-spawn approval and the Phase 2B first-slice delegation ledger
**Date:** 2026-12-14

This directory contains the approved bounded-delegation schemas and conformance oracles for `kanban-task-management`.

## Approved model

- Durable teams require a confirmed goal, board, and task cards before spawning.
- Short-lived, low-consequence subtasks with no shared state may use a delegation contract and receipt without a board.
- The operator approves the overall envelope and consequential checkpoints; the Curator handles routine decisions inside that envelope.
- `delegation-approval-v1` binds native human approvals to the exact contract, board, task, checkpoint or resume request, management mode, and native-host receipt.
- Board status is not delegation state or goal closure. Worker `ok` is not verification, and WoN assessment is not settlement.
- Nostr/WoN is a separate adapter decision after local conformance and operator approval.

## Contents

- `delegation-contract.schema.json` — immutable task, authority, resources, checkpoints, evidence, recovery, and closure policy.
- `delegation-receipt.schema.json` — digest-bound event ledger, evidence, assessments, and derived verdict.
- `delegation-approval.schema.json` — native approval receipt and its contract/board/task bindings.
- `approval-envelope.example.json` and `approval-checkpoint.example.json` — schema-valid approval examples.
- `stage-a/` — static schema and semantic conformance fixtures.
- `stage-b/` — deterministic vulnerable/controlled anomaly simulator and Rust tests.

## Run

From the repository root:

```bash
bash kask/registry/evals/kanban-task-management/delegation/stage-a/run-stage-a.sh
bash kask/registry/evals/kanban-task-management/delegation/stage-b/run-stage-b.sh
jsonschema -V Draft202012Validator --base-uri file://$PWD/kask/registry/evals/kanban-task-management/delegation/delegation-approval.schema.json -i kask/registry/evals/kanban-task-management/delegation/approval-envelope.example.json -i kask/registry/evals/kanban-task-management/delegation/approval-checkpoint.example.json kask/registry/evals/kanban-task-management/delegation/delegation-approval.schema.json
```

Expected results:

- Stage A: 40/40 cases.
- Stage B: 15/15 scenarios and 4/4 Rust tests.
- Both approval examples validate.

## Boundaries

These are fixture and reference-model checks, not live-workload validation. Phase 2A adds shared contract/approval types and native pre-spawn approval: verified task/goal binding, envelope plus co-managed assignment decisions, exact delegate matching, parent-bounded tool ceilings, and approved-bundle persistence in `SubagentContext`. The Phase 2B first two slices add optional approval/checkpoint validity fields, an additive delegation execution/approval ledger in the agent `threads.db`, and an execution-key claim so an idempotent retry returns the existing child instead of creating a duplicate. S3 adds runtime enforcement: only introspectable file/fetch/`ask_user` builtins are admitted (terminal, MCP, glob-search, and LSP/code-action tools are refused before child creation), read/write roots are canonicalized at the tool boundary, `fetch` is constrained to the approved host allowlist at the initial URL and every redirect, and action/turn/output/retry/wall-clock budgets are enforced against the durable execution row. Before-tool and before-completion checkpoints require native human decisions and persist suspend/terminate timeout outcomes. A manual checkpoint is requested through `ask_user`, which the contract must grant, so the native checkpoint decision precedes the question itself; the additive `delegation_actions` table and serde-defaulted execution fields need no SQL migration. Resume, same-digest renewal/expiry, native revocation, successor supersession, and the queryable receipt ledger are implemented. Native-thread calls verify task/goal ownership against the trusted `GoalHost.execution_owner`, because per-session native-thread WebIDs cannot own durable work; external/foreign actors are checked directly and fail closed. ActionChoice prompts require clicking an explicit offered option; permission keybindings are intentionally not bound. Production board changes, live agents, Stage C, Nostr/WoN, and real-workload efficacy claims remain outside the approved scope.
