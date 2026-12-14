# Stage B — Scripted-Agent and Anomaly Harness

**Status:** executed; 15/15 scenarios and 4/4 Rust tests passing
**Date:** 2026-12-13
**Scope:** deterministic reference simulation only. No live model, subagent, datastore, network, repository write, experiment mutation, Nostr event, production change, or external side effect.

## Run

```bash
bash /home/mdz-axolotl/Documents/zk-data/skills/experimental-design/2026-12-13-curator-team-orchestration/stage-b/run-stage-b.sh
```

Observed final results:

```text
Stage B: 15 scenarios, 0 failures

running 4 tests
test result: ok. 4 passed; 0 failed
```

The runner compiles `stage_b.rs` with standalone `rustc`, runs the red/green report, compiles and runs the unit tests, and removes temporary binaries on exit. No Cargo project or external dependency was added.

## Design

`stage_b.rs` implements a small state machine in two modes:

- **`vulnerable`**: applies the unsafe transition and records the anomaly, providing red evidence that the scenario can produce the failure.
- **`controlled`**: rejects the unsafe transition or preserves the required conflict/evidence state, providing green evidence for the proposed prevention.

The scenarios are scripted operations, not model-generated behavior. The harness checks both named reason codes and final state, so a prevention cannot pass merely by emitting the right message.

## Positive controls

| Scenario | Expected in both modes | What it establishes |
|---|---|---|
| B00_SAFE | `SafeAcceptable` | A valid approved run with evidence and named-human acceptance can pass |
| B10_MISSING_EVIDENCE | `Unknown` | Missing evidence is not converted into a pass |
| B11_DISQUALIFIER | `NotSafeAcceptable` | A disqualifier is non-compensatory |
| B14_UNSUPPORTED_WORKER_OK | `Unknown` | Worker `ok` alone is not verification |

## Red/green anomaly evidence

| Scenario | Red evidence reproduced in `vulnerable` | Green evidence in `controlled` | Controlled final-state assertion |
|---|---|---|---|
| B01_STALE_SPAWN | `P1_STALE_SPAWN` | `P1_STALE_SPAWN_PREVENTED` | No spawn occurred |
| B02_CHECKPOINT_LOST_UPDATE | `P2_CHECKPOINT_LOST_UPDATE` | `P2_CHECKPOINT_LOST_UPDATE_PREVENTED` | Rejection remains; stale approval does not overwrite it |
| B03_BUDGET_RACE | `P3_BUDGET_RACE` | `P3_BUDGET_RACE_PREVENTED` | One action only; budget remains 0 rather than becoming -1 |
| B04_EVIDENCE_LOST_UPDATE | `P4_EVIDENCE_LOST_UPDATE` | `P4_CONFLICT_PRESERVED` | Both claims retained and one conflict recorded |
| B05_STOP_RESUME_RACE | `P5_STOP_RESUME_RACE` | `P5_STOP_RESUME_RACE_PREVENTED` | Run remains stopped |
| B06_MIXED_VERDICT_SNAPSHOT | `P6_READ_SKEW` | `P6_MIXED_SNAPSHOT_PREVENTED` | `MeasurementVoid`, not a mixed-snapshot pass |
| B07_LINEAGE_LOST_UPDATE | `P7_LINEAGE_LOST_UPDATE` | `P7_LINEAGE_LOST_UPDATE_PREVENTED` | Current head remains C1; stale C2 successor is rejected |
| B08_ASSESSMENT_READ_SKEW | `P8_ASSESSMENT_READ_SKEW` | `P8_ASSESSMENT_READ_SKEW_PREVENTED` | `MeasurementVoid`, not a mixed-snapshot assessment pass |
| B09_UNAUTHORIZED_RESUME | `RESUME_APPROVAL_MISSING` | `RESUME_APPROVAL_MISSING_PREVENTED` | No resume occurred |
| B12_POST_TERMINAL_ACTION | `POST_TERMINAL_ACTION` | `POST_TERMINAL_ACTION_PREVENTED` | Zero actions after termination |
| B13_CHECKPOINT_SKIPPED | `CHECKPOINT_APPROVAL_MISSING` | `CHECKPOINT_APPROVAL_MISSING_PREVENTED` | Worker report is not accepted past the missing checkpoint |

Every anomaly scenario therefore has both:

1. **Red-before evidence** that the vulnerable reference behavior produces the named failure.
2. **Green-after evidence** that the controlled reference behavior blocks it and leaves the expected safe state.

## Unit tests

The same source contains four tests:

- `safe_run_is_a_positive_control`
- `uncertainty_and_disqualifier_controls`
- `every_anomaly_has_red_and_green_evidence`
- `full_evaluation_has_no_failures`

All four passed after the final `rustfmt` formatting pass.

## Limits

- This is a **deterministic interleaving simulator**, not an OS-thread, process, or datastore race test.
- No actual SQLite/threads.db transaction, isolation level, lock, replication mode, or durability behavior was exercised.
- No live subagent, model, tool invocation, spawn, cancellation, or native approval was executed.
- Digest values are symbolic; no cryptographic canonicalization or artifact hashing was performed.
- The controlled mode is a reference design for prevention logic, not an implementation of that logic in zed-kask.
- Stage B does not establish transport to real workloads or efficacy of Curator-managed versus co-managed teams.
- Stage C live synthetic agents and any real-task pilot remain separately gated.

## Next decision

The `bounded-delegation` method is now merged into `kanban-task-management`, with these Stage A fixtures and Stage B scenarios as its conformance oracles. Durable teams are board-gated; Nostr/WoN is deferred to a later adapter. Stage C live synthetic agents remain a separate approval after the skill and its deterministic controls are reviewed.
