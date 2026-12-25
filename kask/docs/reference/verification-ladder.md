---
title: "The Verification Ladder: Five Rungs and Their zed-kask Homes"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-24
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
| 1. Presence | Does the declared thing exist? | `tool_surface_pin!` (every built-in server pins its exact tool count and generated tool-name set against the live router, so a declared tool that does not exist fails CI instead of degrading to tool-not-found; `kask/scripts/check-mcp-registration.sh` gates on pin presence) | CI pin suite, then per dispatch | a card declaring a type that does not exist; a contract nobody wrote |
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
