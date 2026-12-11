---
title: "Predictive Curator & Experimentation Enhancements — Refactor Architecture Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-10
version: "0.3.4"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle]
---

# Predictive Curator & Experimentation Enhancements — Refactor Architecture Plan

> **Lifecycle status (IS vs OUGHT):** **Implementation complete; evaluation pending.** E1–E4 code paths and their characterization/unit tests are committed (`75c1c094` and successors). The E1 latency benchmark has run and meets its pre-declared ceiling; the E2 registry census has run and the prospective study is registered but **not sealed and not run**; the E4 calibration tooling has landed but the shadow study is **not run**; the eval-set schema design is complete and awaits implementation. Every unexecuted efficacy evaluation remains **proposed—not run**. Line references are to the tree as of 2026-12-07 and may drift before execution.

**Source.** Research run `4b3fbab337f46ec5` (completed), sections 6–7: four near-term enhancements were recommended, two research items were deferred, and autonomous self-modification was rejected. This plan implements the four near-term items through the `refactor-architecture` PDCA loop (`ra-safety-net` → `ra-explore` → `ra-deepen` → `RA-1` → `ra-audit` → `ra-strangle` → `ra-verify`).

**Revision 0.2.0 (2026-12-07).** Revised after a read-only nested-PDCA review and a bounded Curator research pass (`b2147ea36bba3110`). Operator decisions Q1–Q8 are recorded in §14. The material changes are: E1 is a **bridge-only deterministic ranker seam** (learned ranking, traces, and the trainer are deferred); E2 drops `eval_set_size`/`SmallEvalSet`, exposes reliability through `lineage_read`, and makes thresholds configurable provisional defaults; E4 is **calibration-only**, default-off, Notify-only, with a cursor-isolated snapshot port; human gates are attention-budgeted and risk-tiered, not a rigid checkpoint at every step. The deferred versioned eval-set schema work is tracked as kanban task `52a39301-a10a-4604-9afd-8d5142cb803a` on **Ongoing Work**.

**Revision 0.3.0 (2026-12-07).** Implementation is complete and the plan moves from `Implementing` to `Active`. Added: the Safety Net Map with the pre-declared E1 latency threshold and measured p50/p95/allocations (§4.3); the E2 registry census and threshold-ratification input (§11.1); the registered E2 prospective study stopped at the seal gate (§11.2); the E4 calibration module and the explicit shadow-study blocker (§11.3); the eval-set declaration-schema design (task `52a39301`, now in Review); and deferred-work tasks for the learned ranker (`a544869e-6c33-4144-ac9a-8b1f29b16a1b`) and the E4 advisory trial (`2c2469cc-050a-437f-bfe5-1c21d3f31a4c`). DIVERGENCE.md assessment: no new D-seam is required — the ranking, reliability, and forecast surfaces extend existing seams D8/D9/D63/D65/D79/D87 and are kask-internal policy/readback additions, not new upstream divergences. The concurrent DIVERGENCE.md edit in the working tree was left untouched; the owning streams should fold the new surfaces into those rows when next editing them.

**Successor cross-reference (2026-12-09).** [`experimentation-mcp-capability-refactor-2026-12-09.md`](experimentation-mcp-capability-refactor-2026-12-09.md) is the capability-recomposition successor for the registry read model, typed continuation, measurement stages, and review snapshot. This plan remains the historical record of E1–E4 and is not rewritten by that successor.

**Revision 0.3.3 (2026-12-10).** Added the read-only E4 baseline-window readback through `curator_status.baseline_window`; the recorder still opens one store, the forecast sensor stays default-off, and no calibration or efficacy evaluation was run.

**Revision 0.3.4 (2026-12-10).** Extended that readback with on-demand provisional baseline coverage and climatology (`curator_status.baseline_coverage` / `baseline_climatology`, §11.3): forward 60 s horizon windows over the stored snapshots, per-event rates, and the in-sample constant-rate Brier reference `p(1-p)`. The analysis runs only when `curator_status` asks — routine session-state snapshots still carry only the cheap `baseline_window` summary. It is provisional in-sample evidence for the seal gate, not a shadow score; the forecast sensor stays off, `calibrated` stays false, and no calibration or efficacy evaluation was run.

---

## 1. Purpose, scope, and non-goals

### 1.1 In scope

| ID | Enhancement | Class | Why now |
|---|---|---|---|
| **E3** | GEPA token/latency accounting: consume the `SubagentUsage` that `spawn_agent` already returns | Near-term wiring; **not JEPA** | Smallest change; corrects a stale skill contract and supports honest token/latency claims. It is not dollar, energy, water, or carbon accounting. |
| **E1** | Deterministic Curator context-ranker seam behind a deep `RecallRanker` port, with the current heuristic as the production policy | Near-term systems; **not JEPA** | Real recall seam; makes ordering independently testable without changing memory semantics. Learned ranking is deferred. |
| **E2** | Evaluator-reliability readback over experimentation-registry records, exposed through `lineage_read`, with configurable provisional thresholds | Near-term systems; **not JEPA** | Aims to reduce no-headroom, measurement-void, and gameable-evaluator cycles without adding an MCP tool or auto-rejecting designs; efficacy is a hypothesis for the registered prospective study. |
| **E4** | Advisory inference-health forecast sensor over the existing resilience observation seam; default-off, Notify-only, calibration-only evaluation | Near-term systems; **not JEPA** | Adds prediction without moving the actuator or claiming operational/causal impact. |

### 1.2 Out of scope

- **Learned context ranking.** `LinearRanker`, `RankerWeights`, `RecallTraceSink`, `train_recall_ranker`, and any learned-ranker efficacy claim are deferred to a successor plan. A successor requires an independent relevance-label surface with labeler identity and provenance; incumbent-selected IDs are not independent labels.
- **Curator semantic-search consolidation.** `hkask-mcp-curator` keeps its distance ordering. It is a different policy, not a second caller of the bridge heuristic.
- **E5 — action-conditioned latent tool-use model.** Research only. Requires new representations, training infrastructure, data rights, and a separate operator-approved program.
- **E6 — LLM-JEPA-style Curator fine-tuning.** **Not justified now.** The training server was removed and `.rules:3-7` forbids silent ecosystem substitution.
- **E7 — autonomous JEPA-driven self-modification.** **Rejected.** It fails the co-research standing test and has no supporting evidence.
- **E4 operator-facing advisory trial.** Deferred. This plan evaluates forecast calibration only; it does not claim lower failed-call cost, lower false-open rate, or operator-mediated benefit.
- No weight-space training, no new Python, no second clone/worktree, no automatic adoption of any variant, no new MCP tool.

### 1.3 Standing tests

- **Co-research test** (`kask/docs/architecture/core/co-research-environment.md:79-85`): every change must deepen the operator's seat at the bench. Deterministic checks run unattended; human gates fire at consequential, irreversible, novel, or high-uncertainty decisions. The operator is not made a synchronous dependency of every loop element.
- **Values test** (`kask/docs/architecture/core/magnifica-humanitas.md:116`): no private-lane leakage, no attention capture, no de-skilling. Gate contracts are attention-budgeted: concise evidence, alternatives/diffs, uncertainty, and accept/revise/reject/stop actions. Routine decisions may be batched or delegated through a recorded grant; stop remains available.
- **Experiment rule** (`.rules:17-27`): unit tests, characterization pins, and smoke checks are not efficacy evidence. Any comparative efficacy claim requires `experimental-design` → `hypothesis-testing` → experimentation MCP (`experiment_propose` → `variant_register` → `experiment_seal` → `fitness_record` → `final_evaluation_record` → `selection_record`).
- **No backward compatibility** (operator ruling, 2026-09-30; `kask/docs/research/experimentation-reference-model.md:90`): replace superseded paths directly and delete the old path in the same change. No deprecated APIs, legacy adapters, compatibility flags, dual writes, or parallel production implementations. Baselines and comparators live in characterization tests and registered experiments, never in runtime fallback paths.
- **Evidence before claims** (`.rules:14-16`): token/latency is not dollar or energy cost; forecast scores are not calibrated probabilities until a calibration study says so; reliability scores are indices, not probabilities.

---

## 2. Method: refactor-architecture PDCA and gates

| Phase | Skill step | Output in this plan | Gate |
|---|---|---|---|
| Safety net | `ra-safety-net` | Change-point inventory, characterization tests, mutation checks, Safety Net Map | `RA-SN-1` must be `true` before any production edit |
| Explore | `ra-explore` | Frozen crate inventory, friction points, deletion tests, ranked candidates | User selects candidates |
| Deepen | `ra-deepen` | Module shapes, seams, adapters, test surfaces, ADR decisions | Design review |
| Route | `RA-1` | `decision = "proceed_to_refactor"` → `ra-audit` | Deterministic `lisp_eval` |
| Audit | `ra-audit` | Duplication classification across recall, usage, registry, and inference surfaces | Extraction decisions |
| Strangle | `ra-strangle` | One-domain-per-commit migration; structure and behavior separated | `RA-CS-1` must be `true` |
| Verify | `ra-verify` + `RA-2` | Evidence-backed checklist, target-condition comparison, clippy/tests | `RA-2` `overall_status = "pass"` |

**D/P labelling.** Characterization tests, mutation checks, commit classification, gate forms, settings validation, and build/test commands are **D**. Candidate selection, module naming, rule thresholds, and ADR trade-offs are **P**, critiqued by the operator and by the deterministic gates. Forecast generation is **SP** (a statistical estimate from data); its calibration evaluation is a **D** measurement over recorded forecasts. Reliability feature extraction over typed registry fields is **SD**; interpreting heterogeneous `eval_set` JSON is **Sem-D** and is not attempted.

**Commit discipline.** One domain per commit. Structure-only commits keep tests green with assertions unchanged; behavior changes travel in separate commits. A red test mid-refactor means revert to the last green commit, not debug a mixed commit. `RA-CS-1` requires zero `mixed` commits and `tests_green_between = true`.

**Replacement discipline.** A refactor that supersedes a path deletes it in the same change. The heuristic ranker is the production policy for this plan, not a compatibility layer. No learned replacement is in scope. If a successor later selects a learned ranker, it replaces the heuristic in the same change and deletes the heuristic production path; no runtime ranker-selection flag or fallback remains.

**Human-gate discipline.** Gates are contracts for spending operator attention, not a checkpoint at every phase. Deterministic checks run unattended. A gate fires when a decision is consequential, irreversible, novel, or high-uncertainty; its contract names the evidence packet, alternatives/diffs, uncertainty, and available actions. Routine decisions may be batched or delegated through a recorded grant. Stop/veto is always available.

---

## 3. Frozen crate inventory (`ra-explore` step 1)

Enumerated from root `Cargo.toml` workspace members and the member manifests. This inventory is frozen for the run; re-freeze only on operator direction.

### 3.1 In-scope crates

| Package | Path | Role in this plan |
|---|---|---|
| `hkask-memory` | `kask/crates/hkask-memory` | New deep `ranking` module; deterministic recall policy types |
| `kask_bridge` | `kask/crates/kask_bridge` | `RealMemoryPort` recall seam; `LanguageModelInferencePort` snapshot adapter and shared non-destructive snapshot helper |
| `hkask-types` | `kask/crates/hkask-types` | `MemorySnippet`, `MemoryPort`, shared IDs/provenance |
| `hkask-experimentation` | `kask/crates/hkask-experimentation` | New deep `reliability` module; registry read methods; reliability settings type |
| `hkask-mcp-experimentation` | `kask/mcp-servers/hkask-mcp-experimentation` | `lineage_read` reliability block; settings/env wiring; no new tool |
| `hkask-regulation` | `kask/crates/hkask-regulation` | New `forecast` module, snapshot-source port, advisory sensor, metric/policy wiring |
| `agent` | `crates/agent` | `SpawnAgentToolOutput`, `SubagentUsage`, `SubagentHandle::cumulative_usage` |
| `acp_thread` | `crates/acp_thread` | Token-usage plumbing used by native subagents |
| `language_model` | `crates/language_model` | `TokenUsage` type |

**Explicitly out of scope:** `hkask-mcp-curator` behavior. Its semantic-distance ordering is a different policy and is not migrated by this plan.

### 3.2 Supporting crates

| Package | Path | Relevance |
|---|---|---|
| `hkask-mcp-server` | `kask/crates/hkask-mcp-server` | Tool-surface pins and MCP test conventions |
| `hkask-mcp-test-support` | `kask/crates/hkask-mcp-test-support` | `invoke_tool!` harness for MCP behavior tests |
| `hkask-storage` | `kask/crates/hkask-storage` | `HMem`, `HMemId`, SQLCipher driver |
| `hkask-lisp` | `kask/crates/hkask-lisp` | Deterministic gate/aggregation forms |
| `eval_cli` | `crates/eval_cli` | Existing cumulative-usage consumer; duplication audit only |

---

## 4. Safety net (`ra-safety-net`)

No production edit occurs in this phase. Each change point gets a stable ID, characterization tests at a seam, and one transient mutation per pinned behavior. Quirks are logged separately and never fixed silently.

### 4.1 Change points and pins

| ID | Module / behavior | Seam and test location | Behaviors to pin | Mutation check |
|---|---|---|---|---|
| `CP1` | `kask_bridge:recall_ranking` — `RealMemoryPort::recall_from_blocking` (`kask/crates/kask_bridge/src/memory.rs:1277-1577`) | `kask/crates/kask_bridge/src/memory/tests.rs` via `recall_context_curator` | Combined score `relevance × confidence × (1 + min(connectedness×0.1, 0.5))`; stable descending order; truncation to `limit`; private/author exclusions; touch only survivors | Change the connectedness cap from `0.5` to `0.4`; the ordering pin must fail |
| `CP2` | `kask_bridge:context_injection` — `BridgeContextInjector::inject_context` (`kask/crates/kask_bridge/src/context_injector.rs:420-574`) | Existing `context_injector.rs` tests | Public non-Curator empty path; Curator path; private-store path; injected order and headers | Swap the Curator/private branch; the path pin must fail |
| `CP3` | `agent:spawn_usage` — `SpawnAgentToolOutput::Success.usage` (`crates/agent/src/tools/spawn_agent_tool.rs:102-151, 281-308`) | `crates/agent/src/tools/spawn_agent_tool.rs` tests and `crates/agent/src/tests/mod.rs` | `usage` present when `cumulative_usage` is `Some`; absent when `None`; JSON includes token/cache/latency/entries; elapsed is wall-clock | Force `usage = None`; the serialization pin must fail |
| `CP4` | `hkask-experimentation:registry_readback` — `lineage_read` / `population_query` (`kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:691-761`) | `kask/mcp-servers/hkask-mcp-experimentation/tests/tool_behavior.rs` | Exact response envelopes; selection `verdict`/`scientific_outcome`; reject-reason and seal/headroom fields needed by reliability features; the new `reliability` block is read-only and cites its input fields | Drop `reject_reasons` from the fixture readback; the feature-input pin must fail |
| `CP5` | `hkask-regulation:inference_sensing` — `CyberneticsLoop::sense_inference_resilience` (`kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:171-303`) | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle/tests.rs` | Cursor advancement, receipt ordering, escalation on reopen/permanent failure, no escalation on healthy observation | Skip cursor advancement; the receipt pin must fail |
| `CP6` | `hkask-regulation:sensor_bus` — `SensorBus::register/replace` (`kask/crates/hkask-regulation/src/sensor_provider.rs:45-88`) | `kask/crates/hkask-regulation/src/sensor_provider/tests.rs` | Late-wired replacement by metric; source backfilled by `sense_all` | Register two sensors for one metric without `replace`; the replacement pin must fail |
| `CP7` | `hkask-experimentation:reliability_settings` — defaults, validation, and env wiring | `hkask-experimentation` settings tests and `hkask-mcp-experimentation` behavior tests | Defaults are the ratified/provisional values; out-of-range values are typed errors; env/config overrides are explicit; no statistical parameter exists without a consuming procedure | Set `no_headroom_baseline_pass_rate = 1.0`; validation must reject it |

### 4.2 Procedure

1. Write the characterization tests for `CP1`–`CP7`. Do not edit production code.
2. Run the focused suites and record `tests_passed`:
   - `cargo test -p kask_bridge memory::tests`
   - `cargo test -p agent spawn_agent`
   - `cargo test -p hkask-experimentation`
   - `cargo test -p hkask-mcp-experimentation --test tool_behavior`
   - `cargo test -p hkask-regulation`
3. Apply one transient mutation per pinned behavior, confirm the relevant test fails, revert immediately, and record `mutation_checks` with the matching `change_point_id`.
4. Verify `git diff -- <production paths>` is empty and record `production_unchanged = true`.
5. Produce the Safety Net Map (one row per change point, with test files and gaps). Declare the E1 latency-benchmark acceptance threshold here, before measurement.
6. Evaluate `RA-SN-1` with the observed arrays. Example shape:

```json
{
  "change_points": [
    {"id": "CP1", "module": "kask_bridge:recall_ranking", "pinned": true},
    {"id": "CP2", "module": "kask_bridge:context_injection", "pinned": true},
    {"id": "CP3", "module": "agent:spawn_usage", "pinned": true},
    {"id": "CP4", "module": "hkask-experimentation:registry_readback", "pinned": true},
    {"id": "CP5", "module": "hkask-regulation:inference_sensing", "pinned": true},
    {"id": "CP6", "module": "hkask-regulation:sensor_bus", "pinned": true},
    {"id": "CP7", "module": "hkask-experimentation:reliability_settings", "pinned": true}
  ],
  "mutation_checks": [
    {"change_point_id": "CP1", "killed": true},
    {"change_point_id": "CP2", "killed": true},
    {"change_point_id": "CP3", "killed": true},
    {"change_point_id": "CP4", "killed": true},
    {"change_point_id": "CP5", "killed": true},
    {"change_point_id": "CP6", "killed": true},
    {"change_point_id": "CP7", "killed": true}
  ],
  "production_unchanged": true,
  "tests_passed": true
}
```

**Exit:** `RA-SN-1 = true`. A surviving mutant or unpinned change point stops the run; strengthen the pin at most twice, then stop with the named gap.

### 4.3 Safety Net Map (recorded after the landed implementation)

The implementation landed in `75c1c094` before this map was written, so the
"production unchanged during pinning" condition was not observed as a phase and
no transient mutation sweep was recorded. The map below is the honest
reconstruction: each change point names its live pins and the remaining gap.
`RA-SN-1` is therefore **not asserted** here; the pins are real, the mutation
receipts are absent.

| ID | Live pins (test location) | Gap |
|---|---|---|
| `CP1` | `kask/crates/hkask-memory/src/ranking.rs` (`heuristic_matches_the_legacy_formula`, `equal_scores_preserve_insertion_order`, `truncates_to_limit_after_ordering`, `zero_limit_returns_no_candidates`); `kask/crates/kask_bridge/src/memory/tests.rs` (`recall_context_ranks_by_confidence_weighted_relevance`, `recall_context_honors_substituted_ranker_order`, `recall_context_touches_only_injected_h_mems`, private-context recall tests) | No recorded mutation receipt for the connectedness-cap change |
| `CP2` | `kask/crates/kask_bridge/src/context_injector.rs` (`curator_chat_injects_selected_sealed_external_passage`, `private_context_injection_recalls_its_private_rows`, `private_context_federated_injection_never_calls_cloud_embedder`) | Public non-Curator empty path is covered indirectly; no recorded branch-swap mutation receipt |
| `CP3` | `crates/agent/src/tools/spawn_agent_tool.rs` (`success_usage_serializes_token_cache_latency_and_entries`, `success_without_usage_omits_the_usage_key`); `crates/agent/src/tests/mod.rs` cumulative-usage tests | No recorded `usage = None` mutation receipt |
| `CP4` | `kask/mcp-servers/hkask-mcp-experimentation/tests/tool_behavior.rs` (`lineage_read_returns_the_same_sections_for_either_id`, `design_spec_is_exposed_through_lineage_and_population`); `kask/crates/hkask-experimentation/src/store.rs` (`reliability_readback_uses_typed_registry_fields`) | No recorded dropped-field mutation receipt |
| `CP5` | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle/tests.rs` (cursor/receipt/escalation tests, incl. `failed_inference_receipt_persistence_does_not_advance_cursor`, `reopened_inference_circuit_routes_native_escalation`) | No recorded cursor-skip mutation receipt |
| `CP6` | `kask/crates/hkask-regulation/src/sensor_provider/tests.rs` (`sensor_bus_replaces_late_wired_metric_source`) | No recorded duplicate-registration mutation receipt |
| `CP7` | `kask/crates/hkask-experimentation/src/reliability.rs` (`defaults_are_valid_and_ratified`, `invalid_settings_are_typed_errors`, `lookup_parses_overrides_and_rejects_bad_values`); `kask/crates/kask_bridge/src/settings.rs` and `mcp_servers/tests.rs` env/allowlist pins | No recorded `no_headroom_baseline_pass_rate = 1.0` mutation receipt |

**E1 latency acceptance threshold (declared before measurement).** The ranker
is a pure in-memory policy; the threshold is a regression ceiling, not a
performance target and not efficacy evidence. At the largest production-shaped
candidate set the bridge can assemble for one recall call — `limit = 20`, i.e.
`20` semantic-KNN candidates plus `max(20 × 10, 50) = 200` keyword candidates =
**220 candidates** — the acceptance conditions for
`kask/crates/hkask-memory/benches/ranking_bench.rs` (bench/release profile) are:

- **p95 ≤ 50 µs** per `HeuristicRanker::rank` call; and
- **≤ 4 allocations** per rank call (2 expected: the output `Vec` and the
  stable-sort scratch buffer).

The benchmark records p50/p95/p99/mean/max and allocations/bytes per call at
limits 5, 10, and 20, asserts descending order and truncation outside the timed
region, and exits non-zero if either ceiling is exceeded. It measures the
extracted policy only; it does not compare against the pre-refactor inline
implementation and supports no efficacy claim.

**Measured result (2026-12-07, Linux, `cargo bench -p hkask-memory --bench
ranking_bench`, bench/release profile, 10,000 samples per shape, outputs
retained).** Both pre-declared ceilings hold at the 220-candidate shape:
**p95 = 25,738 ns ≤ 50,000 ns** and **1 allocation/call ≤ 4**.

| Candidates (limit) | p50 ns | p95 ns | p99 ns | mean ns | max ns | allocations/call | allocated bytes/call |
|---|---|---|---|---|---|---|---|
| 55 (5) | 4,538 | 7,764 | 10,179 | 5,354 | 283,409 | 1 | 4,840 |
| 110 (10) | 9,498 | 17,022 | 20,858 | 11,186 | 344,823 | 1 | 9,680 |
| 220 (20) | 20,278 | 25,738 | 32,100 | 20,212 | 165,519 | 1 | 19,360 |

The single allocation is the stable-sort scratch buffer; the output `Vec`
reuses the consumed input buffer because `RankCandidate` and `RankedCandidate`
are both 88 bytes. The max outliers are OS-scheduling noise on a shared
machine; p99 stays within the same order as p95. This is a regression ceiling
measurement, **not efficacy evidence** and not a before/after comparison.

---

## 5. Explore and candidates (`ra-explore`)

### 5.1 Observed friction

| ID | Friction | Evidence | Signal |
|---|---|---|---|
| `F1` | Recall ranking policy is embedded in a 300-line store function; the policy is hard to test or replace independently | `kask/crates/kask_bridge/src/memory.rs:1277-1577` | Untestable policy; missing locality |
| `F2` | GEPA declares cost unmeasured although `spawn_agent` already returns `SubagentUsage`; a recent registry experiment already records `spawn_agent_usage` | `.agents/skills/self-improvement/SKILL.md:305` vs `crates/agent/src/tools/spawn_agent_tool.rs:102-114, 281-308`; registry `exp_f4bcf33b2326499787c38476a5de3bef` | Documented-behavior drift; false `unmeasured` |
| `F3` | Evaluator-quality knowledge is split across seal errors, selection outcomes, and skill prose; no reusable feature extractor. `eval_set` is opaque JSON with no registry-wide size | `kask/crates/hkask-experimentation/src/types.rs:320, 670-672`; `.agents/skills/self-improvement/SKILL.md:220`; registry sample of 5 experiments with 5 shapes | Duplicated interpretation; weak locality; `SmallEvalSet` is not computable |
| `F4` | Inference sensing is reactive; a forecast must not share the receipt cursor because `observe_since` destructively trims receipt history | `kask/crates/hkask-regulation/src/cybernetics_loop/cycle.rs:171-303`; `kask/crates/kask_bridge/src/inference_resilience.rs:151-172` | Tight coupling; cursor-interference risk; need a cursor-isolated snapshot port |

### 5.2 Deletion test

| Candidate module | Delete it: what happens? | Verdict |
|---|---|---|
| `RecallRanker` in `hkask-memory` | Scoring policy reappears inside `recall_from_blocking`; callers must reimplement it | **Earns its keep** — bridge only |
| `ReliabilityFeatures` / `RuleBasedReliabilityModel` in `hkask-experimentation` | Feature/rule logic reappears in the skill, `lineage_read`, and review cards | **Earns its keep** |
| `EwmaForecaster` + snapshot port in `hkask-regulation` | Time-series state and forecasting reappear inside the cybernetics cycle, coupled to receipt handling | **Earns its keep** |
| `InferenceSnapshotSource` | A second consumer of `InferenceResilienceSource` could trim receipts before the primary consumer reads them | **Earns its keep for cursor isolation**; share one non-destructive snapshot helper |
| `ReliabilityModel` trait | One concrete rule implementation; the trait adds no substitution | **Reject — use the concrete type** |
| `InferenceHealthForecaster` trait | One concrete EWMA implementation; sensor tests fake the snapshot source, not the forecaster | **Reject — use the concrete type** |
| New usage type for GEPA | `SubagentUsage` already exists and is populated; a parallel type would be a pass-through | **Reject — reuse existing** |
| `RankQuery` for the deterministic seam | No learned consumer exists in this plan; the heuristic needs only candidates and `limit` | **Reject — remove until a real consumer exists** |

### 5.3 Ranked candidates

| Rank | Candidate | Leverage | Locality | Testability | Recommendation |
|---|---|---|---|---|---|
| 1 | **E3** usage accounting | High: corrects honest token/latency measurement | High: one skill + existing tool contract | High: serialization + form receipts | **Strong** |
| 2 | **E1** recall ranker seam | High: every bridge recall path | High: one deep module + one caller seam | High: pure ranking tests | **Strong** |
| 3 | **E2** evaluator reliability | Medium-high: fewer void experiments | Medium: registry + `lineage_read` | High: pure feature/rule tests | **Worth exploring** |
| 4 | **E4** inference forecast | Medium: calibrated advisory signal | Medium: new port + sensor | High: pure forecaster tests | **Worth exploring** |

**Selected order:** E3 → E1 → E2 → E4. E3 is a prerequisite for honest token/latency claims; E1 is the highest-value user-facing seam; E2 and E4 are independent and follow.

---

## 6. Deepen (`ra-deepen`)

### 6.1 E3 — GEPA token/latency accounting

**Current state.** `SubagentUsage` already carries `input_tokens`, `output_tokens`, cache tokens, `elapsed_ms`, and `entries` (`crates/agent/src/tools/spawn_agent_tool.rs:102-114`). Native subagents populate it from `cumulative_usage` (`crates/agent/src/agent.rs:4999-5009`; `crates/agent/src/tools/spawn_agent_tool.rs:281-308`). The stale part is the skill contract, which says cost is not measured (`SKILL.md:305`). Registry experiment `exp_f4bcf33b2326499787c38476a5de3bef` already declares `elapsed_ms` and `total_tokens` from `spawn_agent_usage`, confirming the skill text is the outlier.

**Target shape.** No new production type and no new module. The deepened "module" is the existing tool contract plus a deterministic aggregation form in the skill:

- `total_tokens = input_tokens + output_tokens` (cache tokens reported separately, never silently added).
- `mean_latency_ms = arithmetic mean of elapsed_ms over the variant's runs`.
- When `usage` is `None`, record `unmeasured` exactly as today; never invent a value.
- These are token/latency measurements. They are **not** dollar, energy, water, or carbon accounting; the environmental-accounting OUGHT in `magnifica-humanitas.md:109` remains open.

**Seam/adapters.** Production: `SpawnAgentToolOutput::Success.usage`. Consumer: the `self-improvement` GEPA executor binding. Test adapter: fake `SubagentHandle` returning `None` or a fixed `TokenUsage`.

**Test surface.** Serialization/population tests in `crates/agent/src/tools/spawn_agent_tool.rs`; a `lisp_eval` aggregation receipt in the skill's regression block. No efficacy claim.

**ADR:** none; this is a wiring correction, not a hard-to-reverse decision.

### 6.2 E1 — Deterministic Curator context ranker (bridge only)

**Target module:** `kask/crates/hkask-memory/src/ranking.rs` (new, deep module). Exactly one production ranker is wired: `HeuristicRanker`. The seam exists for testability and future substitution, not for runtime compatibility or a learned variant in this plan.

**Public interface (domain vocabulary):**

```rust
pub struct RankCandidate {
    pub snippet: MemorySnippet,
    pub h_mem_id: HMemId,
    pub connectedness: u64,
}

pub struct RankedCandidate {
    pub snippet: MemorySnippet,
    pub h_mem_id: HMemId,
    pub score: f64,
}

pub trait RecallRanker: Send + Sync {
    fn rank(
        &self,
        candidates: Vec<RankCandidate>,
        limit: usize,
    ) -> Vec<RankedCandidate>;
}

pub struct HeuristicRanker;
```

`RankQuery` is intentionally absent: with learned ranking deferred, no consumer needs query text or `private_context`. A successor may reintroduce it when a real consumer exists.

**Hidden complexity.** Score computation, stable ordering, truncation, and the connectedness cap. `HeuristicRanker` reproduces the current formula exactly:

`score = relevance_score × confidence × (1 + min(connectedness × 0.1, 0.5))` (`kask/crates/kask_bridge/src/memory.rs:1560-1577`).

Equal scores preserve insertion order, matching the current stable `sort_by`; no new tie-break is introduced.

**Seam.** `RealMemoryPort` gains `ranker: Arc<dyn RecallRanker>`, initialized to `HeuristicRanker` in `new`; a `#[cfg(test)] with_ranker` builder substitutes test policies. Because `recall_from_blocking` is an associated function (`kask/crates/kask_bridge/src/memory.rs:1277-1285`), `recall_from` clones the ranker into the `store_work` closure and passes it as an argument (`:1261-1271`). Candidate collection, privacy/author filters, connectedness lookup, and `touch_recall` stay in the bridge; only sort/truncate delegates. This preserves the invariant that only injected survivors are touched.

**Adapters.** Production: `HeuristicRanker`. Test-only: `FixedRanker` (scripted order) and `RecordingRanker` (captures candidates). No learned variant, trace sink, or trainer is wired.

**Scope boundary.** `hkask-mcp-curator` is untouched. Its semantic-distance ordering (`kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:989`) is a different policy; consolidating it would be a behavior change requiring its own characterization and experiment.

**Test surface.** Pure ranking tests in `hkask-memory`; integration tests in `kask/crates/kask_bridge/src/memory/tests.rs` asserting order equivalence, stable ties, privacy preservation, and touch behavior; a latency benchmark for the ranker call. The benchmark's acceptance threshold is declared in the Safety Net Map before measurement; output is evidence, not an efficacy claim.

**ADR D1:** "Recall ranking is a domain policy behind a port; the bridge owns storage/privacy, the ranker owns ordering. Scope is bridge-only; Curator semantic search is a separate policy." Hard to reverse because it changes the recall seam; record it.

### 6.3 E2 — Evaluator-reliability readback

**Target module:** `kask/crates/hkask-experimentation/src/reliability.rs` (new, deep module).

**Public interface:**

```rust
pub struct ReliabilityFeatures {
    pub baseline_pass_rate: Option<f64>,
    pub eval_set_size: Option<u64>, // verified canonical size; None = unknown
    pub rubric_count: usize,
    pub has_disqualifier: bool,
    pub max_runs: u64,
    pub registered_variants: u64,
    pub layer: String,
    pub prior_experiments: u64,
    pub prior_no_headroom: u64,
    pub prior_measurement_voids: u64,
}

pub enum ReliabilityFlag {
    NoHeadroomRisk,
    MeasurementVoidRisk,
    MissingDisqualifier,
    BudgetTooSmall,
    SparseHistory,
}

pub struct ReliabilityAssessment {
    pub score: f64,           // bounded [0,1] index, NOT a probability
    pub flags: Vec<ReliabilityFlag>,
    pub rationale: Vec<String>, // cites exact fields
}

pub struct RuleBasedReliabilityModel;
```

There is no `ReliabilityModel` trait: one concrete implementation does not justify the abstraction. `eval_set_size` is a **verified** field, not a declared one: the canonical `eval-set-v1` shape carries a non-empty `eval_set_items` array and the registry counts it (task `52a39301-a10a-4604-9afd-8d5142cb803a`, operator ruling 2026-12-08). Every other declaration is unknown; a declared size outside the canonical shape is refused. `SmallEvalSet` remains absent pending a verified-size census and threshold ratification.

**Hidden complexity.** Feature extraction from `ExperimentRecord`, `SealRecord`, `FitnessRecord`, `SelectionRecord`, and prior outcomes; deterministic rule evaluation; score bounding; rationale construction. Legacy `no-headroom` / `measurement-void` markers are read only where the skill contract sanctions them (`.agents/skills/self-improvement/SKILL.md:220-221`); scientific designs use the typed `scientific_outcome` field (`kask/crates/hkask-experimentation/src/types.rs:447-451`).

**Initial rules (configurable, provisional defaults):**

- `baseline_pass_rate >= no_headroom_baseline_pass_rate` → `NoHeadroomRisk` (the seal already rejects `1.0`; this catches near-saturation).
- code/optimization layers without a `disqualifier` rubric → `MissingDisqualifier`.
- `max_runs < budget_runs_per_variant × registered_variants` → `BudgetTooSmall`.
- prior `no-headroom` / `measurement-void` outcomes in the same layer → `SparseHistory` / `MeasurementVoidRisk`.
- Missing history or features → `SparseHistory`, never implicitly healthy.

**Settings.** `kask.experimentation.reliability` is a validated settings block with serde defaults:

| Setting | Default | Status |
|---|---|---|
| `no_headroom_baseline_pass_rate` | `0.75` | Ratified 2026-12-08; must be in `[0,1)` |
| `budget_runs_per_variant` | `2` | Provisional; positive integer |

No `significance_alpha`, iteration count, or similar statistical parameter is defined: the initial model is deterministic rules, and no statistical procedure consumes one. Such a setting is added only with the procedure that uses it. Settings are exposed through the experimentation MCP server's env/config wiring and documented; invalid values are typed configuration errors, never silently clamped. Because the server is a managed child, the new settings must also be added to the catalog's `config_env` allowlist (`kask/crates/kask_bridge/src/mcp_servers/catalog.rs:340-350`) and its registration pin (`kask/crates/kask_bridge/src/mcp_servers/tests.rs:14-24`), or the child will never receive them.

**Seam.** `ExperimentationStore::reliability_for_experiment(id)` reads the same records as `lineage_read`; it does not write. The registry remains a registry.

**Surface decision D2 (resolved).** Extend `lineage_read` with a read-only `reliability` block (for variant reads, the block describes the parent experiment). No 9th MCP tool and no `health_snapshot` overload. Update CP4 response-envelope pins, tool-behavior tests, and `kask/docs/reference/mcp-servers/experimentation.md`. The tool surface remains exactly 8.

**Test surface.** Pure rule tests in `reliability.rs`; store read tests; settings default/validation tests; `lineage_read` behavior tests; a `self-improvement` skill step that reads `lineage_read` after `experiment_propose` and before `experiment_seal` and records the assessment on the proposal card. The assessment is advisory and never blocks declaration or sealing.

**ADR D2:** record the `lineage_read` surface decision and the provisional settings. Ratify thresholds only after a full registry census; until then they are test fixtures and operator-tunable defaults, not calibrated policy.

### 6.4 E4 — Advisory inference-health forecast (calibration-only)

**Target module:** `kask/crates/hkask-regulation/src/forecast.rs` (new, deep module).

**Public interface:**

```rust
pub struct InferenceHealthForecast {
    pub horizon_secs: u64,
    pub timeout_probability: f64,
    pub saturation_probability: f64,
    pub confidence: f64,
    pub basis: ForecastBasis,
}

pub struct ForecastBasis {
    pub sample_count: u64,
    pub timeout_event_ewma: f64,
    pub saturation_event_ewma: f64,
    pub timeout_level: f64,          // diagnostic, not a probability
    pub saturation_utilization: f64, // diagnostic, not a probability
    pub calibrated: bool, // false until a shadow calibration study supports it
}

pub struct EwmaForecaster { /* alpha, window, min_samples, horizon */ }

#[async_trait]
pub trait InferenceSnapshotSource: Send + Sync {
    async fn snapshot(&self) -> Result<InferenceSnapshot, InferenceObservationError>;
}
```

There is no `InferenceHealthForecaster` trait: one concrete EWMA implementation does not justify it. The probability fields are **forecast scores until calibration is demonstrated**; `basis.calibrated` stays false and the readback labels them uncalibrated until the shadow study supports otherwise.

**Hidden complexity.** A trailing `(t - horizon, t)` event window, EWMA of the shared timeout/saturation event indicators, minimum-sample gating, confidence from sample count and variance, and deterministic behavior under out-of-order timestamps. The probability readout is the smoothed frequency of the horizon-level event (a base-rate forecaster), never a clamped telemetry level; the raw levels remain in `ForecastBasis` as diagnostics. `timeout_event` / `saturation_event` are the single event definitions shared with the shadow outcome runner, so the forecast target and the scored outcome cannot drift apart. No ML and no causal claim.

**Seam/adapters.** `InferenceSnapshotSource` is implemented by `LanguageModelInferencePort` in `kask_bridge/src/inference_chat.rs`. It is deliberately separate from `InferenceResilienceSource`: `InferenceCircuit::observe_since` destructively retains only receipts with `id > cursor` (`kask/crates/kask_bridge/src/inference_resilience.rs:151-172`), so a second consumer with its own cursor could discard receipts before `sense_inference_resilience` reads them. Both ports call one shared **non-destructive** snapshot helper on `LanguageModelInferencePort`; the forecast path never calls `observe_since`. `InferenceForecastSensor` implements the crate-private `Sensor` trait and is registered through `SensorBus::replace`.

**Metric/policy.** Add `SignalMetric::InferenceHealthForecast` with `as_str`/`from_str_name`, a lower-is-healthy arm in `Deviation::from_signal`, and a **Notify-only** rule in `RegulationPolicy::default` with a new `RegulationReason`. The signal value is `max(timeout_probability, saturation_probability)`; both components and `confidence` remain in the `curator_status` readback. The set-point is the operator-tunable `SetPointsConfig.inference_forecast_threshold` (YAML key `inference_forecast_threshold` in `HKASK_REG_CONFIG`), default `0.80` (provisional, following the existing `ToolReliability` threshold convention, not a calibrated constant). Update the exhaustive lists in `regulation_policy/tests.rs:11-75` and `loops/signals.rs:224-258`. The forecast never opens/closes a circuit; `sense_inference_resilience` remains the only receipt consumer.

**Enablement.** `SetPointsConfig.inference_forecast_enabled` (YAML key `inference_forecast_enabled` in `HKASK_REG_CONFIG`) defaults to false; when false, no sensor is registered. `inference_forecast_threshold` defaults to `0.80` (provisional). Enablement is a risk-tiered human gate: the evidence packet is the shadow calibration report (or an explicit `uncalibrated` state), the false-notify/attention assessment, and the rollback path.

**Test surface.** Pure forecaster tests (including no forecast before `min_samples`); sensor tests with a fake snapshot source; a test proving snapshot reads do not trim receipt history; cycle tests proving no circuit transition; policy-coverage tests; deterministic reliability-bin/Brier computation tests for the calibration report.

**ADR D3:** "Forecast is advisory and separate from the resilience actuator; the snapshot port is cursor-isolated; enablement is an operator decision; the first evaluation is calibration-only."

---

## 7. Route (`RA-1`)

Operator decision for this plan: `proceed_to_refactor`.

```json
{"decision": "proceed_to_refactor"}
```

Expected route: `["proceed_to_refactor", "ra-audit"]`. A `need_more_data` signal routes to `diagnose`; `defer_or_reject` routes to an ADR; an unknown string stops and asks the operator.

---

## 8. Audit (`ra-audit`)

### 8.1 Duplication classification

| Operation | Surfaces / siblings | Classification | Extraction decision |
|---|---|---|---|
| Recall ordering | `kask_bridge/src/memory.rs:1512-1577` (relevance × confidence × connectedness) vs `kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:435` (semantic-distance ordering) | **Divergent** | Extract `RecallRanker` for the bridge only. Curator is out of scope and keeps its policy; do not force a shared heuristic or a second production ranker. |
| Subagent usage accounting | `crates/agent/src/tools/spawn_agent_tool.rs:102-114` vs `crates/eval_cli/src/main.rs:944-990` | **Pass-through** | Reuse `SubagentUsage`; no new type. `eval_cli` remains a separate consumer. |
| Evaluator outcome interpretation | `hkask-experimentation/src/types.rs:670-672` (no-headroom), `self-improvement/SKILL.md:220` (measurement-void), `experimentation.md:58-105` | **Divergent** | Extract `ReliabilityFeatures` + rules; `lineage_read` and the skill consume the same assessment. No new MCP tool. |
| Inference snapshot construction | `kask/crates/kask_bridge/src/inference_chat.rs:1315+` vs `kask/crates/hkask-regulation/src/inference_resilience.rs:49-79` | **Pass-through with a cursor hazard** | Keep a separate snapshot port for cursor isolation, but both ports call one non-destructive snapshot helper. No second circuit model and no forecast call to `observe_since`. |

### 8.2 Duplication landscape

```mermaid
erDiagram
    RECALL_CANDIDATES ||--|| RECALL_RANKER : "ranked by"
    RECALL_RANKER ||--|| HEURISTIC_RANKER : "production"
    BRIDGE_RECALL ||--|| RECALL_RANKER : "delegates"
    EXPERIMENT_REGISTRY ||--o{ RELIABILITY_FEATURES : "yields"
    RELIABILITY_FEATURES ||--|| RULE_BASED_MODEL : "assessed by"
    LINEAGE_READ ||--|| RELIABILITY_ASSESSMENT : "exposes"
    SUBAGENT_USAGE ||--|| GEPA_REPORT : "measures"
    INFERENCE_SNAPSHOT ||--o{ HEALTH_FORECAST : "informs"
    HEALTH_FORECAST ||--|| FORECAST_SENSOR : "emitted by"
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-PLAN-RELIABILITY-001
verified_date: 2026-12-09
verified_against: kask/crates/kask_bridge/src/memory.rs:1512-1577; kask/mcp-servers/hkask-mcp-curator/src/hkask_mcp_curator.rs:435; crates/agent/src/tools/spawn_agent_tool.rs:102-114; crates/eval_cli/src/main.rs:944-990; kask/crates/hkask-experimentation/src/types.rs:670-672; kask/crates/kask_bridge/src/inference_chat.rs:1315; kask/crates/hkask-regulation/src/inference_resilience.rs:49-79
status: VERIFIED
-->

### 8.3 Five-force classification

| Force | Decision |
|---|---|
| **Prohibition** | No private-lane leakage; no autonomous adoption; no Python; no second worktree; no silent fallback when settings are invalid; no forecast consumer of the receipt cursor |
| **Guardrail** | Characterization pins; `RA-SN-1`, `RA-CS-1`, `RA-2`; sealed experiments; privacy filters; budget ceilings; attention-budgeted human gates |
| **Guideline** | Deep modules; one domain per commit; thin adapters; concrete types until a second implementation exists; surgical diffs |
| **Evidence** | Existing tests and tool contracts cited in §4; `SubagentUsage` already populated; registry `eval_set` heterogeneity; destructive `observe_since` receipt trimming |
| **Hypothesis** | Reliability flags reduce void cycles at equal reviewer load; EWMA forecasts can be calibrated. Neither is an efficacy claim until registered/measured. |

**Migration order:** E3 → E1 → E2 → E4, matching §5.3.

---

## 9. Strangle (`ra-strangle`): step-by-step migration

Each numbered step is a concrete action. "Structure" commits preserve behavior and assertions; "behavior" commits change behavior with their own evidence. Run the focused tests after every step; a red test means revert to the last green commit.

### Domain E3 — GEPA token/latency accounting

1. **Structure.** Add characterization tests for `SubagentUsage` serialization and population in `crates/agent/src/tools/spawn_agent_tool.rs`: `Some` usage includes all fields; `None` omits `usage`; elapsed is non-negative.
2. Run `cargo test -p agent spawn_agent` and record the result. Commit: `test(agent): pin spawn_agent usage contract`.
3. **Behavior.** Update `.agents/skills/self-improvement/SKILL.md:305` and the GEPA executor binding (`:313`, `:331-337`) to consume `usage`: `total_tokens = input_tokens + output_tokens`, cache tokens reported separately, `mean_latency_ms = mean(elapsed_ms)`. When `usage` is `None`, record `unmeasured`; never synthesize a value. State that these are token/latency measures, not dollar/energy cost.
4. **Behavior.** Add a deterministic `lisp_eval` aggregation form and receipts to the skill's regression block; update the `SI-2` env description so `total_tokens` and `mean_latency_ms` are measured values, not a shared constant.
5. Run the skill form checks and `cargo test -p agent spawn_agent`. Commit: `fix(self-improvement): consume spawn_agent usage in GEPA accounting`.
6. Verify `rg "cost NOT measured" .agents/skills/self-improvement/SKILL.md` returns only a historical note, if anything.

### Domain E1 — Deterministic Curator context ranker (bridge only)

7. **Structure.** Create `kask/crates/hkask-memory/src/ranking.rs` with `RankCandidate`, `RankedCandidate`, `RecallRanker`, `HeuristicRanker`, and unit tests. Export the module from `hkask-memory/src/hkask_memory.rs`.
8. **Structure.** Add `ranker: Arc<dyn RecallRanker>` to `RealMemoryPort`, initialized to `HeuristicRanker` in `new`, plus a `#[cfg(test)] with_ranker` builder; update the test literal (`kask/crates/kask_bridge/src/memory/tests.rs:46-81`). No production call-site or behavior change yet.
9. Run `cargo test -p hkask-memory` and `cargo test -p kask_bridge memory::tests`. Commit: `refactor(memory): add RecallRanker seam with heuristic baseline`.
10. **Behavior.** Replace the inline sort/truncate block in `recall_from_blocking` (`kask/crates/kask_bridge/src/memory.rs:1512-1577`) with `ranker.rank(...)`; delete the old scoring logic. Pass the ranker through the `recall_from` closure into the associated function. Keep candidate collection, privacy/author filters, connectedness lookup, and `touch_recall` unchanged.
11. **Behavior.** Add integration tests proving: heuristic order equals the characterization baseline; equal scores preserve insertion order; private/author exclusions still hold; only survivors are touched; `FixedRanker` order is honored.
12. Run `cargo test -p hkask-memory` and `cargo test -p kask_bridge memory::tests`. Commit: `refactor(bridge): delegate recall ordering to RecallRanker`.
13. **Evidence.** Run the ranker latency benchmark against the pre-declared Safety Net Map threshold and record allocations/p50/p95. Commit: `test(memory): pin ranker equivalence and record latency benchmark`.

No `LinearRanker`, `RankerWeights`, trace sink, trainer, Curator migration, or learned-replacement step is in this plan.

### Domain E2 — Evaluator-reliability readback

14. **Structure.** Create `kask/crates/hkask-experimentation/src/reliability.rs` with `ReliabilityFeatures`, `ReliabilityFlag`, `ReliabilityAssessment`, `RuleBasedReliabilityModel`, and pure tests. Export from the crate root. No trait and no `eval_set_size`.
15. **Structure.** Add `ExperimentationStore::reliability_for_experiment(id)` (read-only) and tests over the in-memory driver.
16. **Structure.** Add the `kask.experimentation.reliability` settings type with serde defaults and validation; wire it through the MCP server's env/config path, including the catalog `config_env` allowlist and registration pin. Invalid values are typed errors. No statistical parameter without a consuming procedure.
17. Run `cargo test -p hkask-experimentation`. Commit: `feat(experimentation): add evaluator reliability model and settings`.
18. **Behavior.** Extend `lineage_read` with the read-only `reliability` block; update CP4 response-envelope pins, tool-behavior tests, and `kask/docs/reference/mcp-servers/experimentation.md`. The tool surface remains exactly 8.
19. **Behavior.** Add a `self-improvement` skill step: after `experiment_propose` and before `experiment_seal`, read `lineage_read` and record the assessment's score/flags/rationale on the proposal card. It is advisory and never blocks declaration or sealing. Thresholds remain operator-tunable settings.
20. Run `cargo test -p hkask-experimentation`, `cargo test -p hkask-mcp-experimentation`, and the tool-surface pin. Commit: `feat(experimentation): expose evaluator reliability through lineage_read`.

### Domain E4 — Advisory inference-health forecast (calibration-only)

21. **Structure.** Create `kask/crates/hkask-regulation/src/forecast.rs` with `InferenceHealthForecast`, `ForecastBasis`, `EwmaForecaster`, `InferenceSnapshotSource`, and pure tests (including no forecast before `min_samples`). No forecaster trait.
22. **Structure.** Add one non-destructive snapshot helper on `LanguageModelInferencePort`; refactor the existing `InferenceResilienceSource` impl to use it, and implement `InferenceSnapshotSource` through the same helper. Add a test proving snapshot reads do not trim receipt history. The forecast path never calls `observe_since`.
23. Run `cargo test -p hkask-regulation forecast` and `cargo test -p kask_bridge inference_chat`. Commit: `feat(regulation): add cursor-isolated inference-health forecast seam`.
24. **Behavior.** Add `SignalMetric::InferenceHealthForecast`, its `as_str`/`from_str_name` arms, the lower-is-healthy arm in `Deviation::from_signal`, a `RegulationReason`, and a **Notify-only** rule in `RegulationPolicy::default`. The signal value is `max(timeout_probability, saturation_probability)`; the set-point is `SetPointsConfig.inference_forecast_threshold` (YAML key `inference_forecast_threshold`, default `0.80`, provisional). Update the exhaustive lists in `regulation_policy/tests.rs` and `loops/signals.rs`.
25. **Behavior.** Add `InferenceForecastSensor` and `CyberneticsLoop::set_inference_snapshot_source`, registering via `SensorBus::replace`. Default `SetPointsConfig.inference_forecast_enabled` to false; when false, no sensor is registered.
26. **Behavior.** Add settings/docs and a `curator_status` readback of the latest forecast, including both components, confidence, sample count, and `calibrated: false` until the shadow study supports otherwise. No circuit action is wired.
27. Run `cargo test -p hkask-regulation`, `cargo test -p kask_bridge inference`, and `./script/clippy`. Commit: `feat(regulation): add advisory inference-health forecast sensor`.
28. **Proposed—not run.** Shadow calibration study: record forecasts without acting, then compute reliability bins and Brier score. No failed-call-cost, false-open, or operator-benefit claim. Any later advisory trial is a separate registered design.

---

## 10. Verify (`ra-verify`, `RA-2`, `RA-CS-1`)

### 10.1 Per-domain target conditions and evidence

| Domain | Target condition | Required evidence |
|---|---|---|
| E3 | Native spawn successes carry usage; GEPA reports measured tokens/latency; `None` stays `unmeasured`; no dollar/energy claim | `cargo test -p agent spawn_agent`; skill aggregation receipts; `rg` check |
| E1 | `HeuristicRanker` reproduces baseline order exactly, including stable ties; one production implementation; privacy/touch invariants hold; Curator behavior unchanged; latency evidence meets the pre-declared Safety Net Map threshold | `cargo test -p hkask-memory`; `cargo test -p kask_bridge memory::tests`; benchmark output |
| E2 | Reliability flags match hand-labeled registry cases; `lineage_read` exposes the assessment; settings validate; write path unchanged; no `SmallEvalSet`; tool surface remains 8 | `cargo test -p hkask-experimentation`; `cargo test -p hkask-mcp-experimentation`; tool-surface pin |
| E4 | No forecast before `min_samples`; snapshot reads do not trim receipts; Notify-only; no circuit transition; default off; calibration report is produced only from recorded shadow forecasts | `cargo test -p hkask-regulation`; `cargo test -p kask_bridge inference`; policy-coverage test; calibration output (**proposed—not run**) |

### 10.2 Verification checklist (run per domain)

1. **Dependency direction:** `hkask-memory` ← `kask_bridge`; `hkask-experimentation` ← `hkask-mcp-experimentation`; `hkask-regulation` ← `kask_bridge`; no cycles.
2. **Depth test:** delete each new module mentally; complexity must reappear across callers, not vanish. Single-implementor traits stay deleted.
3. **Code hygiene:** no `todo!()`/`unimplemented!()`, no new `#[deprecated]`, behavioral tests at the seam.
4. **Adapter thinness:** MCP/skill adapters only call the deep module and format output.
5. **Build/test/clippy:** `cargo check -p <crate>`, `cargo test -p <crate>`, `./script/clippy`.
6. **Commit separation:** evaluate `RA-CS-1` with the observed commit list; zero `mixed`, `tests_green_between = true`.
7. **Target comparison:** compare observed evidence to §10.1, not just a checklist. Missing evidence is `unmeasured`, never `pass`.

Example `RA-CS-1` input:

```json
{
  "commits": [
    {"kind": "structure"}, {"kind": "behavior"},
    {"kind": "structure"}, {"kind": "structure"}, {"kind": "behavior"},
    {"kind": "behavior"}, {"kind": "behavior"},
    {"kind": "structure"}, {"kind": "structure"}, {"kind": "behavior"},
    {"kind": "behavior"},
    {"kind": "structure"}, {"kind": "structure"}, {"kind": "behavior"},
    {"kind": "behavior"}
  ],
  "tests_green_between": true
}
```

Example `RA-2` input (E1 shown; repeat per domain):

```json
{
  "verification_report": {"domain": "E1", "phase": "verify", "target_condition_status": "met"},
  "checklist": [
    {"item": "dependency direction", "status": "done", "evidence": "cargo check output"},
    {"item": "depth test", "status": "done", "evidence": "deletion-test note"},
    {"item": "behavioral tests", "status": "done", "evidence": "cargo test output"},
    {"item": "clippy", "status": "done", "evidence": "./script/clippy output"},
    {"item": "adapter thinness", "status": "done", "evidence": "file:line review"}
  ]
}
```

**Exit:** `overall_status = "pass"` for each domain. A `partial` or `fail` stops the domain; re-verify at most twice, then stop with evidence.

---

## 11. Evaluation plan (proposed—not run)

| Enhancement | Design | Baseline / comparator | Success criterion | Falsifier |
|---|---|---|---|---|
| E1 deterministic ranker | Characterization + benchmark only; no efficacy study | Inline pre-refactor ordering | Exact order equivalence, stable ties, privacy/touch invariants, latency within the pre-declared Safety Net Map threshold | Any order difference, privacy/touch regression, or latency beyond the declared threshold |
| E2 reliability model | Retrospective validation on registry history, then a registered prospective study | Current headroom-only pre-check | Flags match hand labels; fewer no-headroom/measurement-void cycles at equal reviewer load (assessments reviewed per experiment and operator review minutes) | No reduction, flags systematically reject novel valid designs, or reviewer load rises |
| E4 forecast | Shadow calibration study; forecasts logged but not acted on | None for calibration; no operational comparator claimed | Reliability curve and Brier score computed over recorded forecasts; `calibrated` set only if the calibration criterion is met | Miscalibration, insufficient samples, or any attempt to claim failed-call/false-open benefit without a separate registered design |
| E3 usage accounting | Unit/contract tests only | Stale `unmeasured` behavior | Usage present and correctly aggregated | Any invented value when `usage` is `None` |

### 11.1 E2 registry census (run 2026-12-07)

The census read `lineage_read` for all 43 experiments returned by
`population_query`; 42 read and one (`exp_0d7db6e3292c4b2ba4d2ba4d0c1b133f5263f`)
returned `not_found`. **Reconciled 2026-12-08:** that was a bad request id,
not a registry inconsistency — the 41-char form duplicates a `2ba4d`
segment; the registry's actual id is the 36-char
`exp_0d7db6e3292c4b2ba4d0c1b133f5263f`, which reads in full, and
`population_query` and `lineage_read` agree on all 44 current experiments.
The corrected pre-E2 population is 43 experiments, 36 resolved. Per-experiment
rows are retained at `~/Documents/zk-data/e2-registry-census-2026-12-07.json`;
the reconciliation is
`~/Documents/zk-data/e2-census-reconciliation-2026-12-08.json`.

- **Eval-set shapes.** At census time, 34 distinct top-level shape
  signatures across 42 experiments. Only 5 carried a version-like key (all
  `schema`; two more carried `design_spec_version`) and **0** carried an
  explicit size key. That confirmed Q4 then: `SmallEvalSet` was not
  computable and the versioned-schema task
  `52a39301-a10a-4604-9afd-8d5142cb803a` was the prerequisite. The task
  first landed a declaration-only field; the operator rejected that contract
  on 2026-12-08 and it now implements the verified `eval-set-v1` shape
  (`eval_set_schema` + `eval_set_unit` + non-empty `eval_set_items`, size
  counted by the registry, optional declared size must match). Non-canonical
  declarations are unknown and a declared size outside the shape is refused.
  `SmallEvalSet` remains absent pending a verified-size census and threshold
  ratification.
- **Seals.** 17 `baseline_pass_rate`, 13 `scientific_headroom`, 12 unsealed.
  The 17 baseline rates are
  `0.0×4, 0.2, 0.25×4, 0.2857, 0.3333, 0.375, 0.5, 0.6, 0.75×2, 0.8`
  (min 0.0, median 0.25, max 0.8). **0/17 ≥ 0.95**, 1/17 ≥ 0.8, 3/17 ≥ 0.75,
  5/17 ≥ 0.5.
- **No-headroom / measurement-void.** Two semantic no-headroom cases:
  `exp_8dc334cc26a5419f8d11b65629d43617` (literal `no-headroom`) and
  `exp_f7e18e83ef0c442d8d95307c2ea074b5` ("NO HEADROOM", space). Two
  measurement-void cases: `exp_1d2d6140796a481eba7deb63fbfaf1f2` (typed
  `scientific_outcome`) and `exp_6b93488fb6a642c29e3595c70fd471fe`
  (`measurement-void` reject reason). The census's boolean flags were
  literal-matcher outputs, so its `exp_f7e18e83…` no-headroom flag is a
  false negative. The normalized classifier reproduces exactly these four
  cycles; the corrected pre-E2 base rate is 4/36 resolved (11.1%). The
  registered study baseline remains the declared 4/35 (11.4%); the
  one-experiment denominator difference is disclosed at the seal gate, not
  silently corrected.
- **Matcher gap — repaired 2026-12-08.** `reliability_features` matched the
  literal substring `no-headroom`, missing the "NO HEADROOM" case and
  undercounting no-headroom by half. `reliability::classify_selection_fossil`
  now normalizes case and separator runs (hyphen, space, underscore, em
  dash) for both no-headroom and measurement-void, and the store reads
  through it; unit tests pin the four registry fossils and a healthy
  rejection, and a store test pins the normalized prior counts. This is an
  instrument repair, separate from threshold ratification.
- **Readback live (verified 2026-12-08).** `lineage_read` returns the
  `reliability` block for the E2 study and for direct probes; the running
  MCP child serves the E2 code. Phase 0(a) is met.

**Threshold ratification (operator gate).** The former provisional `0.95`
no-headroom threshold flagged **0/17** historical baseline seals, so it had no
observed discriminating power. Options, with historical flag impact: keep
`0.95` (0/17, conservative near-saturation only), `0.8` (1/17), or `0.75`
(3/17). **The operator ratified `0.75` on 2026-12-08.**
`budget_runs_per_variant = 2` was not census-tested because the census did
not extract registered-variant counts; it remains provisional.

### 11.2 E2 prospective study registration (proposed, not sealed, not run)

The prospective study is registered through the experimentation MCP and
stopped at the **experiment-seal human gate**. No prospective outcome has
been recorded.

- **Experiment:** `exp_375dcee9c17a494590d2e2db2337b4b9` (layer
  `scientific_hypothesis`, status `running` — variants registered and
  baseline measured; **unsealed**).
- **Design:** `design-spec-v1` `e2-reliability-prospective-2026-12-07`, a
  prospective cohort with a census-measured historical baseline. HT-R
  returned `compatible_scientific`; HT-RM returned `true`. The design and
  its candidate ledger are retained at
  `~/Documents/zk-data/e2-reliability-design-spec-2026-12-07.json`.
- **Variants:** baseline `var_033822a23d724e7baf58949d3a652801`
  (headroom-only, historical), challenger
  `var_b9e73c5053344c0d9d44be65e9db0520` (headroom + advisory readback,
  prospective).
- **Baseline fitness:** `fit_07cb7848956a4c1292f55946c4f99e39`, 35 runs,
  combined cycle rate 4/35 (no-headroom 2, measurement-void 2), citing the
  census artifact and its SHA-256.
- **Information adequacy.** Two-proportion sizing (α=0.05 two-sided,
  power=0.80) gives ≈61/group to detect elimination and ≈373/group to
  detect halving. At ~6 registrations/week, elimination is ≈10 weeks and
  halving ≈62 weeks. The sealed stopping rule targets elimination at
  N=61; halving is a separate continuation decision.
- **Phase 0 calibration (blocking).** Before any prospective proposal
  counts: (a) **met 2026-12-08** — `lineage_read` exposes the reliability
  block; (b) **met 2026-12-08** — `classify_selection_fossil` is implemented
  and pinned, and an independent all-registry audit reproduces the four
  cycle fossils (corrected pre-E2 denominator 4/36; the registered 4/35
  baseline stands as declared and the difference is disclosed at the seal
  gate); (c) **instrument ready, capture open** — the operator review log is
  stood up at `~/Documents/zk-data/e2-operator-review-log.json`
  (`e2-operator-review-log-v1`); Phase 0 acceptance needs three consecutive
  logged proposals. Phase 0 failure is `measurement_void`, not a negative
  result.
- **Instrument-change rule (operator-approved 2026-12-08).** From baseline
  measurement until seal/resolution, pre-seal changes are limited to (i)
  Phase 0 instrument repairs that reproduce the declared baseline and (ii)
  additive schema/readback fields that do not change flags, scores, the
  review protocol, or the estimand. Every such change is disclosed at seal.
  Any change to the review protocol, flags, estimand, or baseline requires
  revise/supersede and a new baseline, never silent continuation.
  `b6d08655` (outcome-instrument normalization) and `1fc8c7b3` (declared
  eval-set size/unit, no `SmallEvalSet` flag) are the disclosed pre-seal
  instrument changes; neither alters the registered 4/35 baseline or the
  advisory review protocol.
- **Seal packet for the operator.** Frozen contract (eval set, rubrics,
  fitness function, noise band, design spec), scientific-headroom
  attestation (`prospective_cohort_with_historical_baseline`; criterion:
  Phase 0 acceptance plus 61 prospective resolved seal-attempting
  experiments), budget `max_runs = 155`, the `named_human`
  `novel_design_rejection` disqualifier, and the 2026-12-08 census
  reconciliation (bad request id; corrected 4/36 denominator) as a
  baseline-measurement limitation. **Seal / revise / reject / stop is the
  operator's decision; the agent has not sealed.**
- **Supersession registered 2026-12-08.** The operator rejected the 4/35
  baseline, so the old registration could not seal. The packet at
  `~/Documents/zk-data/e2-superseding-registration-2026-12-08.json` is now
  executed: experiment `exp_b88393b03c4d45bdb9ad09d8ffd286f0` (running,
  unsealed), baseline variant `var_7f81db1cd5ec44db97a324a1498061a0`,
  challenger `var_5d4d16c1e1b54759a79583b2993507c9`, baseline fitness
  `fit_ae76058e0a454a64b0fdb2f59fc3ab78` (36 runs, 4/36), corrected
  baseline artifacts, the ratified `0.75` threshold disclosed as a flags
  change, and the formula-consistent stopping rule N=66 with
  `max_runs = 161`. The old `exp_375dcee9c17a494590d2e2db2337b4b9` is
  resolved `design_void` (`sel_046bfa4e641e418dbcffc7ad30037660`). Phase
  0(a)/(b) remain valid; Phase 0(c) restarts under the new registration
  because the review log is empty, and the seal gate stays closed until
  three consecutive proposals are logged.

### 11.3 E4 shadow calibration: tooling landed, study not run

The calibration arithmetic is now a pure, tested module
(`kask/crates/hkask-regulation/src/calibration.rs`): `brier_score`,
`reliability_bins`, and `calibration_report` over a pre-declared
`CalibrationCriterion` (minimum samples, bin count, count-weighted mean
reliability-bin tolerance, Brier reference). It computes diagnostics only;
it does not collect forecasts, define outcomes, or set
`ForecastBasis::calibrated`. Six unit tests pin perfect/reference/miscalibrated
behavior, bin boundaries, and the insufficient-sample refusal.

**Forecaster semantics revised 2026-12-08 (operator-approved).**
`EwmaForecaster` is now a deterministic base-rate forecaster over the shared
`timeout_event` / `saturation_event` predicates: the probability is the
EWMA-smoothed frequency of the horizon-level event over the trailing
`(t - horizon, t)` window, and the outcome is the same event over the forward
`(t, t + horizon]` window. Raw timeout count and utilization remain in
`ForecastBasis` as diagnostics, not probabilities. The predicates are the
single event definitions shared with the shadow outcome runner, so the
forecast target and the scored outcome cannot drift apart. The sensor remains
default-off and `calibrated` remains false.

**The shadow study itself remains proposed—not run.** This session has no
operational inference-snapshot stream and no forecast/outcome recording
sink: `InferenceCircuit` receipts are in-memory and trimmed by
`observe_since`, and the forecast sensor is default-off. Enabling it is a
**forecast-enablement human gate** requiring a shadow calibration report or
an explicit `uncalibrated` state plus a false-notify/attention assessment.
The remaining sequence is: (1) **landed 2026-12-08** — a bounded,
definition-scoped `ShadowRecorder` in `calibration.rs` (capacity-bounded,
one caller-asserted outcome per forecast, missing outcomes never imputed,
reports scoped to a named outcome definition; exported from
`hkask-regulation`, not wired to the sensor); (1b) **landed 2026-12-08** —
the baseline observation-window recorder: a `BaselineSnapshotSink` port in
`hkask-regulation`, a SQLCipher `BaselineSnapshotStore` in `kask_bridge`
(`agents/curator/baseline-snapshots.db`, `HKASK_BASELINE_SNAPSHOT_DB`
override, the shared `HKASK_DB_PASSPHRASE`, and a `managed_database_layout`
entry so inventory and passphrase rotation cover it), and a passive
per-sense-cycle tap in `CyberneticsLoop` wired at boot. It records
snapshots only: the forecast sensor stays default-off, `calibrated` stays
false, and no forecast is scored. The store's summary (count and
first/last `observed_at`) is the seal packet's explicit baseline-window
evidence. **Readback landed 2026-12-10:** `curator_status.baseline_window` exposes that summary through a shared `BaselineSummarySlot` over the same store, with explicit `pending`, `empty`, `collecting`, and `unavailable` states; no second database is opened and the sensor remains off. Pinned by `summary_slot_distinguishes_pending_empty_populated_and_unavailable`, `snapshot_carries_baseline_window_states`, and `status_renders_baseline_window_states`. **Coverage/climatology landed 2026-12-10:** the same readback now also exposes on-demand `baseline_coverage` and `baseline_climatology` (plus `baseline_analysis_error`): `hkask_regulation::baseline_climatology` scores per-snapshot forward 60 s horizon windows over the stored snapshots — overlapping; the issuing snapshot counts for timeout transitions but not saturation; a window with no future snapshot is missing, never a non-event — and reports raw timeout transitions, saturation snapshots, the largest observation gap, scored/missing windows, per-event rates, and the in-sample constant-rate Brier reference `p(1-p)`. The scan runs only when `curator_status` asks for it (the routine metacognition snapshot still carries only the cheap `baseline_window` summary, and a malformed payload surfaces as `baseline_analysis_error`, never silently healthy/empty). The numbers are provisional in-sample evidence for the outcome-definition/criterion seal gate: not a shadow score, `calibrated` stays false, the sensor stays off, and no efficacy or environmental-impact claim is made. Pinned by `baseline_climatology_counts_horizon_events_and_missing_windows`, `zero_event_baseline_has_zero_brier_reference_not_no_data`, and the climatology arms of the three readback pins above. **Operator decision 2026-12-09:** let the baseline accrue before
sealing; the initial ~10-minute zero-event window is not a representative
climatology reference. (2) seal the outcome definitions (what counts as a timeout or
saturation event within `horizon_secs`) and the calibration criterion
before scoring — a draft packet for that gate is at
`~/Documents/zk-data/e4-shadow-calibration-design-2026-12-08.md`; (3) run
the sensor Notify-only in shadow mode under operator approval; (4) compute
the report. No failed-call-cost, false-open, or
operator-benefit claim is made or implied.

No efficacy claim is made for E1 or E3. E2's prospective study and any later E4 advisory trial require the registered designs above. E4's calibration study is a measurement, not an efficacy claim; if it is used to support a comparative operational claim, it must be registered. Before any forecast is scored, the sealed calibration design declares the reliability-bin tolerance, minimum sample count, and Brier reference; `calibrated` is never set from an undeclared threshold chosen after seeing the forecasts.

---

## 12. Risks, privacy, rollback, and human gates

| Risk | Mitigation |
|---|---|
| Private memory leaks into traces or cloud embedding | No trace sink is in scope. Existing private-lane filters remain in the bridge; private-store candidates rank on private-store connectedness only. |
| Popularity cascade in ranking | Connectedness cap retained; heuristic remains the production policy. Learned ranking is deferred. |
| Goodhart on relevance labels | No learned labels are collected in this plan. A successor requires independent human relevance judgments with labeler identity/provenance; incumbent-selected IDs are not labels. |
| Reliability rules reject novel designs | Rules are advisory flags, not automatic rejection; thresholds are operator-tunable provisional settings; `SparseHistory` is explicit; missing features are never implicitly healthy. |
| Forecast becomes a self-fulfilling router or attention sink | Notify-only; default off; calibration-only evaluation; no actuator wiring; false-notify/attention assessment is part of the enablement gate; existing transition-oriented telemetry coalescing applies. |
| Tool-surface churn | No new tool. `lineage_read` gains a read-only block; the 8-tool surface pin and ontology dispatch are unchanged. |
| Cursor interference between forecast and resilience sensing | Separate snapshot port; shared non-destructive snapshot helper; a test proves snapshot reads do not trim receipts; the forecast path never calls `observe_since`. |
| Stale skill/docs drift | E3 updates the skill in the same change; docs updated with each surface change. |
| Rollback | Revert the domain's commits. There is no runtime compatibility path. No data migration is required. |

**Human gates are attention-budgeted, not a checkpoint at every phase.** Deterministic checks, characterization pins, and low-risk execution run unattended. A gate fires when a decision is consequential, irreversible, novel, or high-uncertainty. Routine decisions may be batched or delegated through a recorded grant; stop/veto is always available.

| Gate | Fires when | Evidence packet | Actions |
|---|---|---|---|
| Reliability settings change | Defaults or thresholds are changed | Current vs proposed values; validation results; historical flag impact on the registry sample/census; explicit provisional status | Accept / revise / reject / stop |
| Forecast enablement | Turning on the sensor or changing its threshold | Shadow calibration report or explicit `uncalibrated` state; false-notify/attention assessment; rollback path | Accept / revise / reject / stop |
| Experiment seal | Sealing an eval contract | Frozen contract, baseline headroom, budget, reliability flags, disqualifiers | Seal / revise / reject / stop |
| Experiment selection | Resolving an experiment | Fitness and final-evaluation reports, baseline diff, disqualifier outcomes, `algedonic_reference` | Select / reject / stop |
| Learned-ranker adoption (successor only) | A future learned ranker is proposed for production | Independent label provenance, sealed evaluation, baseline diff, false-injection/privacy audit, disable semantics | Accept / revise / reject / stop |

---

## 13. Deliverables and definition of done

- [ ] Safety Net Map with `RA-SN-1 = true` and production unchanged during pinning; E1 latency acceptance threshold declared before measurement. **Partial:** the map and threshold are recorded in §4.3 and the benchmark ran, but `RA-SN-1` is not asserted because the landed implementation has no transient-mutation receipts.
- [x] E3: usage contract tests + updated GEPA skill; measured token/latency with an honest `unmeasured` state when usage is absent; no dollar/energy claim.
- [x] E1: `ranking.rs` deep module, `RealMemoryPort` delegation, heuristic equivalence including stable ties, privacy/touch invariants, latency benchmark; Curator unchanged; no learned ranker, trace sink, or trainer.
- [x] E2: `reliability.rs` deep module with concrete rule model, configurable provisional settings, store read method, `lineage_read` reliability block, skill integration; no `SmallEvalSet`, no new tool. Census run and reconciled; prospective study registered, not sealed/run; threshold ratification pending the operator gate.
- [ ] Eval-set verified-count schema (task `52a39301`): the declaration-only contract landed first and was returned from Review under the operator's 2026-12-08 "checked" ruling. The replacement canonical `eval-set-v1` shape (`eval_set_schema` + `eval_set_unit` + non-empty `eval_set_items`) is in implementation: the registry counts the items, an optional declared size must match, non-canonical declarations are unknown, and a declared size outside the shape is refused. Additive guarded columns, `lineage_read` readback, and seal-fingerprint coverage are retained. `SmallEvalSet` remains absent pending a verified-size census and threshold ratification.
- [x] E4: `forecast.rs` deep module with concrete `EwmaForecaster`, cursor-isolated snapshot port and shared non-destructive helper, advisory sensor, metric/policy wiring, default off, calibration tooling, and a bounded definition-scoped `ShadowRecorder`. Shadow calibration report (**proposed—not run**); outcome definitions and criterion await the seal gate.
- [ ] `RA-CS-1 = true` for every domain; zero mixed commits.
- [ ] `RA-2 overall_status = "pass"` for every domain with observed command output.
- [ ] Docs updated: `kask/docs/reference/mcp-servers/experimentation.md`, regulation/memory references, settings reference, and this plan's lifecycle status. **Partial:** experimentation reference and this plan are current; regulation/memory reference pages were not re-audited in this pass.
- [x] Deferred work tracked: versioned eval-set schema task `52a39301-a10a-4604-9afd-8d5142cb803a` (design in Review); learned-ranker successor task `a544869e-6c33-4144-ac9a-8b1f29b16a1b`; E4 advisory-trial task `2c2469cc-050a-437f-bfe5-1c21d3f31a4c`.
- [x] No efficacy claim without a registered experiment; all unexecuted checks remain **proposed—not run**.

---

## 14. Operator decisions and remaining rulings

### 14.1 Decisions recorded in revision 0.2.0

| ID | Decision | Consequence |
|---|---|---|
| **Q1** | **E1 = seam only (A).** | `ranking.rs`, `RecallRanker`, `HeuristicRanker`, equivalence/privacy/touch tests, and `RealMemoryPort` delegation. `LinearRanker`, `RankerWeights`, trace sink, trainer, and learned efficacy claims move to a successor plan. |
| **Q2** | **E1 = bridge-only.** | `hkask-mcp-curator` keeps distance ordering; the deletion-test/diagram no longer implies Curator delegation; no second production ranker. |
| **Q3** | **E4 = calibration-only.** | Default-off, Notify-only; no failed-call-cost or false-open claim; advisory trial deferred; separate cursor-isolated snapshot port with one shared non-destructive helper; concrete `EwmaForecaster`. |
| **Q4** | **Remove `SmallEvalSet` now; track the schema work.** | `eval_set_size` is removed. Task `52a39301-a10a-4604-9afd-8d5142cb803a` on **Ongoing Work** covers the versioned eval-set declaration schema or explicit size field. |
| **Q5** | **E2 surface = extend `lineage_read` (B).** | Read-only `reliability` block; no 9th tool; no `health_snapshot` overload; CP4 pins and docs updated in place. |
| **Q6** | **Thresholds are settings, not constants.** | `kask.experimentation.reliability` exposes validated provisional defaults (`0.95`, `2×`). Statistical parameters are added only with a consuming procedure. Ratification awaits a full registry census. |
| **Q7** | **Gate contracts, attention-budgeted and risk-tiered.** | Gates fire at consequential/irreversible/novel/high-uncertainty decisions; evidence, alternatives, uncertainty, and accept/revise/reject/stop are named; routine work is not interrupted; batching/delegation allowed. |
| **Q8** | **Defer ontology rulings.** | No typed relational claims are added. Parasuraman candidates remain in research run `b2147ea36bba3110`; JEPA/RLHF/world-model/etc. remain coarse pending a later operator ruling. |

### 14.2 Remaining operator rulings

None block implementation of this revised scope. Future rulings are required only when the deferred work is activated: the learned-ranker successor plan, the E4 advisory trial, ratification of reliability thresholds after a registry census, a `SmallEvalSet` threshold after a declared-size census, and any typed ontology claims.

### 14.3 Decisions recorded in revision 0.3.1 (four-paper JEPA inquiry)

Research run `3f6d373214a65327` and the 2026-12-08 fresh-look inquiry are
the evidence record. The inquiry's candidate register and grill/essentialist
review are not a second execution plan.

| ID | Decision | Consequence |
|---|---|---|
| **Q9** | **No production JEPA module.** | P1-P4 supply research questions and evaluation constraints, not a current production mechanism. X1 individual counterfactual credit assignment is rejected as non-identifiable; C1/S2/S3/X2 are research-only with the triggers in Q11; E5 remains research-only, E6 not justified, E7 rejected. |
| **Q10** | **One plan, one board, no annex or probe cards.** | The four-paper evidence stays in the research run and this decision entry. No standalone annex, new backlog cards, separate ADR files, or X3 amendment to task `52a39301`. |
| **Q11** | **Dormant triggers, not active work.** | C1: next public embedding-model migration. S2/S3: resolved scenario forecasts plus a real trajectory representation. X2: paired item-level scores plus independent validity labels. A trigger opens a new task only if a consumer and operator approval exist. |
| **Q12** | **Task `52a39301` is reviewed on its own criteria.** | The stale `reliability.rs` header is corrected in review; no score/usage schema scope is added. `SmallEvalSet` remains absent pending a declared-size census and threshold ratification. |
| **Q13** | **`ShadowRecorder` is Serialize-only until persistence exists.** | `Deserialize` is removed because it would bypass constructor/mutation invariants; a validating `TryFrom` is required before any persistence path. |
| **Q14** | **No-headroom threshold ratified at `0.75`.** | Operator ruling 2026-12-08 over the 17-seal census (0/17 flagged at 0.95, 1/17 at 0.8, 3/17 at 0.75). `budget_runs_per_variant` remains provisional. This is a flags change under the §11.2 instrument-change rule and joins the E2 supersession required by the rejected 4/35 baseline. |
| **Q15** | **Eval-set size is verified, not declared.** | Operator ruling 2026-12-08. The declaration-only contract is returned from Review. One canonical `eval-set-v1` shape (`eval_set_schema`, `eval_set_unit`, non-empty `eval_set_items`); the registry counts the items; an omitted size is computed, a present size must match; non-canonical declarations are unknown and a declared size outside the shape is refused. |