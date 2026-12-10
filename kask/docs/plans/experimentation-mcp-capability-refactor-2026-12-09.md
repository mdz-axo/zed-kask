---
title: "Experimentation MCP Capability Recomposition — Refactor Architecture Plan"
audience: [architects, developers, operators, agents]
last_updated: 2026-12-09
version: "0.1.0"
status: "Implemented; evaluation pending"
domain: "Experimentation"
mds_categories: [domain, composition, trust, lifecycle]
---

# Experimentation MCP Capability Recomposition — Refactor Architecture Plan

> **IS vs OUGHT.** This is a proposed refactor plan. No production code is changed
> by this document. Baseline tests were run on 2026-12-09: 64
> `hkask-experimentation` tests, 16 `hkask-mcp-experimentation` unit tests, and
> 35 tool-behavior tests passed. The working tree contains unrelated
> modifications from other sessions; this plan's implementation must preserve
> them and stage only its own paths.

## 1. Decision and scope

### 1.1 Decision

Recompose the existing experimentation registry around five capabilities a
researcher understands:

1. **Frame the inquiry** — what are we trying to learn, and what may we do?
2. **Qualify the test** — why should anyone believe the measurement?
3. **Measure within the contract** — what happened, and what counts as evidence?
4. **Review the search** — what was tried, what was skipped, and should we
   continue, redirect, or stop?
5. **Resolve honestly** — what did we learn, who decided, and what happens next?

The eight-tool MCP surface remains. The registry remains a registry and lab
notebook; it does not become a search executor, an evaluator, or a paper
writer. No Sakana repository is imported as a runtime dependency.

### 1.2 In scope

- Deepen `hkask-experimentation` with capability-oriented types and read models.
- Keep `hkask-mcp-experimentation` as a thin adapter over the store.
- Add a typed continuation from a revised inquiry to the earlier experiment it
  continues, distinct from replay convergence.
- Distinguish baseline, admission, confirmation, and held-out measurements.
- Add a task-oriented `ReviewSnapshot` read model through `lineage_read`.
- Move selection preconditions that belong to the domain into the store so
  every caller receives the same protection.
- Specify exact Rust parity obligations for the Sakana measurement formulas
  that are candidates for a future bound executor.

### 1.3 Out of scope

- New MCP tools, a new MCP server, a Python/TypeScript runtime, a second clone
  or worktree, or a scheduler/sandbox/viewer/paper pipeline.
- Auto-adoption, automatic winner selection, unattended redirection, or any
  path that bypasses `algedonic_reference`.
- Porting AutoSim's code-genuineness classifier, dynamics heuristic, or
  `selectGated` fallback. The fallback is especially unsuitable for zed-kask:
  when no candidate is eligible, the honest result is no winner or an
  inconclusive/void outcome, not the least-bad ineligible candidate.
- Porting ShinkaEvolve's islands, bandits, prompt co-evolution, async runner,
  or reservation-based API-cost model.
- Porting AutoDiscoLS's NumPy `PCG64` bootstrap confidence interval into the
  registry. If a future report executor needs a bootstrap, it must declare its
  RNG and resampling contract; the registry must not pretend to authenticate it.
- Re-porting AI-Scientist-v3 rubric, ablation, variant-role, or sealed-final
  evaluation semantics that already live in zed-kask's Rust types and operator
  rulings.

### 1.4 Standing constraints

- Preserve the existing eight-tool contract unless a behavior slice explicitly
  changes it.
- One domain per commit; structure-only commits have unchanged assertions and
  green tests; behavior changes are separate commits (`RA-CS-1`).
- No backward-compatibility aliases or dual writes. Superseded paths are
  deleted in the same change.
- Library code uses validated types and `thiserror`; the MCP server maps typed
  errors and performs no domain arithmetic.
- Every formula port needs golden vectors and property tests before it is used.

## 2. Evidence baseline and frozen inventory

### 2.1 Baseline command and result

```text
cargo test -p hkask-experimentation -p hkask-mcp-experimentation --lib --tests
```

Observed on 2026-12-09: all 64 library, 16 server-unit, and 35 tool-behavior
tests passed. These are characterization/regression tests, not efficacy
experiments.

### 2.2 In-scope packages

| Package | Path | Role |
|---|---|---|
| `hkask-experimentation` | `kask/crates/hkask-experimentation` | Deep registry, validated domain types, read models |
| `hkask-mcp-experimentation` | `kask/mcp-servers/hkask-mcp-experimentation` | Thin MCP adapter over the eight tools |

### 2.3 Supporting packages

| Package | Path | Role |
|---|---|---|
| `hkask-storage` | `kask/crates/hkask-storage` | SQLCipher driver and transactions |
| `hkask-types` | `kask/crates/hkask-types` | `AnyJsonValue`, MCP error kinds |
| `hkask-rubric` | `kask/crates/hkask-rubric` | Rubric authority vocabulary |
| `hkask-bridge-ontology` | `kask/crates/hkask-bridge-ontology` | MCP tool ontology annotations |
| `hkask-mcp-server` | `kask/crates/hkask-mcp-server` | Server harness and tool dispatch |
| `hkask-mcp-test-support` | `kask/crates/hkask-mcp-test-support` | Tool-behavior test harness |
| `kask_bridge` | `kask/crates/kask_bridge` | Experimentation health consumer |

The inventory is frozen for this refactor. Re-freeze only on operator
direction. `hkask-regulation` is a consumer through the health bridge; it is
not edited by this plan.

### 2.4 Current-state anchors

- Eight tools are registered and schema-pinned:
  `kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:350-817`,
  `src/hkask_mcp_experimentation.rs:139-183`.
- `ExperimentProposal` has thirteen fields and borrows caller data:
  `kask/crates/hkask-experimentation/src/store.rs:109-125`.
- Experiment, variant, fitness, final-evaluation, and selection records are
  public storage-shaped types: `src/types.rs:654-848`.
- `lineage_read` performs separate reads and adds the reliability block:
  `kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:704-766`.
- `reliability_features` re-reads the same records independently:
  `kask/crates/hkask-experimentation/src/store.rs:1572-1618`.
- Affirmative selection preconditions (seal and recorded runs) live partly in
  the MCP handler: `src/server.rs:604-683`; the store independently enforces
  review references and disqualifiers: `src/store.rs:1276-1370`.
- The seal fingerprint covers `eval_set`, `fitness_fn`, `noise_band`,
  `rubrics`, and `design_spec`, in that key order and including object key
  order: `src/store.rs:1038-1056`. Continuation and measurement-stage metadata
  must not silently alter this fingerprint.
- Budget and run-ref disjointness are enforced in one write transaction:
  `src/store.rs:768-860`.

## 3. Safety net (`ra-safety-net`)

Existing tests already pin the change points, so the refactor enters at
`ra-explore` rather than inventing a duplicate characterization layer.

| ID | Change point | Live pins |
|---|---|---|
| `CP1` | Declaration and replay convergence | `experiment_key_converges_replays`, `experiment_key_refuses_a_different_payload`, tool replay tests |
| `CP2` | Variant roles and ancestry | `variant_roles_are_enforced_one_baseline_and_parented_ablations`, `ancestry_walks_parents_oldest_first`, tool variant tests |
| `CP3` | Seal, headroom, fingerprint, baseline fitness | `seal_freezes_the_contract_and_gates_challengers`, `seal_fingerprint_is_deterministic_over_the_contract`, `seal_fingerprint_computation_is_pinned`, property tests |
| `CP4` | Budget and disjoint held-out refs | `budget_refusal_at_the_boundary`, `fitness_budget_counts_final_evaluations_too`, `final_evaluation_requires_seal_disjointness_and_budget`, `held_out_run_refs_are_not_reused_in_either_direction`, property tests |
| `CP5` | Selection vocabulary, disqualifiers, human review | `every_scientific_outcome_is_stored_as_itself`, `concurrent_selections_record_exactly_one_fossil`, `affirmative_selection_requires_disqualifier_evidence_ref_and_named_human_review`, `acn_disqualifier_void_refusal` |
| `CP6` | Read surfaces | `lineage_read_returns_the_same_sections_for_either_id`, `design_spec_is_exposed_through_lineage_and_population`, `population_summaries_returns_compact_fields` |
| `CP7` | Reliability readback | `reliability_readback_uses_typed_registry_fields`, `reliability_features_carry_verified_eval_set_size`, reliability unit tests |

Before each behavior slice, add a failing test at the same seam. Mutation
receipts are required for the new behavior: the test must fail when the new
check is removed or inverted. A surviving mutant stops that slice.

`RA-SN-1` is not asserted retrospectively for this plan. The existing pins are
real; the new mutation receipts will be produced during implementation.

## 4. Exploration and deepening

### 4.1 Friction observed

| ID | Friction | Evidence | Severity |
|---|---|---|---|
| `F1` | Storage concepts, not researcher capabilities, organize the public types | `src/types.rs:654-848` | Medium |
| `F2` | The same experiment records are read once by `lineage_read` and again by `reliability_features` | `src/server.rs:715-755`; `src/store.rs:1572-1618` | Medium |
| `F3` | Selection preconditions are split between MCP handler and store | `src/server.rs:604-683`; `src/store.rs:1276-1370` | High |
| `F4` | Admission and confirmation measurements are indistinguishable in the fossil record | `FitnessRecord` has no stage field, `src/types.rs:741-763` | High |
| `F5` | A revised inquiry has no typed link to the inquiry it continues; replay keys answer a different question | `ExperimentRecord`, `src/types.rs:654-690` | High |
| `F6` | `lineage_read` exposes storage sections, not a review-ready projection | `src/server.rs:740-763` | Medium |

### 4.2 Deletion tests

| Candidate | Delete it: what happens? | Verdict |
|---|---|---|
| Read-model projection | Both `lineage_read` and reliability reimplement the same record loading and consistency rules | **Earns its keep** |
| Store-side selection preconditions | Any future caller can bypass the MCP handler's seal/evidence checks | **Earns its keep** |
| `MeasurementStage` | Callers cannot tell whether a score came from admission, confirmation, or held-out data | **Earns its keep** |
| `continues_experiment_id` | Revised experiments lose their scientific ancestry or abuse replay keys for a different purpose | **Earns its keep** |
| Five capability wrapper modules with no behavior | Complexity vanishes; the store and types remain the real interface | **Delete — do not create** |
| A `ReviewSnapshot` that only re-serializes existing records | It adds a second shape with no new invariant | **Delete unless it computes budget, stage coverage, and evidence distinctions** |
| A math module inside the registry | No production caller; evaluation belongs to bound executors | **Delete from this refactor; specify parity for a future executor** |

### 4.3 Deepened shape

The store remains one deep module. New library modules own only the concepts
and invariants they can hide:

- `framing`: continuation and consent-bearing declaration values.
- `measurement`: measurement-stage derivation and evidence/assumption view.
- `read_model`: one consistent read of an experiment and its records.
- `review`: pure projection of a read model into a `ReviewSnapshot`.
- `reliability`: existing advisory features, now projected from the read model.

The MCP server calls the store/read model and formats results. It does not
reimplement domain rules.

### 4.4 Seam and adapters

- **Production seam:** `ExperimentationStore` methods over the SQLCipher driver.
- **Read seam:** `ExperimentationStore::read_model(experiment_id)` returns the
  crate-private `ExperimentReadModel`.
- **Review adapter:** `ReviewSnapshot::from_read_model(&ExperimentReadModel)` is
  pure and deterministic.
- **MCP adapter:** `lineage_read` serializes the read model and review snapshot;
  `population_query` keeps its compact summary shape plus continuation.
- **Test adapter:** in-memory and file-backed stores exercise the same public
  store seam used by the MCP tools.

## 5. Duplication audit (`ra-audit`)

| Operation | Surfaces | Classification | Extraction decision |
|---|---|---|---|
| Load one experiment's records | `lineage_read` and `reliability_features` | **Divergent duplicate reads** | One crate-private `ExperimentReadModel`; both surfaces project from it |
| Affirmative selection preconditions | MCP handler and store | **Surface-only business logic** | Move seal/recorded-run checks into `record_selection_with_outcomes`; delete handler block |
| Population filtering | `population` and `population_summaries` | **Identical filter construction** | Extract one private filter builder; keep the two projections |
| Variant ancestry | `lineage_read` and `variant_register` validation | **Divergent** | Keep; one is a read projection and the other is a write invariant |
| Reliability assessment | `reliability.rs` and store orchestration | **Identical** | Keep concrete `RuleBasedReliabilityModel`; do not introduce a trait |
| Tool request types vs store proposal | MCP request and `ExperimentProposal` | **Pass-through adapter** | Keep at the MCP boundary; validate into domain values inside the library |

```mermaid
erDiagram
    EXPERIMENTATION_STORE ||--|| EXPERIMENT_READ_MODEL : "loads"
    EXPERIMENT_READ_MODEL ||--|| REVIEW_SNAPSHOT : "projects"
    EXPERIMENT_READ_MODEL ||--|| RELIABILITY_FEATURES : "projects"
    MCP_LINEAGE_READ ||--|| EXPERIMENT_READ_MODEL : "reads"
    MCP_LINEAGE_READ ||--|| REVIEW_SNAPSHOT : "exposes"
    MCP_SELECTION_RECORD ||--|| SELECTION_INVARIANTS : "delegates"
    EXPERIMENTATION_STORE ||--|| SELECTION_INVARIANTS : "enforces"
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-PLAN-EXPERIMENTATION-READMODEL-001
verified_date: 2026-12-09
verified_against: kask/crates/hkask-experimentation/src/read_model.rs:79; kask/crates/hkask-experimentation/src/review.rs:90; kask/crates/hkask-experimentation/src/reliability.rs:122; kask/crates/hkask-experimentation/src/store.rs:1361; kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:577,647
status: VERIFIED
-->

**Dependency direction:** MCP → store/read model → storage; read-model types
and review projections depend on domain records, never on the MCP server. No
cycle is introduced: the store loads the read model, the review module projects
it, and the server serializes it.

## 6. Migration plan (`ra-strangle`)

### Slice 0 — Baseline and plan commit

- Record the baseline test result above.
- Add this plan under `kask/docs/plans/`.
- No production edits.

### Slice 1 — One read model (structure-only)

**Files**

- Add `kask/crates/hkask-experimentation/src/read_model.rs`.
- Edit `src/hkask_experimentation.rs`, `src/store.rs`, `src/reliability.rs`,
  `kask/mcp-servers/hkask-mcp-experimentation/src/server.rs`.

**Changes**

- Define crate-private `ExperimentReadModel` with the experiment, seal, variants,
  fitness records, final evaluations, selections, derived budget totals, and
  the bounded prior-outcome view reliability already uses.
- Add `ExperimentationStore::read_model(experiment_id)` and use it from
  `lineage_read` and reliability orchestration.
- Keep the `lineage_read` JSON shape unchanged in this slice.
- Keep `population` and `population_summaries` output unchanged; extract only
  their private filter construction.

**Tests**

- Existing CP2–CP7 tests remain green with unchanged assertions.
- Add a read-model consistency test: records in the model equal the individual
  store reads, including empty and resolved experiments.

**Deletes**

- Delete duplicate record-loading logic in `reliability_features` and the MCP
  `lineage_read` path.

### Slice 2 — Selection invariants belong to the store (structure-only)

**Files**

- Edit `kask/crates/hkask-experimentation/src/store.rs`,
  `src/types.rs`, `kask/mcp-servers/hkask-mcp-experimentation/src/server.rs`,
  and the two test suites.

**Changes**

- Move the affirmative seal and recorded-run preconditions from the MCP
  handler into `record_selection_with_outcomes`.
- Preserve existing error classification and message text with typed
  `SelectionWithoutEvidence`/existing seal errors.
- Leave resolution parsing and MCP error mapping in the adapter.
- Do not add a `Resolution` trait or a second resolution type.

**Tests**

- Existing tool-behavior tests stay green.
- Add store-level tests proving the same refusals occur without the MCP
  adapter, and that non-affirmative/void outcomes remain open on unsealed
  experiments.

**Deletes**

- Delete the handler-only precondition block at `server.rs:604-683`.

### Slice 3 — Typed continuation of an inquiry (behavior)

**Files**

- Edit `types.rs`, `store.rs`, `server.rs`, `read_model.rs`,
  `reliability.rs`, tool-behavior tests, and the MCP reference doc.

**Wire shape**

- `experiment_propose` gains optional `continues_experiment_id`.
- `ExperimentRecord` and `ExperimentSummary` expose it.
- `lineage_read` exposes the parent id; the review snapshot may show the
  parent's resolution summary.
- `experiment_key` still means "the same declaration retried." Continuation
  means "a revised inquiry follows an earlier one."

**Invariants**

- The referenced experiment must exist; otherwise `ContinuationNotFound`
  (`not_found`).
- Blank ids are refused. A continuation does not copy the parent's seal,
  variants, runs, budget, or resolution.
- Continuation is not included in the seal fingerprint; it is inquiry
  metadata, not measurement-contract content.
- A continuation may point to a resolved or running experiment. Redirecting
  an active loop is a human decision represented by the new declaration, not
  an automatic mutation of the parent.
- A new experiment receives its own id before the parent is checked, so it
  cannot name itself as parent. On replay, the continuation must equal the
  stored value; a changed or self-referential continuation is refused, which
  closes the remaining cycle path.

**Tests**

- Continue a resolved experiment and verify both records remain independent.
- Continue a running experiment without changing its status.
- Missing parent, blank parent, and replay with a different continuation.
- Population and lineage readback carry the parent id.

### Slice 4 — Measurement stages and evidence discipline (behavior)

**Files**

- Edit `types.rs`, `store.rs`, `server.rs`, `read_model.rs`,
  `review.rs`, tests, and the MCP reference doc.

**Types**

```rust
pub enum FitnessKind {
    Admission,
    Confirmation,
}

pub enum MeasurementStage {
    Baseline,
    Admission,
    Confirmation,
    HeldOut,
}
```

`fitness_record` accepts optional `kind` (default `admission`), not a
caller-supplied `baseline` or `held_out`. The store derives:

- pre-seal baseline fitness → `Baseline`;
- post-seal fitness with `kind = admission` → `Admission`;
- post-seal fitness with `kind = confirmation` → `Confirmation`;
- `final_evaluation_record` → `HeldOut` in the read model.

A confirmation must cite the seal; a pre-seal confirmation is refused.

**Evidence discipline**

- `runs` remain caller-asserted evaluator report references, not authenticated
  facts.
- `declared_assumptions` remain explicitly unverified statements.
- `ReviewSnapshot` presents those as separate fields and labels them. Do not
  add a second evidence column that duplicates `runs` and
  `declared_assumptions`.

**Storage**

- Add `stage` to `fitness_records` with a guarded additive column. New writes
  store the derived stage. Legacy rows derive `Baseline` when `seal_id` is
  NULL and `Admission` otherwise; no fabricated backfill.

**Tests**

- Baseline, admission, confirmation, and held-out stage derivation.
- Confirmation without a seal is refused.
- Existing budget and run-ref rules are unchanged.
- Review snapshot separates report refs from assumptions.

### Slice 5 — Review snapshot through `lineage_read` (behavior)

**Files**

- Edit `read_model.rs`, add `review.rs`, edit `server.rs`, tests, and docs.

**Shape**

```rust
pub struct ReviewSnapshot {
    pub experiment_id: String,
    pub status: ExperimentStatus,
    pub contract: ContractReview,
    pub budget: BudgetReview,
    pub variants: Vec<VariantReview>,
    pub evidence: EvidenceReview,
    pub resolution: Option<ResolutionReview>,
}
```

`ContractReview` carries seal state/fingerprint/headroom; `BudgetReview`
carries `max_runs`, `recorded_runs`, and `remaining_runs`; `VariantReview`
carries role, parent, stage counts, and latest scores; `EvidenceReview`
separates `evaluator_report_refs` from `declared_assumptions`; and
`ResolutionReview` carries the typed outcome and review reference.

**Behavior**

- Add a `review` block to `lineage_read`; leave existing sections intact.
- `population_query` adds `continues_experiment_id` to each summary only.
- The snapshot is deterministic and read-only. It does not rank a winner or
  recommend adoption.

**Tests**

- Stage counts and remaining budget are correct at boundaries, including
  exactly-at-budget and exhausted.
- Empty/unsealed/resolved experiments are represented honestly.
- Variant reads return the parent experiment's review, matching the existing
  reliability semantics.

### Slice 6 — Documentation, skill contracts, and deletion pass

**Files**

- `kask/docs/reference/mcp-servers/experimentation.md`
- `.agents/skills/hypothesis-testing/SKILL.md`
- `.agents/skills/experimental-design/SKILL.md` where the continuation and
  measurement-stage language belongs
- `DIVERGENCE.md` D86 row, coordinating with the session that already has it
  modified
- `kask/docs/research/experimentation-reference-model.md`, coordinating with
  its concurrent edits

**Changes**

- Describe the five capabilities before the eight-tool inventory.
- Show continuation, stage, review, and evidence examples.
- Delete superseded explanatory text that describes a flat tool list only.
- Update the active predecessor plan
  `predictive-curator-experimentation-refactor-plan-2026-12-07.md` only by
  cross-reference; do not rewrite another session's history.

### Slice M — Executor math parity (conditional, not part of the registry)

Implement only when a real executor binding needs these functions. Place the
pure module in that executor crate, not in the MCP server, and satisfy the
parity contract in §7. The registry may store the resulting scores and report
references; it must not execute the search.

## 7. Mathematical translation contract

The primary formula source is
`SakanaAI/AutoDiscoLS/autodiscols/metrics.py` at
`1f20550c406b4d1f77041fecc67de29651f3ef61`, with independent assertions in
`tests/test_metrics.py` at the same commit. AutoSim's selection gate is
TypeScript, not Python; the rest of the repositories are orchestration. The
translation below is semantic, not a syntax transliteration.

### 7.1 Accuracy gate

Python:

```python
r_hat = float(r_hat) if r_hat is not None and math.isfinite(float(r_hat)) else math.inf
reached = r_hat / max(float(r_star), R_FLOOR) <= 1.0 + float(eps)
```

with `R_FLOOR = 1e-10`.

Rust obligations:

- `residual_quality(r_hat: Option<f64>, r_star: f64, eps: f64)` maps non-finite
  `r_hat` to a failed result and an infinite diagnostic, never to a passing
  value.
- The comparison is inclusive: `r_hat / max(r_star, 1e-10) <= 1 + eps`.
- `r_star = 0` is gradeable through the floor.
- Reject non-finite `r_star`/`eps` at validation rather than reproducing a
  host-language accident.
- Use `Option<f64>` for undefined aggregate results instead of NaN in the
  public API; convert to JSON `null` only at serialization.

Golden vectors:

| Input | Expected |
|---|---|
| `r_hat = 1 + eps`, `r_star = 1`, `eps = 1e-3` | `reached = true` |
| `r_hat = 1 + 1.01eps` | `reached = false` |
| `r_hat = NaN`, `+inf`, or `None` | `reached = false`, diagnostic `inf` |
| `r_hat = 0.5e-10`, `r_star = 0` | `reached = true` |
| `r_hat = 2e-10`, `r_star = 0` | `reached = false` |

### 7.2 Anchor-relative score

Python constants:

```text
R_FLOOR = 1e-10
TAU = -5.0
TAIL_MULT = 10.0
t_anchor_floor = 1e-12
```

For instance `i`, let the non-missing runs be `R_i`. Define:

```text
tail(r) = r.reached AND r.t > 10 * max(r.t_anchor, 1e-12)
solved(i) = |R_i| >= repeats
            AND every r in R_i reached
            AND no tail(r) in R_i
f = mean over solved i of -log2(median over r in R_i of r.t / max(r.t_anchor, 1e-12))
score = max(f, TAU)                         if n_solved = k
        TAU - (k - n_solved) + sigmoid(f)   otherwise
speedup = 2^f                               when f exists
```

`sigmoid(None) = 0`, not `sigmoid(0) = 0.5`; `speedup = None` when there are no
solved instances. `n_tail` counts only reached runs that violate the tail
rule.

Rust obligations and deliberate divergences:

- Require `repeats > 0` and at least one instance. Python can construct a
  degenerate `repeats = 0` call; Rust must reject it rather than reproduce
  empty-median/undefined behavior.
- Use a stable logistic implementation. Python's `1 / (1 + exp(-f))` can
  overflow for very negative `f`; Rust must return the mathematically correct
  limit, not a panic or infinity.
- Preserve strict `>` for the tail test, inclusive `>=` for run count, and the
  one-level-per-unsolved ladder. Solving one more instance must always beat
  any speed difference within the previous level.
- Use an even-count median that averages the two middle values, matching
  `statistics.median`/`numpy.median`.
- Keep `n_solved`, `n_instances`, `n_tail`, and `speedup` as explicit outputs.
- `TAU`, `TAIL_MULT`, and the anchor floor are validated parameters of the
  score specification, not mutable globals. The Python tests monkeypatch
  `TAIL_MULT`; Rust tests pass a different configuration.

Golden vectors:

| Input | Expected |
|---|---|
| 10 instances, all solved at ratio `q` | `score = max(-log2(q), -5)`, `speedup = 1/q`, `n_solved = 10`, `n_tail = 0` |
| 10 instances, 9 solved, any tested speed | `-6 < score < -5` |
| 10 instances, none solved | `score = -15`, `speedup = None` |
| All instances at ratio `2^8` with the tail rule disabled | `score = -5`, `speedup = 2^-8`; still above every partial candidate |
| Empty instance list | typed error |
| One instance has fewer than `repeats` runs, including a `None` run | that instance is unsolved |
| A reached run with `t = 10.1`, `t_anchor = 1`, other repeats at 0.5 | `n_tail = 1`, instance unsolved, score on the ladder |
| A run with `reached = false`, `t = 50`, `t_anchor = 1` | `n_tail = 0`, instance unsolved |
| Ten varied ratios with jittered repeats | score equals the independent median-then-geometric-mean calculation to `1e-12` relative tolerance |

Property tests:

- `score >= TAU` whenever every instance is solved.
- Every candidate with `j` unsolved instances scores strictly below every
  candidate with `j-1` unsolved instances.
- Within one unsolved level, score is strictly monotone in speed.
- Adding a shared multiplicative slowdown to both candidate and anchor leaves
  the score unchanged (up to floating tolerance).
- Reversing candidate and anchor negates `f` and inverts the ratio.

### 7.3 Runtime aggregation

Translate the three distinct operations without collapsing them:

| Operation | Required semantics |
|---|---|
| `per_matrix` | Median over repeats for each matrix |
| `ensemble_mean` | Mean of per-matrix medians, converted to ms; standard error is sample `sd/sqrt(n)` (`ddof = 1`), undefined with fewer than two finite matrices |
| `paired_ratio` | Natural-log mean over shared matrices, exponentiated; sample standard error of log ratios (`ddof = 1`); skip nonpositive times and matrices not present for both methods |

Golden vectors:

| Input | Expected |
|---|---|
| 9 matrices at 1 s and one at 5 s | ensemble mean `1400 ms` |
| 10 matrices at 1 s, one repeat per matrix inflated to 50 s | ensemble mean `1000 ms` |
| One matrix at 1 s | mean `1000 ms`, standard error undefined |
| Ratios `[1, 2, 4, 8]` against 1 | geometric mean `sqrt(8)`; `-log2(ratio)` equals the mean of per-matrix `-log2` scores |
| `a/b` and `b/a` | product `1` |
| Candidate `[1, 2, 0, 5]`, anchor `[1, 1, 1]` | ratio `sqrt(2)`; zero and unpaired entries excluded |
| No shared positive-time matrices | ratio and SE undefined, not zero |
| One shared matrix | ratio defined, SE undefined |

`paired_ratio` in this plan returns the point estimate and standard error
only. The Python bootstrap CI is a report-executor concern; if adopted, its
seeded resampling contract must be declared and tested separately.

### 7.4 What not to translate

- AutoSim `selectGated` (`src/selection/dynamicsGate.ts` at
  `52c3e9ace566c3cdad1a31a5daac601fb571c0de`) is domain-specific and its
  no-pass fallback would create an ineligible winner. zed-kask already has
  non-compensable disqualifiers; the correct no-pass result is no selection or
  an honest void/inconclusive resolution.
- AutoSim code genuineness, persistence detection, and `valDynamicsPenalty`
  depend on simulator/code parsing. Keep them in a simulator executor.
- ShinkaEvolve's `max_api_costs` is a reservation-based soft budget over
  provider cost. The registry's `budget.max_runs` is an exact run-count
  ceiling. Do not interchange them.
- AI-Scientist-v3's rubric authority and final-evaluation evidence semantics
  are already represented in zed-kask's derived ontology and registry. The
  Rust code is canonical for this refactor.

## 8. MCP contract deltas

| Tool | Delta |
|---|---|
| `experiment_propose` | Optional `continues_experiment_id`; description explains continuation vs replay |
| `variant_register` | None |
| `experiment_seal` | None |
| `fitness_record` | Optional `kind: admission \| confirmation`; default `admission`; server derives baseline/held-out stages |
| `final_evaluation_record` | None; read model labels it `held_out` |
| `selection_record` | Same wire shape; preconditions now enforced by the store |
| `lineage_read` | Adds `review`; existing sections remain |
| `population_query` | Adds `continues_experiment_id` to summaries |

The tool-surface pin remains exactly eight. Every new optional field must be
described in the live schema and closed to unknown fields. Every new error
must map to a named MCP kind.

## 9. Verification plan

### 9.1 Focused checks after each slice

```text
cargo test -p hkask-experimentation --lib
cargo test -p hkask-mcp-experimentation --lib --tests
./script/clippy -p hkask-experimentation -p hkask-mcp-experimentation
```

### 9.2 Additional checks

- `cargo test -p hkask-mcp-experimentation --test tool_behavior` — wire
  behavior and schema closure.
- `cargo test -p hkask-experimentation store::tests::prop_tests` — budget and
  disjointness invariants.
- `cargo test -p kask_bridge experimentation` — the health bridge and
  registration still read the same registry shape.
- `bash kask/scripts/check-skill-lisp-forms.sh` — only if skill/template text
  carrying gate forms changes; unrelated skill edits do not imply a run.

### 9.3 RA gates

- `RA-1`: `decision = "proceed_to_refactor"` returned
  `["proceed_to_refactor", "ra-audit"]` in this planning session.
- `RA-CS-1`: each commit series is classified `structure` or `behavior`, zero
  `mixed`, with green tests between.
- `RA-2`: final verification reads the actual checklist; missing evidence is
  `unmeasured`, never a pass.

### 9.4 Target-condition evidence

| Target | Evidence |
|---|---|
| Five capabilities are understandable without storage vocabulary | Updated tool descriptions, reference doc, review example |
| Registry and MCP remain thin and deep | Public-item inventory, deletion-test notes, adapter diff |
| Continuation is not replay | Store and tool tests for independent lineage |
| Measurement stages are truthful | Stage derivation tests, review snapshot output |
| Human review remains mandatory for affirmative resolution | Store tests and `AffirmativeSelectionMissingReview` pins |
| No new tool or server | Tool-surface pin remains 8 |
| Math semantics are not mistranslated | Golden-vector and property tests in the future executor crate |

## 10. Risks and operator decisions

1. **Schema growth.** Continuation and stage are additive metadata. Reject any
   temptation to put a general search DSL in `design_spec`.
2. **Read-model overreach.** `ReviewSnapshot` must not become a second
   registry. Delete fields that only duplicate existing records.
3. **Fingerprint confusion.** Continuation and measurement stage stay out of
   the seal fingerprint. Any future change to fingerprint inputs requires an
   explicit migration and re-seal policy.
4. **Concurrent working-tree edits.** `DIVERGENCE.md`,
   `experimentation-reference-model.md`, and the active predecessor plan are
   already modified. Implementation must stage only its own hunks and preserve
   the other session's work.
5. **Math placement.** The registry must not grow an evaluator. If an operator
   wants server-verified arithmetic, that is a new design decision requiring a
   concrete raw-observation schema and a threat model for caller-supplied
   observations; it is not smuggled into this refactor.
6. **Efficacy claims.** Any claim that the new review surface improves
   research quality, speed, diversity, or safety requires the sealed
   `experimental-design` → `hypothesis-testing` lifecycle. The tests in this
   plan are regression and conformance checks only.

## 11. Acceptance checklist

- [x] Baseline 64 + 16 + 35 tests were run and observed green.
- [x] `RA-1` routed the explicit proceed decision to `ra-audit`.
- [x] Structure-only commits preserve assertions and behavior — commits
      `ca6f5665` and `91b72f47` were tested at their respective states
      (67 then 76 library tests; 35 then 38 tool-behavior tests); docs commit
      `64c2da53` is behavior-preserving.
- [ ] Behavior slices have failing-first tests and mutation receipts —
      mutation receipts are observed; red-before-green evidence was not
      captured for every behavior slice.
- [x] `lineage_read` and reliability share one read model.
- [x] Affirmative selection preconditions are enforced by the store.
- [x] Continuation is distinct from replay and preserves independent seals.
- [x] Baseline, admission, confirmation, and held-out stages are distinguishable.
- [x] `ReviewSnapshot` shows budget, stage coverage, evidence/assumptions,
      contract, and resolution without ranking a winner.
- [x] The eight-tool surface and `algedonic_reference` invariant remain.
- [x] No Python/TypeScript runtime or Sakana dependency is added.
- [x] The mathematical parity specification is honored by any future executor
      implementation, including its deliberate divergences and undefined-value
      semantics. No executor was added in this change; Slice M is authorized
      but blocked on its executor target (see §13).

## 12. Implementation evidence (2026-12-09)

**Status.** Slices 1–6 are implemented and committed. The code series is
`ca6f5665` (structure: read model + store selection invariants) →
`91b72f47` (behavior: continuation, measurement stages, review snapshot),
followed by the documentation/evidence commits. `RA-CS-1` passes over the
observed list. Slice M was not implemented: the registry still executes no
evaluator math.

A post-implementation cleanup pass removed the test-only
`reliability_features` wrapper from `ExperimentationStore` (the tests now
project directly from the read model), the unused
`PriorOutcomeView::population_bound` field, and the unused
`FitnessKind::as_str`/`FromStr` impls. The cleaned state remains green.

**Observed commands and results.**

| Command | Observed result |
|---|---|
| `cargo test -p hkask-experimentation -p hkask-mcp-experimentation --lib --tests` (baseline, before edits) | 64 library, 16 server-unit, 35 tool-behavior passed |
| `cargo test -p hkask-experimentation --lib` (final) | 76 passed |
| `cargo test -p hkask-mcp-experimentation --lib --tests` (final) | 16 server-unit + 38 tool-behavior passed |
| `cargo test -p hkask-mcp-experimentation --test tool_behavior` (final) | 38 passed |
| `cargo test -p hkask-experimentation store::tests::prop_tests` (final) | 2 passed |
| `cargo test -p kask_bridge experimentation` (final) | 2 passed |
| `./script/clippy -p hkask-experimentation -p hkask-mcp-experimentation` (after each slice and final) | clean; `cargo machete` and unused-dependency checks clean |
| `./script/clippy -p hkask-experimentation -p hkask-mcp-experimentation -p kask_bridge` (final) | clean, including the changed bridge test call site |
| `bash kask/scripts/check-mcp-tool-tests.sh && bash kask/scripts/check-mcp-registration.sh && bash kask/scripts/check-no-python.sh && bash kask/scripts/check-string-errors.sh` | all exited 0; 11 servers checked / 0 failed, zero Python, no `Result<_, String>` |

**Mutation receipts.** Each mutant was applied transiently, the named test
failed for the stated reason, and the source was restored before the next
slice.

| Behavior | Mutant | Observed failing test |
|---|---|---|
| Store-side affirmative selection preconditions | `if is_affirmative` → `if false && is_affirmative` | `affirmative_selection_preconditions_are_enforced_by_the_store` accepted an unsealed affirmative selection |
| Continuation parent existence | parent check replaced with `None::<&str>` | `continuation_requires_an_existing_nonblank_parent` accepted `exp_missing` |
| Confirmation stage derivation | `Confirmation` mapped to `Admission` | `measurement_stages_are_derived_from_seal_state_and_kind`: left `Admission`, right `Confirmation` |
| Review remaining budget | `max_runs.saturating_sub(recorded_runs)` → `max_runs` | `review_snapshot_represents_empty_unsealed_and_budget_boundaries`: remaining 3 instead of 0 |

**Gate evidence.**

- `RA-1`: `proceed_to_refactor` → `["proceed_to_refactor", "ra-audit"]`.
- `RA-CS-1`: `true` over `ca6f5665` (structure),
  `91b72f47` (behavior), `64c2da53` (structure), and the final
  documentation/evidence commit (structure); zero mixed commits and green
  tests between.
- `RA-2`: `overall_status = partial`, `target_condition_status = met`, 17
  checklist items: 16 done, 0 not done, 1 unmeasured (failing-first
  red-green evidence).
- `idiomatic-rust`: `IR-2` = `converged`. The baseline is the parent commit
  before the refactor; the proposal is the committed HEAD. Both clippy
  captures exited 0 with `open_codes: []`, `compile_errors: 0`,
  `new_lints: 0`, `unsafe_lines: 0`; LSP `find_references` examined
  `FitnessKind` (57 references) and `MeasurementStage` (42), and
  `get_code_actions`/`go_to_definition` were available. No Miri run was
  needed because the unsafe grep found no matches.

**Deviations and extra call sites.**

- Mutation receipts prove the new tests can fail, but not every behavior
  slice was executed with a captured red-before-green cycle before its
  implementation. That failing-first evidence is reported unmeasured rather
  than reconstructed after the fact.

## 13. Operator authorization follow-up (2026-12-09)

**Derived rulings.** The operator authorized the two requested derived
registry rulings. `kask/crates/hkask-bridge-ontology/src/derived.rs` now
carries `run_budget` and `continuation` with constituents resolving to
published anchors (experiment, run, hypothesis), explicit identities, and
`operator ruling 2026-12-09` authority. The new
`capability_refactor_rulings_resolve_with_authority` test covers canonical
terms and aliases; `cargo test -p hkask-bridge-ontology` passes 122 unit +
4 literal-guard tests.

**Slice M is authorized but blocked on its executor target.** The plan's
condition is a real executor binding that needs the formulas, with the pure
module placed in that executor crate. The workspace has no such binding:
`dme-harness` is the direct-model-edit instrument, and the design templates
only describe executor bindings. No formula has been added to
`hkask-experimentation`, the MCP server, or an invented executor. The
operator decision required is the executor crate/binding that will consume
`residual_quality`, the anchor-relative score, and runtime aggregation; once
named, §7's golden vectors and property tests can be implemented there.

**RA-CS-1** remains `true` over the growing list: `ca6f5665` (structure),
`91b72f47` (behavior), `64c2da53` (structure), `e1cc911d` (structure), the
derived-rulings commit (behavior), and this evidence commit (structure), with
green tests between.
- `kask/crates/kask_bridge/src/experimentation_health_bridge.rs` needed the
  new `ExperimentProposal.continues_experiment_id` field and the
  `record_fitness` `FitnessKind` argument. Its two `experimentation` tests
  pass; the health bridge behavior itself was not redesigned.
- `DIVERGENCE.md`, `experimentation-reference-model.md`, and the predecessor
  plan carried concurrent edits. Only the named D86 row, reference-model
  protocol sections, and a successor cross-reference were changed; those
  concurrent edits are preserved.
- No new MCP tool, server, runtime, scheduler, sandbox, viewer, paper
  pipeline, executor, Sakana dependency, or registry-side evaluator math was
  added. `runs` remain caller-asserted report refs and
  `declared_assumptions` remain unverified statements.
