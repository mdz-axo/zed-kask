---
title: "Magic-Number / Hidden-Fixed-Point Audit Method"
audience: [developers, architects, agents, operators]
last_updated: 2026-12-04
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [trust, composition, domain]
---

# Magic-Number / Hidden-Fixed-Point Audit Method

A repeatable, read-only review for literals that behave as policy: values a
maintainer might need to change, find, or reason about, but which sit unnamed
in logic. The reference model is Fowler, *Refactoring* (2nd ed.), "Replace
Magic Number with Symbolic Constant": a literal with a particular meaning
becomes a constant named after the meaning. No dedicated magic-number model
exists in `zk-ref-open`; that gap is disclosed, not filled with an invented
citation.

## Term ruling (2026-12-04)

The audit's vocabulary is split deliberately:

| Term | Resolution | Authority |
| --- | --- | --- |
| `magic_number` | derived | operator ruling 2026-12-04; Fowler, *Refactoring* 2nd ed. (2018), "Replace Magic Number with Symbolic Constant" |
| `single_source_of_truth` | derived | operator ruling 2026-12-04; Hunt & Thomas, *The Pragmatic Programmer* (1999), DRY |
| `hard coding` | coarse `core:5w1h_core` | audit heuristic only; not canonicalized |
| `cutoff` | coarse `core:5w1h_core` | audit heuristic only; not canonicalized |
| `fixed point` | coarse `core:5w1h_core` | audit heuristic only; not canonicalized |

The last three stay coarse because they are generic, high-collision words.
`fixed point` in particular already carries mathematical and physical senses
(including the derived registry's renormalization-group entries); promoting an
audit-specific sense would shadow those published meanings. `hard coding`
overlaps `magic_number` in this method, so a separate derived concept would
violate P5. Their operational definitions below are review heuristics, not
ontology definitions.

## Operational definitions (heuristics, not ontology)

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

## Method and D/P routing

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

## Finding schema

Every finding carries `id`, `crate`, `file:line`, `verbatim`, `category`
(magic-literal / hidden-fixed-point / cutoff-threshold / hardcoded-identity /
sentinel), `is_ought` (domain-fact / policy-choice), `visibility`,
`disposition` (keep-with-rationale / name-as-const / lift-to-config /
lift-to-runtime-param / env-var / remove), `severity`, `confidence`, and
`falsifier`.

## Refactor waves

The 2026-12-04 audit produced these waves, each committed separately:

- **Wave 1** — shared exact-marginalization cap, maintenance cadence floor,
  public-IP guard, consolidation-floor disambiguation, and the wallet
  busy-timeout alignment.
- **Wave 2** — embedding provider-route table, shared auto-zap/wallet cap
  defaults and ceilings, and the `kask.media.stream_max_height` setting.
- **Wave 3** — local naming across core (`e6ac366`), panels (`bf07c81`),
  MCP servers (`c7fa009`), and bridge (`5b686bf`): policy literals became
  named constants with units and rationale, with no behavior change.
- **Wave 4** — calibration review: no heuristic value changed. The four
  heuristic families are recorded below as explicit P-judgments with owners
  and recalibration signals.
- **Wave 5** — this term ruling and the derived-registry entries, plus the
  consistency review of the audit's five reference models (`deep_module`,
  `fagan_inspection`, `definition_of_done`, `falsifiability`,
  `verification_oracle`). The review found one stale entry:
  `definition_of_done` now carries P5.5's removal-and-measurement rule.

## Wave 4 calibration register (2026-12-04)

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

## Related

- [`ontology-bridge.md`](ontology-bridge.md) — the fallback ladder and derived
  registry.
- [`testing-protocol.md`](testing-protocol.md) — expectation contracts and
  bounded proofs.
- [`verification-ladder.md`](verification-ladder.md) — provenance and the
  grounding/truth rungs.