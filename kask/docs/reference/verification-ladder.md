---
title: "The Verification Ladder: Five Rungs and Their zed-kask Homes"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-29
version: "1.3.1"
status: "Active"
domain: "Cross-cutting"
mds_categories: [trust, composition, domain]
---

# The Verification Ladder

"Is this correct?" is not one question. It is five, ordered by difficulty, and
**a check answering an easier one will pass while a harder one fails.** Naming
them separately is what stops a presence check being mistaken for a truth
check. The five form a ladder, not a score: no rung is blended into another,
each is a separate contract, and where several readings apply the worst
available one is what a caller branches on.

Design source: fermi's `docs/papers/verification_for_agent_ecologies.md` (fermi
repository, trust wave `62c434f6..1468f18b`).
zed-kask absorbed the rungs as code ports with fermi-citing doc comments; this
document is the one place the whole ladder is presented, so a gap in any rung
is findable.

## The five rungs

| Rung | Question | zed-kask home | Clock | Catches |
|---|---|---|---|---|
| 1. Presence | Does the declared thing exist? | `tool_surface_pin!` (every workspace server pins its exact tool count and generated tool-name set against the live router, so a declared tool that does not exist fails CI instead of degrading to tool-not-found; `kask/scripts/check-mcp-registration.sh` gates on pin presence; external Ardia is the exception, with a runtime-discovered surface and no workspace pin) | CI pin suite, then per dispatch | a card declaring a type that does not exist; a contract nobody wrote |
| 2. Liveness | Does the writer ever run? | `kask/crates/hkask-regulation/src/loops/core.rs:367@LivenessTrust` (`LivenessTrust`: `Live`/`Stale`/`NeverRun`), `kask/crates/hkask-regulation/src/loops/core.rs:384@Reading` (`Reading`), `kask/crates/hkask-regulation/src/loops/core.rs:448@LoopView` (`LoopView`), `kask/crates/hkask-regulation/src/loops/core.rs:509@LoopView::compute_reading` (`compute_reading`) | per regulation tick | a loop that reports success while having never run — `WiringClosed`, the dominant failure mode |
| 3. Truth | Does the stored value equal its source of truth? | the `grounding-verify` skill's Step 3 mechanical re-derivation (`.agents/skills/grounding-verify/SKILL.md` — `lisp_eval` re-derives every computed number against its inputs); `kask/crates/hkask-regulation/src/loops/core.rs:347@OutcomeTrust` (`OutcomeTrust`: impact verified / untrusted / unverified); source-backed outcome resolution (`forecast_record`, market observations, native human goal closure); Brier checks loss arithmetic, not source truth | per claim at verification; at resolution for forecasts | a derived number that does not re-derive; an outcome label unsupported by its declared source (a probabilistic forecast can legitimately lose on one event) |
| 4. Grounding | Could this value have come from any available tool? | the `grounding-verify` skill's provenance lattice (verification-time, skill-applied: `tool_verified` requires a mechanical match against retained source output, never mere tool-call presence) | per verification run | a fabricated measurement — a value no tool of the agent's could have supplied |
| 5. Binding | Does the invocation match the declared interface? | `hkask-mcp`'s runtime binding gate (`kask/crates/hkask-mcp/src/binding.rs`, called from `runtime.rs`'s `invoke_governed`) validates every agent, panel, IPC, and child-server call against the tool's discovered input schema before dispatch; the agent path additionally repairs safe syntactic quirks in `crates/agent/src/tool_input_validation.rs` before the same strict contract | per request | prose sent to a structured-only port; a missing required field, wrong type, or unknown field |

## The two ladder properties

**Each rung is invisible to the one below it.** A grounding failure is a valid
value of a present column; a binding failure is a well-grounded document that
never matched the interface. That is why the rungs are separate contracts, not
one validation layer — a single layer reasons at one level of abstraction and
silently declines to ask the others.

**Each rung costs more and runs less often.** Presence is an admission-time
registry read; liveness is a per-tick count; truth is a re-derivation against
retained bytes; grounding is a per-delegation gate; binding is a per-request
check. The spread of clocks is what makes running all five affordable — no
rung is asked to carry a heavier schedule than its cost warrants.

**Binding is input binding.** The runtime gate validates arguments against the
tool's discovered `inputSchema`; it never repairs or invents values. A null
schema is an explicit no-contract case (test fixtures and legacy metadata),
not a silent pass for a declared contract. MCP tools do not generally declare
output schemas, so output binding remains with per-tool typed errors and
tests.

## The provenance lattice (inside the grounding rung)

The `grounding-verify` skill classifies every factual claim on a
strength-ordinal lattice — the grounding rung's internal structure:

| Strength | Provenance value | Meaning |
|---|---|---|
| 2 | `tool_verified` | Value found in source output via mechanical match |
| 2 | `platform_derived` | Value computed by `lisp_eval` from sourced values |
| 1 | `model_inference` | LLM synthesized from source outputs — the extraction ceiling |
| 0 | `unavailable` | No source the pipeline called can supply this claim |
| 0 | `tool_no_match` | Source was consulted and had nothing for this subject |
| 0 | `pending_check` | Check exists but has not run yet — not graded: counted in `pending_count`, excluded from the floor |
| 0 | `rejected` | Checked and found wrong |

Two rules govern it:

- **Floor:** a report is only as strong as its weakest *graded* claim.
  `pending_check` claims are counted, never floored — "not yet checked" is
  not "checked and wrong" (the fermi unknown rule: an ungradeable source
  poisons a result only when it could still move the floor). When pending
  claims exist and the floor is above 0, they could still lower it to 0, and
  the report says so; a floor already at 0 is unchanged by pending.
- **Ceiling:** extraction can never exceed inference. A claim the LLM
  synthesizes from tool outputs is `model_inference` permanently — judgement
  does not inherit retrieval, and no reviewer's agreement raises a tier.

## Falsifiability

Every rung must demonstrate it can fail. fermi enforces this with a
falsification registry (each check broken by hand and watched fail); zed-kask
pins it in tests: the `LoopView`
composition pins (`kask/crates/hkask-regulation/src/loops/core/tests.rs:149`), and the skill's Step 6 floor form, which
errors loudly on a graded claim missing its strength (verified live 2026-10-10:
a mixed set floors over graded claims only; an all-pending set returns null —
unknown, not clean).

## Known gaps (open)

Named honestly so they stay findable — each is a fermi structure not yet
ported:

- **Gate-decision review** (fermi `gate_review.rs`): moot since 2026-10-21 —
  the per-delegation grounding gate whose decisions would be reviewed was
  removed (it promoted mere tool-call presence to `tool_verified`, and
  unrelated or failed tool calls passed it). Rung 4 continues at the
  verification-time skill lattice, where a wrong finding surfaces the way
  every other finding does: as a review-board card with the evidence
  pasted in.
- **Memory provenance tiers — CLOSED 2026-10-10 (R5).** h_mems now carry a
  `provenance` tier (`tool_observed` | `model_inference` — the extraction
  ceiling: a model-synthesized memory never retrieves as tool-observed),
  stamped at every write path (`memory_insert` stamps `model_inference`
  unclaimably; goal-event ingestion stamps `tool_observed`; turn chunks and
  distilled lessons default `model_inference`), surfaced in
  `curator_memory_recall` / `curator_semantic_search`, and backed by a
  write-path contradiction check (`memory_insert` refuses a differing value
  for an existing key, surfaced by id and routed to
  `memory_resolve_contradiction` / `memory_update`). Residual, disclosed:
  the other active servers' stores (kata-kanban, corpus) share the
  schema and default to `model_inference` — fail-safe (never overstates),
  to be stamped in their own changes if their recall surfaces ever
  surface provenance.
- **Dispatch provenance signals — CLOSED 2026-10-10 (R6); REMOVED 2026-10-28.**
  The `DispatchStamp` provenance machinery (stamped by every swarm dispatch
  surface — `direct`, `thread`, `fanout`, `pipeline`, `workflow`, `plan`,
  `eval`, `a2a`) and the C6 routing-vs-agent blame split lived entirely in
  the removed swarm server (`local_runtime.rs`); the capability retirement
  deleted them with it (DIVERGENCE.md retired D33). The record stands as
  the design's audit history; no dispatch provenance signals are
  currently stamped.

## Magic-number / hidden-fixed-point audit

A repeatable, read-only review for literals that behave as policy: values a
maintainer might need to change, find, or reason about, but which sit unnamed
in logic. The reference model is Fowler, *Refactoring* (2nd ed.), "Replace
Magic Number with Symbolic Constant": a literal with a particular meaning
becomes a constant named after the meaning. No dedicated magic-number model
exists in `zk-ref-open`; that gap is disclosed, not filled with an invented
citation.

### Term rulings and no-match contract

The audit's vocabulary is split deliberately. Derived rows cite their ruling
authority; unmatched rows describe the current resolver contract:

| Term | Resolution | Authority |
| --- | --- | --- |
| `magic_number` | derived | operator ruling 2026-12-04; Fowler, *Refactoring* 2nd ed. (2018), "Replace Magic Number with Symbolic Constant" |
| `single_source_of_truth` | derived | operator ruling 2026-12-04; Hunt & Thomas, *The Pragmatic Programmer* (1999), DRY |
| `hard coding` | unmatched; no ontology concept | audit heuristic only; no domain concept canonicalized |
| `cutoff` | unmatched; no ontology concept | audit heuristic only; no domain concept canonicalized |
| `fixed point` | unmatched; no ontology concept | audit heuristic only; no domain concept canonicalized |

The last three stay unmatched because they are generic, high-collision words.
`fixed point` in particular already carries mathematical and physical senses
(including the derived registry's renormalization-group entries); promoting an
audit-specific sense would shadow those published meanings. `hard coding`
overlaps `magic_number` in this method, so a separate derived concept would
violate P5. Their operational definitions below are review heuristics, not
ontology definitions.

### Operational definitions (heuristics, not ontology)

A candidate is a literal or unnamed constant whose value encodes a decision a
maintainer might need to change, find, or reason about.

- **Magic literal** — numeric/string literal inline in logic: thresholds,
  limits, timeouts, retry counts, buffer sizes, ports, dimensions, opacity,
  z-indices, tick intervals.
- **Hidden fixed point** — a value other code silently depends on: sentinel
  values, protocol versions, magic bytes, hash/algorithm selectors, default
  model names, embedding dimensions, similarity cutoffs.
- **Cutoff/threshold** — comparison boundaries, score gates, confidence
  floors, pagination caps, WIP limits, rate limits, token budgets.
- **Not candidates** — domain facts with a name and unit (60 s/min), values
  already named and documented, test fixtures, and values dictated by an
  external specification with a citation.

### Method and D/P routing

1. **Scope resolve (D).** Enumerate targets from the root `Cargo.toml`; record
   the resolved path list and exclusions before sweeping.
2. **Deterministic sweep (D).** One grep pass per crate over non-test code for
   policy-named assignments, `const`/`static` values, `Duration::from_*`,
   comparisons, `.take/.skip/.clamp`, capacity constructors, and hardcoded
   URLs/model IDs. Cap a crate at 200 raw hits by taking the most
   decision-like class, and disclose the sampling.
3. **Triage (D+P).** Remove comments, test regions, trivial 0/1 bounds, and
   duplicates; tag survivors by category, IS/OUGHT, and visibility.
4. **Perspective review (P).** `code-review` (evidence + IS/OUGHT),
   `essentialist` (Exist/Surface/Contract), and `falsifiability` (the
   discriminating check for borderline keep/exclude calls).
5. **Cross-crate synthesis (P).** Find the same concept defined
   inconsistently; use `deep-module`'s deletion test where a constant's
   exposure signals a shallow interface.
6. **Grounding verification (D+P).** Every load-bearing claim traces to a
   `file:line`; counts reconcile raw → triaged → reported + excluded.
7. **Operator gate.** Report and stop. No edits without a separate,
   authorized refactor run.

### Finding schema

Every finding carries `id`, `crate`, `file:line`, `verbatim`, `category`
(magic-literal / hidden-fixed-point / cutoff-threshold / hardcoded-identity /
sentinel), `is_ought` (domain-fact / policy-choice), `visibility`,
`disposition` (keep-with-rationale / name-as-const / lift-to-config /
lift-to-runtime-param / env-var / remove), `severity`, `confidence`, and
`falsifier`.

### Calibration register (2026-12-04)

**Decision: no value changes.** The review found no measured quality corpus
for any of the four heuristic families. Existing tests pin behavior and
arithmetic, not calibration; changing values would be false precision. Each
family is named, owned, and carries the evidence that would justify a change.

| Family | Constants | Owner | Current basis | Recalibration signal |
| --- | --- | --- | --- | --- |
| Condenser (`hkask-condenser/src/algorithms.rs`) | `MIN_COMPRESSIBLE_LINES`, `HEAD_RATIO_BASE/MIN/MAX`, `MMR_RELEVANCE/DIVERSITY/POSITION_WEIGHT` | hkask-condenser maintainer | Design rationale; latency, idempotence, and non-expansion tests | Retained-answer fidelity over a representative tool-output corpus, measured before/after; compression ratio alone is not the signal |
| Chunking (`hkask-memory/src/text_chunking.rs`) | boilerplate/caption/TOC/index thresholds, `BODY_PAGE_*`, `CORRUPTED_FONT_ENCODING_THRESHOLD`, `MAX_CHARS_PER_WORD_BUDGET`, `REPEATED_FORMATTING_MIN_OCCURRENCES` | hkask-memory maintainer | Page-classification heuristics and behavior tests; `calibrate-chunk-retrieval.sh` measures retrieval, a different stage | Precision/recall over a labeled page-classification corpus (blank/caption/copyright/contents/index) |
| Metacognition (`hkask-regulation/src/metacognition.rs`) | feedback-drift sample/window/decline constants, label-validity sample/rate bands, tick/variety/critical thresholds | hkask-regulation maintainer | `loop-register.md` design analysis and behavior tests | Alert precision/recall over archived skill-outcome and operator-feedback spans |
| Provider scoring (`hkask-mcp-research/src/research/performance.rs`) | success-rate and p50 bands, penalty weights | hkask-mcp-research maintainer | `loop-register.md` design analysis and arithmetic tests | Provider-selection outcomes: success/latency distributions and downstream result quality |

The remaining resource bounds in these modules (spillover caps, slice sizes,
retry counts) are admission limits, not calibration targets; they stay named
and documented without a calibration claim.

Each wave's definition of done follows P5.5: the superseded literals, tests,
and settings are removed in the same change, a full-repo surviving-reference
sweep is clean, and the new contract is pinned in `kask/registry/primitives.yaml`.

The 2026-12-04 refactor-wave ledger (waves 1–5) is preserved in git history;
the calibration register above is retained because it records the no-value-
change decision and the evidence that would justify a future change.

### Related

- [`ontology-bridge.md`](ontology-bridge.md) — the fallback ladder and derived
  registry.
- [`testing-protocol.md`](testing-protocol.md) — expectation contracts and
  bounded proofs.
- The provenance and grounding/truth rungs are in this document.


<!-- Consolidated 2026-12-29; git history retains the superseded standalone analysis. -->

## The Dunning lens — metacognitive expertise asymmetry as one failure operator

Status: analysis, not measurement. Abductive synthesis over published findings; every claim is
LOG-1-labeled. No new data were collected. Treat this as a lens (a structured hypothesis
*generator*), not as settled fact. See "What would falsify this" before adopting it.

### The question

Two failures look unrelated:

- **(a) The novice's blind spot.** Incompetent performers overestimate their competence, in part
  because the skill that would let them *see* the error is the same skill they lack (Kruger &
  Dunning, 1999).
- **(b) The expert's blind spot.** Skilled performers cannot reconstruct what it is like *not* to
  know — the "curse of knowledge" / false-consensus projection (Camerer, Loewenstein & Weber,
  1989; Ross, Greene & House, 1977). They overestimate what learners will grasp, underestimate
  task difficulty for novices, and cannot see the task world through lay eyes.

Is there a single structure here, or two unrelated pathologies?

### The lens in one line

Both are the same move: **self-modelling leaking into calibration** — the agent substitutes its
own cognitive state for the state it is trying to estimate, and the sign of the error is decided
by which side of an anchor the agent sits on.

### The formal skeleton

Let `t ∈ [0,1]` be true task competence and `θ̂` the agent's self-estimate (or estimate of a
peer's/novice's). A minimal model:

```
θ̂ = w·t + (1 − w)·a + ε
```

- `a` — an egocentric anchor ("I am basically competent"), set well above the task-difficulty
  mean on easy tasks (Kruger 1999: the better-than-average effect), below it on hard tasks.
- `w ∈ [0,1]` — the weight of *actual self-evidence* over the anchor; equivalently, the strength
  of the agent's **error detector** (the internal signal that says "that answer is off").
- `ε` — noise.

Predicted error: `θ̂ − t = (1−w)(a − t) + ε`. One formula, both failure directions:

- **Low skill (t ≪ a), weak detector (w→0):** large positive bias. Cannot see own errors because
  the checker and the checker-checker are the same instrument (see "The logical core"). This is (a).
- **High skill (t ≫ a), strong detector (w→1):** small, usually negative bias — the skilled
  slightly underestimate themselves relative to the field; more importantly for (b), every estimate
  of *another's* performance is produced by running one's own simulator on the problem, and the
  simulator's unmarked primitives (the expert's compiled, automatic schemata) cannot be
  "uncompiled" on demand to reconstruct the novice's step-by-step search. This is (b).

Both errors are the same operator applied to two different targets:
self-estimate (a) and other-estimate (b). The direction differs because the anchor's position
relative to the estimatee differs.

### The logical core (why this is more than a bias list)

Expertise is *proceduralization* (Fitts & Posner's cognitive → associative → autonomous stages;
Anderson's ACT-R): declarative steps are compiled into direct condition-action rules. Compilation
is information-losing in one specific way: the intermediate states the expert once explicitly
traversed are **no longer represented**, so they cannot be enumerated, verbalized, or imagined as
live options. Consequences:

1. **The novice fails at verification for lack of a verifier.** Self-checking a skill requires the
   very skill at a meta-level: you cannot spot a faulty metacognitive judgment without the object
   skill that would expose it. The verifier and the verified are not independent instruments.
   (Kruger & Dunning, 1999: the "dual burden"; the metacognitive calibration collapse in the
   bottom quartile.)
2. **The expert fails at simulation for lack of un-compiling.** Expertise compiles away the very
   intermediate states the novice inhabits. The expert cannot read them off, because they no longer
   exist in the expert's working representation; they must be *re-derived by empathy or protocol*,
   not by introspection.

So the shared shape is: **a verification/simulation channel whose fidelity is itself limited by the
same faculty it is certifying.** Neither side can check itself by pure introspection — the
metacognitive loop is closed and self-referential. That is the "logical structure of metacognition"
the question asks for: metacognition is *not* an independent auditor. It is the same inference
machinery, asked to grade itself.

### What this lens predicts (falsifiable)

1. **Regression-to-anchor, not just regression to the mean.** Kruger & Dunning's bottom-quartile
   overestimation exceeds what Krueger & Mueller (2002) get from regression artifacts, though that
   critique removes a large, real component. Prediction: after regression correction, a bottom-quartile
   residual remains and shrinks specifically when feedback installs an error detector.
2. **Calibration is trainable via the verifier, not via praise.** Teaching people the object skill with
   worked error examples (naming the failure modes) should collapse (a) far more than self-esteem
   interventions — consistent with Ehrlinger et al. (2008).
3. **Experts' errors debias under forcing functions.** Asking experts to *predict novice error modes
   explicitly* (or to think aloud as a novice, protocol analysis) should measurably reduce (b);
   unstructured "explain it simply" does less, because compilation resists ad-hoc de-compilation.
4. **Both errors should shrink under external verification.** A checklist/rubric/test (external
   verifier) replaces the internal self-referential check for novices; for experts it re-inserts the
   intermediate states. Prediction: biggest single-intervention effect across both failure modes.
5. **Sign flip on hard tasks.** On tasks where `a` sits *below* the median performer's actual skill,
   average performers should *under*estimate relative difficulty (Kruger 1999, "below-average effect").
   The anchor model predicts the sign change; heuristic-only accounts struggle to.

### Where it breaks / what it is not

- It is **not a universal law**; it is a bias with strong mean effects and substantial individual
  variance. Celling effects, domain (logic puzzles vs. medical diagnosis), feedback availability,
  and incentives all modulate it (Kruger & Dunning, 1999; Zell & Križan, 2014).
- **It is not contempt for novices, and it does not license dismissing self-reports.** Novices are
  wrong in a *predictable direction*, which is exactly what makes debiasing possible.
- **It does not license the reverse arrogance** ("experts are always blind"). On tasks with expert
  error detectors and feedback-rich environments, experts calibrate well.
- **Regression-to-the-mean** is a genuine confound (Krueger & Mueller, 2002); any use of this lens
  for individual diagnosis without controls will overpathologize.
- **Egocentric insensitivity ≠ stupidity.** Heine et al. (1999) show the self-enhancement anchor
  itself weakens cross-culturally; anchors are culturally installed, not species-wide constants.
- The model is **descriptive-Bayesian, not normative**: it predicts where errors land, not what anyone
  *should* conclude.

### Worked numeric example (what the model actually predicts)

Take `a = 0.65` (typical better-than-average anchor on moderately hard tasks), `ε = 0`, and three values of the error-detector weight `w` (Novice w=0.2, Intermediate w=0.65, Expert w=0.9):

| t (true percentile) | w | θ̂ = w·t + (1−w)·a | error θ̂−t |
|---|---|---|---|
| 0.10 (novice) | 0.2 | 0.54 | +0.44 |
| 0.10 (novice) | 0.9 | 0.155 | +0.055 |
| 0.50 (mid) | 0.65 | 0.5525 | +0.0525 |
| 0.90 (expert) | 0.9 | 0.875 | −0.025 |
| 0.90 (expert) | 0.2 | 0.70 | −0.20 |

(All five rows machine-checked via `lisp_eval`, 2026-11-30; an earlier version of this
table was wrong in 4 of 5 rows — fittingly, this document's own subject matter.)

Three observations from the algebra alone (deductive, certain within the model):

1. Error is largest at the skill extremes when w is low, and crosses zero where t = a; sitting above the anchor drives expert estimates *downward* — the "below-average" regressive tail Kruger (1999) documented.
2. w and a are separable: training with error feedback raises w (shrinks all |errors| symmetrically-ish); anchor interventions (feedback that recalibrates a) shift the whole curve. Interventions that skip the detector (encouragement) should fail — as they do.
3. For the expert-as-estimator-of-others, replace t with the novice's true skill and w with w_expert→other; since the expert cannot access the novice's calibration signal, effective w_other is low and a leaks in — overestimation of others' starts as underestimation of others' difficulty. Same equation, different indices.

This toy is illustrative, not a fit — the real "w" is not measurable with this equation alone; it requires the full calibration curve. But the sign structure and the leverage ordering (w first, then a) are model-entailed, not post-hoc.

### The Dunning lens (operationalized)

Three questions this lens tells you to ask of any judgment — yours, a learner's, a leader's:

1. **Where is the anchor, and who sits on which side of it?** (Sign of the bias is set by relative position, not by rank in absolute terms.)
2. **What is the verifier, and is it independent of the thing verified?** (If the answer is "I re-read my own reasoning," the loop is closed — expect both blind spots.)
3. **What external artifact would supply the missing intermediate states?** (Checklist, worked example, rubric, test, peer protocol — the verifier must be *external* to the faculty being checked.)

In short: **find the missing external verifier; the two Dunning-Kruger errors are what self-verification failure looks like from the two sides.**

### LOG-1 labeling of the load-bearing claims

- "The anchor-projection model generates both error directions from one operator" — abductive, probable (explanatory unification; rivals named and partly ruled out by (1),(4),(5) above).
- "The novice error is detector absence, the expert error is simulation impoverishment" — abductive, probable; strongest form of the claim; Ehrlinger et al. support the detector account.
- "The pattern is cultural-invariant in direction, anchor-dependent in magnitude" — inductive, probable (Heine et al. 1999).
- "Calibration trainability via external verifiers" — inductive, probable (Ehrlinger et al. 2008; Dunning & Kruger study 4).
- "The closed-metacognition-loop framing" — deductive-certain *within the model*; abductive as an account of real minds.

### References (all resolved)

- Kruger, J., & Dunning, D. (1999). Unskilled and unaware of it… *JPSP, 77*(6), 1121–1134. doi:10.1037/0022-3514.77.6.1121
- Kruger, J. (1999). Lake Wobegon be gone! … *JPSP, 77*(2), 221–232. doi:10.1037/0022-3514.77.2.221
- Krueger, J., & Mueller, R. A. (2002). Unskilled, unaware, or both? … *JPSP, 82*(2), 180–188. doi:10.1037/0022-3514.82.2.180
- Ehrlinger, J., Johnson, K., Banner, M., Dunning, D., & Kruger, J. (2008). Why the unskilled are unaware… *OBHDP, 105*(1), 98–121. doi:10.1016/j.obhdp.2007.05.002
- Camerer, C., Loewenstein, G., & Weber, M. (1989). The curse of knowledge in economic settings. *JPE, 97*(5), 1232–1254. doi:10.1086/261651
- Ross, L., Greene, D., & House, P. (1977). The "false consensus effect"… *JESP, 13*(3), 279–301. doi:10.1016/0022-1031(77)90049-x
- Heine, S., Lehman, D., Markus, H., & Kitayama, S. (1999). Is there a universal need for positive self-regard? *Psychological Review, 106*(4), 766–794. doi:10.1037/0033-295X.106.4.766
- Zell, E., & Križan, Z. (2014). Do people have insight into their abilities? A meta-synthesis. *Perspectives on Psychological Science, 9*(2), 111–125. doi:10.1177/1745691613518075
