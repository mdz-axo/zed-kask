---
title: "Verification-anchored compaction — design note"
audience: [developers, architects, agents]
last_updated: 2026-12-10
version: "0.1.1"
status: "Proposal"
domain: "Core"
mds_categories: [domain, trust, lifecycle]
---

# Verification-anchored compaction — design note

**Status:** PROPOSAL — design only, no implementation. Source of the idea:
Sage-A1.5 (arXiv:2610.28578) §2.1.2, which proposes using intermediate
verification points as natural boundaries for compressing exploration
history. This note adapts that idea to the D8 compaction pipeline; it does
not adopt the paper's model-initiated compression.

**Terminology note.** "Verification point" is the paper's term, used here
descriptively. `onto_anchor("verification point")` resolves only to the
coarse `core:5w1h_core` rung; no published or derived concept exists yet.
The operational definition below is a harness-specific policy over tool
names, not a claimed ontology. A derived-registry ruling is available if the
operator wants the term formalized.

## 1. Problem

D8 compaction segments an over-budget history at **structural** safe cuts
and balances bytes. It has no notion of where a claim was checked. A
segment can therefore end between a verification result (a test run, a
`lisp_eval` gate, a goal judgment) and the assistant message that interprets
it, or can pack several unrelated verification episodes into one summary.
The summary then has to reconstruct the evidence chain from fragments.

The paper's observation is that verification episodes are natural semantic
boundaries: after a check, the exploration segment is complete enough to
compress. The harness already records verification artifacts as tool
results; the planner simply does not read them.

## 2. Current condition (measured 2026-12-10)

- `history_layout` (`crates/agent/src/kask_compaction.rs:606-642`) computes
  `cuts` from tool-use/result pairing and message role only. It never reads
  `LanguageModelToolResult.tool_name`.
- `segment_requests` (`crates/agent/src/kask_compaction.rs:682-742`) chooses
  cuts by byte balance (`target = remaining / segment_count`) with no
  semantic preference.
- `LanguageModelToolResult` carries `tool_name`
  (`crates/agent/src/kask_compaction.rs:1097-1110` test helper;
  `language_model` type), so the signal is already in the request.
- Baseline: `cargo test -p agent --lib kask_compaction` → 21 passed,
  1 ignored. No verification-aware cut exists (0 by construction).

## 3. Proposal

Add a **preferred-cut** signal to the existing layout walk and let the
existing segmenter prefer it within budget. No new module, no model call,
no change to stored history, no change to Stages 0–2 of the pipeline.

### Design decision 1 — the signal is a subset of safe cuts

`HistoryLayout` gains `preferred_cuts: Vec<usize>`, computed inside the
same `history_layout` walk. A preferred cut is always also a safe cut, so
the tool-use/result pairing invariant is inherited, not re-implemented.

- **Seam:** `history_layout` (`crates/agent/src/kask_compaction.rs:606`).
- **Invariant:** `preferred_cuts ⊆ cuts`.
- **Oracle:** a unit test asserting every preferred cut is present in
  `cuts` for a mixed history.

### Design decision 2 — a verification point is a verification-class tool result

A conservative, pure allowlist classifies tool names:

```
fn is_verification_tool(name: &str) -> bool
```

v1 members: `diagnostics`, `lean_check`, `lisp_eval`, `kanban_goal_judge`,
`kanban_task_verify`, `corpus_ground_generated_qa`, `corpus_ingest_qa`,
`experiment_seal`, `selection_record`. These tools exist to check a claim
or record a verdict. Evidence-gathering tools (`read_file`, `grep`,
`web_search`, `web_extract`, `fetch`) and `spawn_agent` are deliberately
excluded: gathering is not checking, and subagent output is untrusted
(D128).

`terminal` is excluded in v1 even though test runs are the most common
verification in coding threads: `tool_name` alone cannot distinguish
`cargo test` from `ls`. Classifying terminal commands is a named follow-up,
not a silent heuristic.

- **Seam:** a pure function beside `history_layout`.
- **Invariant:** the allowlist is explicit and total; an unknown tool is
  not a verification point.
- **Oracle:** table tests over the allowlist and over excluded tools
  (`terminal`, `read_file`, `spawn_agent`, `web_search`).

### Design decision 3 — keep the check with its interpretation

A verification result is followed by an assistant message that interprets
it. Ending a segment on the tool-result message would split the check from
its meaning. The walk therefore sets a `verification_pending` flag when it
sees a verification-class result and marks the **next** safe cut at or
after the following assistant message as preferred, then clears the flag.

- **Seam:** the same `history_layout` walk.
- **Invariant:** when a verification result is followed by an assistant
  message and a safe cut exists there, the preferred cut is at or after
  that assistant message, never on the tool-result message itself.
- **Oracle:** a fixture with `tool_use → verification result → assistant
  interpretation → next exchange`; assert the preferred cut follows the
  interpretation.

### Design decision 4 — preference never breaks the budget

`segment_requests` keeps its byte-balanced target. Among safe cuts within
budget, it prefers the earliest preferred cut at or after the balance
target; if none exists, it falls back to the current `chosen` /
`last_cut_within` logic. A preferred cut is never chosen if it exceeds the
budget.

- **Seam:** the cut-selection loop in `segment_requests`
  (`crates/agent/src/kask_compaction.rs:713-738`).
- **Invariants:**
  1. every segment stays within budget (existing invariant, preserved);
  2. a history with no verification results produces a byte-identical
     plan to the current implementation (empty preferred set → fallback);
  3. a preferred cut is chosen only when it is within budget.
- **Oracle:** (a) a no-verification history's planned segments equal the
  pre-change plan; (b) a verification-rich history places every segment
  boundary at a preferred cut when one is available within budget; (c) an
  over-budget verification exchange still elides through the existing
  path.

### Design decision 5 — measure deterministically first, judge quality later

Phase 1 is a deterministic metric: the fraction of segment boundaries that
are verification points, plus the existing budget/fit invariants. Target:
100% when a preferred cut is available within budget, with zero budget
regressions. This is measurable in `kask_compaction` unit tests with no
model call.

The claim that verification-anchored segments produce *better summaries*
is a separate hypothesis. It requires an LLM-judged before/after eval
through the experiment MCP (`experimental-design` →
`hypothesis-testing`), with summary fidelity as the outcome. It is out of
scope for this note and must not be claimed from the deterministic metric.

- **Seam:** `kask_compaction` tests; later, the experiment registry.
- **Invariant:** no summary-quality claim without a sealed experiment.
- **Oracle:** `cargo test -p agent --lib kask_compaction`; then
  `experiment_propose` / `experiment_seal` / `fitness_record` /
  `selection_record` for the quality claim.

## 4. Non-goals

- Model-initiated compression or stage records (the paper's mechanism).
  This note only changes where the harness cuts segments.
- Any change to Stages 0–2 (budget calibration, pre-shrink) or to stored
  thread history.
- Terminal-command classification (v1 limitation).
- Wiring the D94 claim gate or goal verdicts into the message stream.
  Those records live outside the request; v1 reads only tool results
  already present in it.

## 5. Risks and open questions

- **Allowlist drift.** The verification tool set is a policy surface. It
  should live in one named function with table tests, not scatter across
  the planner.
- **Over-preference unbalances segments.** Mitigated by the budget
  invariant and the fallback; the deterministic tests must include a
  verification-dense history to show segment sizes stay bounded.
- **Terminal verification is the common case.** Excluding it means v1
  mostly helps research/skill threads, not coding threads. If the
  deterministic metric shows few preferred cuts on real coding histories,
  the terminal classifier becomes the next obstacle, not a silent
  addition.
- **Summary fidelity is unmeasured.** The deterministic metric is
  necessary, not sufficient. The quality claim stays open until the sealed
  experiment runs.

## 6. Implementation sketch (when accepted)

1. `crates/agent/src/kask_compaction.rs`: add `preferred_cuts` to
   `HistoryLayout`; add `is_verification_tool`; extend the
   `history_layout` walk; extend `segment_requests` cut selection.
2. Tests in the same file's `mod tests` (helpers already support
   `tool_result_from(id, tool_name, text, is_error)`):
   `preferred_cuts_are_safe_cuts`,
   `verification_tool_allowlist_is_explicit`,
   `preferred_cut_follows_the_interpretation`,
   `no_verification_history_plan_is_unchanged`,
   `verification_rich_history_prefers_verification_boundaries`,
   `over_budget_verification_exchange_still_elides`.
3. Update `kask/docs/architecture/compaction-pipeline-spec.md` (Stage 3
   and the diagram-alignment block) in the same change, per the
   docs-track-code rule.
4. Verify: `cargo test -p agent --lib kask_compaction`,
   `./script/clippy -p agent`, and the D8 compaction pins in
   `crates/agent/src/thread.rs`.

## 7. Relation to existing seams

- **D8** (`kask/docs/architecture/compaction-pipeline-spec.md`): this is a
  Stage-3 planning-policy extension. Stages 0–2 and the stored-history
  invariant are untouched.
- **D94** (claim gate): the gate's findings are turn-level records, not
  request messages; v1 does not consume them. A future phase could mark
  verification points from gate findings if they enter the thread.
- **D128** (IFC provenance): `spawn_agent` output is untrusted, so it is
  excluded from the verification allowlist. The report contract added to
  `spawn_agent` (2026-12-10) is a claim surface, not a verification
  surface.

## 8. Reference

Sage-A1.5 Team, Shanghai Artificial Intelligence Laboratory. (2026).
*Sage-A1.5: From Long-Horizon Execution to Scientific Exploration with
Capability Composition*. arXiv:2610.28578.
<https://arxiv.org/abs/2610.28578>

D10 license class for `zk-ref-open` ingestion: `arxiv_nonexclusive`
(proposed; operator approval is required before any corpus mutation).