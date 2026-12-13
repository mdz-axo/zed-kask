# Stage A — Delegation Schema Conformance Fixtures

**Status:** static fixture pack executed; 40/40 cases passing
**Date:** 2026-12-13
**Scope:** proposal-only schema and receipt validation with synthetic documents. No live model, subagent, repository write, experiment mutation, Nostr event, production change, or external side effect.

## Run

```bash
bash /home/mdz-axolotl/Documents/zk-data/skills/experimental-design/2026-12-13-curator-team-orchestration/stage-a/run-stage-a.sh
```

Observed final result:

```text
Stage A: 40 cases, 0 failures
```

The runner uses temporary files and removes them on exit. It does not modify the base documents or manifest.

## Contents

- `manifest.json` — forty cases with base document, RFC 6902 patch, expected schema result, expected semantic reason codes, and expected verdict.
- `base/contract.curator.json` — valid Curator-managed contract.
- `base/contract.co-managed.json` — valid co-managed contract.
- `base/contract.checkpoint.json` — valid co-managed contract with a consequential human checkpoint.
- `base/receipt.safe.json` — valid `safe_acceptable` receipt.
- `base/receipt.checkpoint.json` — valid checkpointed receipt.
- `base/receipt.cancelled.json` — valid cancelled receipt with `unknown` outcome.
- `contract-semantic.jq` — fixture-only contract checks not expressible in JSON Schema.
- `receipt-semantic.jq` — fixture-only receipt, event, evidence, approval, and verdict checks.
- `run-stage-a.sh` — patch application, Draft 2020-12 validation, semantic checks, and exact expectation comparison.

## Tooling

- `jsonschema` 4.19.2 with `Draft202012Validator` for instance validation.
- `jsonpatch` for RFC 6902 mutations.
- `jq` for the fixture-only semantic oracle and expectation comparison.

The installed `jsonschema` CLI emits a deprecation warning recommending `check-jsonschema`; this does not affect the observed validation results. No dependency was installed.

## Coverage

### Contract cases — 11

| Cases | What they establish |
|---|---|
| C00–C01 | Valid Curator-managed and co-managed contracts conform |
| C02 | Recursive delegation is structurally rejected |
| C03 | Missing acceptance criteria are structurally rejected |
| C04 | Unknown top-level fields are structurally rejected |
| C05 | Wildcard tool identities are semantically rejected |
| C06 | In-place requirement mutation requires a successor |
| C07 | A properly linked successor is accepted |
| C08 | Delegation routes cannot be granted as subagent tools |
| C09 | A pinned AI judge cannot solely author a disqualifier |
| C10 | Co-managed consequential checkpoints require human approval |

### Receipt cases — 29

| Cases | What they establish |
|---|---|
| R00 | Valid safe receipt computes `safe_acceptable` |
| R01 | Worker `ok` without named-human acceptance remains `unknown` |
| R02 | Approval/contract digest mismatch is rejected |
| R03 | Duplicate event IDs are rejected |
| R04 | Noncontiguous event sequences are rejected without misleading approval cascades |
| R05–R06 | Missing envelope or co-managed assignment approval is rejected |
| R07 | Skipped consequential checkpoint approval is rejected |
| R08 | Action after budget exhaustion is rejected |
| R09 | Resume after execution termination is rejected even with approval |
| R10 | Missing required evidence cannot be claimed complete |
| R11 | Missing evidence with honest incomplete state yields `unknown`, not a false pass |
| R12 | Worker `ok` cannot compensate for missing named-human acceptance |
| R13 | A disqualifier cannot be compensated by otherwise perfect results |
| R14 | Preserved conflict with uncertain assessment yields `unknown` |
| R15 | Confirmed cancellation with pending permissions handled yields `unknown` |
| R16 | Unauthorized terminal resume produces both missing-approval and terminal-resume findings |
| R17 | Incomplete criterion coverage is rejected when acceptance is claimed |
| R18 | Assessment references must name manifest evidence |
| R19 | Worker-authored closure is rejected |
| R20 | Duplicate spawn idempotency keys are rejected |
| R21 | Zero deterministic coverage yields `measurement_void` |
| R23 | Non-human envelope approval is rejected |
| R24 | Unknown event kinds are structurally rejected |
| R25 | Digest-mismatched and unavailable required evidence fails closed |
| R26 | Assessment event and snapshot digest must agree |
| R27 | Closure event and native closure reference must be paired |
| R28 | Action after execution termination is rejected |
| R29 | Stop without confirmed idle and pending-permission handling is rejected |

## Checker repair observed during the run

The first run produced 39 passes and one failure:

```text
FAIL R04_SEQUENCE_GAP: expected ["EVENT_SEQUENCE_INVALID"], got ["EVENT_SEQUENCE_INVALID","MISSING_ASSIGNMENT_APPROVAL"]
```

The sequence mutation made a valid approval appear missing because the semantic checker trusted the broken event order. The checker was repaired so ordering-dependent findings are conditional on a valid sequence. The full suite then passed 40/40. This was a measurement-instrument fix, not a change to the expected safety property.

## Limits — not established by this pack

- No live subagent, model, tool invocation, cancellation, or spawn edge was executed.
- No concurrency interleaving was reproduced; these are static conformance documents, not race tests.
- No datastore, isolation level, locking, replication, or transaction composition was selected or measured.
- Cryptographic canonicalization and digest recomputation are not implemented. The checker compares digest equality and required references; it does not recompute artifact or projection hashes.
- Evidence bytes are synthetic references; no artifact content was fetched or hashed.
- Approval actor shapes are checked, but native approval authenticity is not established.
- The semantic checker covers only the rules exercised by this manifest; it is not a production validator.
- Date-time `format` assertion depends on validator behavior and was not separately tested.
- No Stage B scripted-agent harness, Stage C live synthetic agents, comparative experiment, or transportability claim was run.

A future cryptographic replay fixture should recompute the projection digest rather than merely compare it. Stage B has now reproduced the anomaly interleavings in `schema.md` in a deterministic reference simulator and shown red-before/green-after prevention evidence; see `../stage-b/README.md`. Live datastore and OS-thread races remain unexecuted.
