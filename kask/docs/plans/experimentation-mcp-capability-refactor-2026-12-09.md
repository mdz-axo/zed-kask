---
title: "Experiment Executor Math Parity — Proposed Slice M"
audience: [developers, architects, agents]
last_updated: 2026-12-16
version: "1.0.0"
status: "Proposed"
domain: "Composition"
mds_categories: [domain, composition, trust, lifecycle]
---

# Experiment Executor Math Parity — Proposed Slice M

**This is a plan only for the remaining executor work. Implementation is not yet authorized.** The registry recomposition is implemented;
the remaining executor work is blocked on an executor target. This document
does not itself authorize executor code.

## Current state (verified 2026-12-16)

Slices 1–6 landed in `ca6f5665`, `91b72f47`, and `64c2da53`. The current
`hkask-experimentation` and `hkask-mcp-experimentation` surfaces provide:

- one crate-private `ExperimentReadModel` shared by `lineage_read` and
  reliability projections;
- store-side affirmative-selection preconditions;
- typed `continues_experiment_id` inquiry continuation, distinct from replay;
- derived baseline/admission/confirmation/held-out measurement stages; and
- a deterministic `ReviewSnapshot` with budget, stage coverage, evidence,
  assumptions, contract, and resolution, without ranking a winner.

The MCP surface remains **ten tools**. Continuation and measurement stage are
outside the seal fingerprint. The registry still executes no evaluator math;
`runs` are caller-asserted report references and `declared_assumptions` are
unverified statements.

The implemented read model and its review/selection projections are
diagrammed in the current
[`experimentation` reference](../reference/mcp-servers/experimentation.md).

### Implementation and regression evidence

The 2026-12-09 implementation record observed:

| Check | Result |
| --- | --- |
| `cargo test -p hkask-experimentation --lib` | 76 passed |
| `cargo test -p hkask-mcp-experimentation --lib --tests` | 16 server-unit + 38 tool-behavior passed |
| `cargo test -p hkask-experimentation store::tests::prop_tests` | 2 passed |
| `cargo test -p kask_bridge experimentation` | 2 passed |
| Scoped clippy, machete, and unused-dependency checks | clean |

Mutation receipts showed the new selection, continuation, stage-derivation,
and budget-boundary tests failing under their named mutants. These are
regression/conformance checks, not efficacy evidence. Two evidence gaps remain
explicit:

1. not every behavior slice captured red-before-green failing-first evidence;
2. no sealed experiment has tested whether the review surface improves
   research quality, speed, diversity, or safety. Any such efficacy claim must
   use `experimental-design` and `hypothesis-testing`.

## Remaining blocker

Slice M requires a real executor binding that needs the formulas below. The
workspace has no such binding: `dme-harness` is the direct-model-edit
instrument, and design templates only describe executor bindings. No formula
may be added to `hkask-experimentation`, the MCP server, or an invented
executor. The operator decision is the executor crate/binding that will consume
`residual_quality`, the anchor-relative score, and runtime aggregation.

### Conceptual future state (not an implementation record)

```mermaid
flowchart TD
    A[Registry holds sealed declarations] --> B{Real executor bound?}
    B -- no --> C[Blocked: no executor target]
    B -- yes --> D[Executor computes parity formulas]
    D --> E[Registry stores scores and report refs]
```

## Mathematical translation contract

The primary formula source is `SakanaAI/AutoDiscoLS/autodiscols/metrics.py` at
commit `1f20550c406b4d1f77041fecc67de29651f3ef61`, with independent
assertions in `tests/test_metrics.py` at the same commit. The translation is
semantic, not a syntax transliteration.[^autodiscols]

### 1. Accuracy gate

`R_FLOOR = 1e-10`. Implement:

```text
residual_quality(r_hat, r_star, eps):
    non-finite r_hat or None -> reached = false, diagnostic = inf
    reached = r_hat / max(r_star, 1e-10) <= 1 + eps
```

Rust obligations:

- reject non-finite `r_star` and `eps` at validation;
- use `Option<f64>` for undefined aggregate results, not public NaN values;
- convert undefined values to JSON `null` only at serialization; and
- make the comparison inclusive.

Golden vectors:

| Input | Expected |
| --- | --- |
| `r_hat = 1 + eps`, `r_star = 1`, `eps = 1e-3` | `reached = true` |
| `r_hat = 1 + 1.01eps` | `reached = false` |
| `r_hat = NaN`, `+inf`, or `None` | `reached = false`, diagnostic `inf` |
| `r_hat = 0.5e-10`, `r_star = 0` | `reached = true` |
| `r_hat = 2e-10`, `r_star = 0` | `reached = false` |

### 2. Anchor-relative score

Constants: `R_FLOOR = 1e-10`, `TAU = -5.0`, `TAIL_MULT = 10.0`,
`t_anchor_floor = 1e-12`. For instance `i`, let `R_i` be its non-missing runs:

```text
tail(r) = r.reached AND r.t > 10 * max(r.t_anchor, 1e-12)
solved(i) = |R_i| >= repeats
           AND every r in R_i reached
           AND no tail(r) in R_i
f = mean over solved i of
    -log2(median over r in R_i of r.t / max(r.t_anchor, 1e-12))

score = max(f, TAU)                          when n_solved = k
        TAU - (k - n_solved) + sigmoid(f)    otherwise
speedup = 2^f                               when f exists
```

`sigmoid(None) = 0`; `speedup = None` when no instance is solved. `n_tail`
counts only reached runs that violate the tail rule.

Rust obligations and deliberate divergences:

- require `repeats > 0` and at least one instance;
- use a stable logistic implementation with correct limits for very negative
  `f`;
- preserve strict `>` for the tail test and inclusive `>=` for run count;
- average the two middle values for an even-count median;
- emit `n_solved`, `n_instances`, `n_tail`, and `speedup` explicitly; and
- make `TAU`, `TAIL_MULT`, and the anchor floor validated parameters, not
  mutable globals.

Golden vectors:

| Input | Expected |
| --- | --- |
| 10 instances, all solved at ratio `q` | `score = max(-log2(q), -5)`, `speedup = 1/q`, `n_solved = 10`, `n_tail = 0` |
| 10 instances, 9 solved, any tested speed | `-6 < score < -5` |
| 10 instances, none solved | `score = -15`, `speedup = None` |
| All instances at ratio `2^8`, tail disabled | `score = -5`, `speedup = 2^-8`; above every partial candidate |
| Empty instance list | typed error |
| One instance has fewer than `repeats` runs, including a `None` run | instance unsolved |
| A reached run at `t = 10.1`, `t_anchor = 1`, other repeats at 0.5 | `n_tail = 1`, instance unsolved |
| A run with `reached = false`, `t = 50`, `t_anchor = 1` | `n_tail = 0`, instance unsolved |
| Ten varied ratios with jittered repeats | equals independent median-then-geometric-mean calculation to `1e-12` relative tolerance |

Property tests:

- `score >= TAU` whenever every instance is solved.
- Every candidate with `j` unsolved instances scores strictly below every
  candidate with `j-1` unsolved instances.
- Within one unsolved level, score is strictly monotone in speed.
- A shared multiplicative slowdown of candidate and anchor leaves score
  unchanged up to floating tolerance.
- Reversing candidate and anchor negates `f` and inverts the ratio.

### 3. Runtime aggregation

Keep three distinct operations:

| Operation | Required semantics |
| --- | --- |
| `per_matrix` | Median over repeats for each matrix |
| `ensemble_mean` | Mean of per-matrix medians, converted to ms; sample standard error `sd/sqrt(n)` with `ddof = 1`, undefined for fewer than two finite matrices |
| `paired_ratio` | Natural-log mean over shared matrices, exponentiated; sample standard error of log ratios with `ddof = 1`; skip nonpositive times and matrices not present for both methods |

Golden vectors:

| Input | Expected |
| --- | --- |
| 9 matrices at 1 s and one at 5 s | ensemble mean `1400 ms` |
| 10 matrices at 1 s, one repeat per matrix inflated to 50 s | ensemble mean `1000 ms` |
| One matrix at 1 s | mean `1000 ms`, standard error undefined |
| Ratios `[1, 2, 4, 8]` against 1 | geometric mean `sqrt(8)`; `-log2(ratio)` equals the mean of per-matrix `-log2` scores |
| `a/b` and `b/a` | product `1` |
| Candidate `[1, 2, 0, 5]`, anchor `[1, 1, 1]` | ratio `sqrt(2)`; zero and unpaired entries excluded |
| No shared positive-time matrices | ratio and SE undefined, not zero |
| One shared matrix | ratio defined, SE undefined |

The Python bootstrap confidence interval is a report-executor concern. If
adopted, its seeded resampling contract must be declared and tested
separately; `paired_ratio` returns the point estimate and standard error only.

### 4. What not to translate

- AutoSim `selectGated` is domain-specific; its no-pass fallback would create
  an ineligible winner. zed-kask's correct no-pass result is no selection or an
  honest void/inconclusive resolution.[^autosim]
- AutoSim code-genuineness, persistence detection, and `valDynamicsPenalty`
  depend on simulator/code parsing and remain in a simulator executor.
- ShinkaEvolve's `max_api_costs` is a reservation-based soft budget; the
  registry's `budget.max_runs` is an exact run-count ceiling. Do not
  interchange them.[^shinka]
- AI-Scientist-v3 rubric authority and final-evaluation evidence semantics are
  already represented in the derived ontology and registry; the Rust code is
  canonical.

## References

[^autodiscols]: Sakana AI. (2026). *AutoDiscoLS*, `autodiscols/metrics.py` at commit `1f20550c406b4d1f77041fecc67de29651f3ef61`. https://github.com/SakanaAI/AutoDiscoLS
[^autosim]: Sakana AI. (2026). *AutoSim*, `src/selection/dynamicsGate.ts` at commit `52c3e9ace566c3cdad1a31a5daac601fb571c0de`. https://github.com/SakanaAI/AutoSim
[^shinka]: Sakana AI. (2026). *ShinkaEvolve*. https://github.com/SakanaAI/ShinkaEvolve