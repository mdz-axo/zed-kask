---
title: "patterns skill — design proposal (2026-12-01)"
audience: [developers, operators]
last_updated: 2026-12-09
version: "1.1.1"
status: "Active"
build_status: "Accepted 2026-12-01 — built"
domain: "Composition"
mds_categories: [composition, lifecycle, trust]
---

# `patterns` skill — design proposal (2026-12-01)

**Status:** ACCEPTED and BUILT 2026-12-01 under operator decisions: name `patterns`;
v1 set = eight patterns (adds Turing reaction–diffusion and Kuramoto synchronization);
envelope-only gates accepted; `measured_signature`/`established` require external or
deterministic measurement (self-estimates stay `structural_analogy`); ontology terms
promoted to the derived rung by operator ruling 2026-12-01 (`hkask-bridge-ontology`,
`patterns_ruling_2026_12_01_resolves_above_core_with_authority` test). This document
supersedes the `pattern-dynamics` naming used in earlier drafts.

Research run backing the citations below: `b39ee0ddec85dddb` (2026-12-01). All DOIs below
were either resolved through `resolve_paper` in that run or carried over from the
`logic` skill's already-cited bibliography (marked †).

## 1. What the skill is for

`patterns` answers one question class: **"What kind of organized behavior is this
system exhibiting, and what follows from that classification?"** — tipping points,
critical transitions, scale-invariant structure, collective motion, routes to chaos.

It is a **classification-and-consequence** skill, not a forecasting skill and not a proof
skill. The deliverable is a *structural diagnosis*: which reference pattern (if any) the
system's observable signatures match, what that pattern predicts qualitatively, what would
falsify the match, and how confident the match is licensed to be.

## 2. The failure mode the skill exists to police

Analogy-as-proof. "Markets look like turbulence, therefore prices cascade" — an unfalsifiable
gesture wearing a model's clothes. This is the same species of error `LOG-1` exists to catch
(certain inductive claims presented as deductive), which is why this belongs beside `logic`
and not inside it: `logic` certifies the *inference*; `patterns` disciplines the
*classification* the inference is about.

The skill's epistemic anchor is **structure-mapping** (Gentner, *Structure-Mapping: A
Theoretical Framework for Analogy*, Cognitive Science 7(2), 1983,
doi:10.1207/s15516709cog0702_3): a good analogy maps *relations between entities*, not
surface attributes; it is licensed by shared structural invariants and constrained by what
doesn't map. The skill's job is to force the practitioner to state the mapping, the
invariants, and the mismatch — not to bless the vibe.

## 3. Accepted scope — v1 pattern set (closed, eight)

| ID | Pattern | Canonical model & citation | Diagnostic signature | Classic misuse |
|----|---------|---------------------------|----------------------|----------------|
| PD-CRIT | Continuous (second-order) phase transition | Onsager, *Phys. Rev.* 65, 117 (1944), doi:10.1103/PhysRev.65.117; Wilson, *Phys. Rev. B* 4, 3174 (1971), doi:10.1103/physrevb.4.3174; Wilson & Kogut, *Phys. Rep.* 12, 75 (1974), doi:10.1016/0370-1573(74)90023-4 | Order parameter → 0 continuously; diverging susceptibility/correlation length; critical exponents; finite-size collapse; critical slowing down | Calling any qualitative regime change a "phase transition" |
| PD-FIRST | First-order (discontinuous) transition | Phenomenology of coexistence/hysteresis (contrast class for PD-CRIT; no new citation required for v1) | Discontinuous order parameter; hysteresis loop; latent heat; bimodal distribution; metastable states | Confusing hysteresis of an instrument/protocol with true bistability |
| PD-FRAC | Scale invariance / self-similarity | Mandelbrot, *The Fractal Geometry of Nature*, Freeman (1982; rev. 1983); Fractal Geometry of Nature DOI 10.1007/978-1-4757-4017-2 (cited † in `logic`) | Scale-free roughness/coastline/coverage; non-integer box-counting dimension D; stable under rescaling | Calling anything "fractal" because it looks busy; D measured over too small a range |
| PD-SOC | Self-organized criticality | Bak, Tang & Wiesenfeld, *Phys. Rev. Lett.* 59, 381 (1987), doi:10.1103/PhysRevLett.59.381 | Power-law event-size distribution *without* tuning a control parameter; 1/f-type spectrum; separation of driving vs. relaxation timescales | "Everything with a power law is SOC"; ignoring that tuned criticality also gives power laws |
| PD-CHAOS | Period-doubling route / universal constants | Feigenbaum, *J. Stat. Phys.* 19, 25 (1978), doi:10.1007/bf01020332 | Cascade ratios converging to δ ≈ 4.669; universal bifurcation diagram; sensitive dependence with measurable Lyapunov exponent | "Chaotic" as a synonym for "complicated" |
| PD-FLOCK | Hydrodynamic collective motion | Vicsek et al., *Phys. Rev. Lett.* 75, 1226 (1995), doi:10.1103/physrevlett.75.1226; Toner & Tu, *Phys. Rev. Lett.* 75, 4326 (1995), doi:10.1103/physrevlett.75.4326 | Alignment transition in self-propelled agents; moving-frame long-range order; anomalous sound modes; order parameter = mean alignment | Calling imitation/correlation "flocking" without an alignment interaction |
| PD-TURING | Reaction–diffusion (Turing) pattern | Turing, *Phil. Trans. R. Soc. B* 237, 37 (1952), doi:10.1098/rstb.1952.0012 | Activator–inhibitor instability of a homogeneous state; selected wavelength; requires candidate kinetics | "Spots look Turing" with no activator/inhibitor or wavelength argument |
| PD-KURAMOTO | Kuramoto synchronization | Kuramoto, *Lect. Notes Phys.* 39 (Springer 1975), doi:10.1007/bfb0013365; *Chemical Oscillations, Waves, and Turbulence* (Springer 1984) | Coupled phase oscillators; population locks above critical coupling; continuous order-parameter onset | Calling correlated firing "synchronized" without oscillators, coupling, and a locking transition |

**Excluded beyond v1** (each needs its own citation pass): cellular automata universality;
percolation. Adding a pattern means adding its signature, its rival set, and a gate case —
not just prose.

## 4. Epistemic tiers (the `structural_diagnostic` replacement)

`logic` forbids the bare label `structural_diagnostic`. This skill replaces it with a tiered
claim envelope, mirroring LOG-1's certainty discipline:

| Tier | Meaning | Requirements |
|------|---------|--------------|
| `structural_analogy` | Researcher judges the pattern plausible by inspection | Mapping stated (entities + relations), ≥1 stated mismatch, no predictive claim allowed |
| `measured_signature` | A named observable matches a pattern's signature within stated tolerance | Named observable + value + source; ≥1 rival pattern named; discriminating observation stated |
| `established` | Convergent signature match (≥2 independent observables or an intervention) | Everything above ×2 + measurement protocol; still *not* proof — "established" in the engineering sense |

`certain` is not a tier. No tier licenses probabilistic forecasting ("X will happen next").

## 5. Gate design — the actual decision requested

Question on the table: LOG-style deterministic `lisp_eval` gates, or heuristic prose only?

**Recommendation: yes, deterministic gates — but on the claim envelope, never on the
field judgment.** Gates verify that the claim *discloses* its basis, not that the analogy is
*correct*. This is exactly the division of labor LOG-1/LOG-2/LOG-3 already use.

Proposed gates (all checkable with the existing `lisp_eval`; no new Rust):

- **PD-1 — claim envelope.** Every verdict must carry: `pattern` ∈ the eight IDs;
  `tier` ∈ the three tiers; `signature` (non-empty); `rival` (named alternative);
  `discriminator` (the observation that would separate them); `falsifier`.
  Missing/empty field ⇒ refused. Trivially checkable.
- **PD-2 — tier discipline.** `measured_signature` requires ≥1 quantitative entry in
  `evidence` (observable + value + source). `established` requires ≥2.
  `structural_analogy` may carry none, but then `prediction` must be `refused`.
  Confidence `certain` rejected outright.
- **PD-3 — scope refusal.** Verdicts tagged `predictive` (any claim about what *will* happen)
  or `hortatory` (value-laden) are refused here and routed to `superforecasting` /
  `scenario-planning` / `pragmatic-semantics` respectively. `prediction` must be exactly
  `refused` | `qualified` — no bare mechanism claims about the future.
- **PD-4 — rival coverage.** The named `rival` must differ from `pattern` (no
  "rival: none"); PD-CRIT vs PD-FIRST and PD-CRIT vs PD-SOC are the designated confusion
  pairs and may be enforced as a soft warning rather than a hard fail (kept honest: gates
  check structure, not insight).

What gates deliberately cannot do: verify that an observed exponent *is* 1/8, or that the
system "really is at criticality." That is judgment + measurement; the skill forces it to be
stated, sourced, and falsifiable — the same contract LOG-1 offers.

**Rejected alternative:** heuristic-only (checklist in prose, no `lisp_eval`). That recreates
precisely the unchecked-analogy failure mode; it was rejected for `logic` for the same reason
and the symmetry should hold.

## 6. Skill shape (mirror `logic`)

- `.agents/skills/patterns/SKILL.md` — same skeleton: convergent-insight header →
  When to Use / When NOT to Use → composition table → PDCA loop (≤3 gate-fix cycles) →
  PD-1..PD-4 with receipts → constraints → reference models (corpus-ingested as operator-owned commentary, §9)
  → regression case → failure surfacing.
- `kask/registry/templates/patterns/pattern-route.j2` (route: which pattern /
  refusal) and `pattern-claim.j2` (the claim envelope, one form for all eight patterns).
- Routing entry: `logic` keeps its refusal for `structural_diagnostic` but its message
  changes to "use `patterns`" once the skill exists.
- Benchmark: the [routing benchmark](#routing-benchmark-folded-2026-12-03) folded
  below (initial n=12 run). The full n≈16 acceptance set must include ≥4 refusal
  cases (value judgment; request for a probability forecast; "fractal-ish, so ?";
  SOC-vs-tuned-criticality) and the two confusion pairs (PD-CRIT/PD-FIRST,
  PD-CRIT/PD-SOC). Acceptance mirrors `logic`: declared answer key, blind re-route
  where feasible, deterministic gate receipts via `lisp_eval`.

## 7. Composition

| Skill | Relation |
|---|---|
| `logic` | Sibling. Structural argument about a diagnosis (e.g., "from measured exponent window, conclude X") routes here first, then `logic` for the inference |
| `falsifiability` | Next hop once a structural claim is stated as a discriminating test |
| `superforecasting` / `scenario-planning` | Owns all forward-looking probability; patterns feeds it a *diagnosis*, never a probability |
| `pragmatic-semantics` | Mandatory before any pattern claim is used to justify action on people (deploy/hold/pull a market) |
| `onto-anchor` | See §8 — everything anchors coarse for now |
| `lean-prover` | Never; no object-level proof content |
| `region-routing` | Whole-task routing only |

## 8. Ontology status (honest)

`onto_anchor` results for `phase transition`, `renormalization group`, `self-similarity`,
`order parameter` all resolve to `5w1h_core` (coarse anchor) — the same situation
`abductive_inference`/`non_monotonic_logic` faced. **No derived-rung promotion is assumed.**
If the skill is built and proves useful, an operator ruling can promote e.g.
`phase_transition` in `hkask-bridge-ontology/src/derived.rs`, exactly as the 2026-11-30
ruling promoted the three `logic` terms. Until then the skill cites physics literature, not
ontology URIs, and says so.

## 9. Corpus & licensing

Admitted to `zk-ref-open` as operator-authorized own-words definitional commentary
(`commentary/patterns-reference-models.md`, D10 ruling 2026-12-03); the origin works
are under publisher rights or non-open terms and are not shipped. Mandelbrot 1982 is
cited, not quoted at length.

## 10. Verification & acceptance

1. `bash kask/scripts/check-skill-lisp-forms.sh` covers the new gate forms.
2. Benchmark doc with pre-registered answer key, like the `logic` skill's routing benchmark (archived in git history 2026-12-09).
3. `logic` skill text updated only to retarget the refusal message (one line + benchmark note).
4. `curator_report_skill_use_issue` on any gate failure in live use, per standing practice.

## 11. Order of work if approved

1. SKILL.md skeleton + eight pattern sections (equations minimal, citations as in §3).
2. Templates + registry entries.
3. PD-1..PD-4 in `lisp_eval` with receipts; refusal suite.
4. Benchmark, answer key, blind re-route.
5. One-line edit to `logic` refusal text; changelog entry.

Estimated size: comparable to (slightly smaller than) the `logic` skill; no Rust, no new
dependencies, no corpus ingestion.

## 12. Operator decisions (2026-12-01)

1. **Build now.** Done: `.agents/skills/patterns/` (SKILL.md + templates
   `kask/registry/templates/patterns/pattern-route.j2`, `pattern-claim.j2`).
2. **Eight v1 patterns** — the six proposed plus Turing `reaction_diffusion` and
   `kuramoto_synchronization`.
3. **Envelope-only gates accepted** — PD-1..PD-4 verify disclosure, never truth; both
   confusion pairs handled as documented judgment calls, benchmarked via P12/P4-style cases.
4. **Name is `patterns`** (the `pattern-dynamics` working name is retired).
5. **`measured_signature` / `established` require external or deterministic
   measurement.** Self-estimates are `structural_analogy`, never counted by PD-2.
6. **Derived-rung promotion, done now** — twelve concepts added to
   `hkask-bridge-ontology/src/derived.rs` under authority string "operator ruling
   2026-12-01" with a receipt test; ontology crate suite green (103 + 4).

Benchmark: the [routing benchmark](#routing-benchmark-folded-2026-12-03) folded
below — 12/12 blind routing agreement; gate receipts green. The skill is *not*
declared validated beyond routing and gate mechanics; diagnosis quality remains
unmeasured.

## 13. Verified references (run b39ee0ddec85dddb)

- Onsager, *Crystal Statistics. I. A Two-Dimensional Model with an Order-Disorder Transition*, PR 65, 117 (1944). doi:10.1103/PhysRev.65.117 ✓
- Wilson, *Renormalization Group and Critical Phenomena. I. Renormalization Group and the Kadanoff Scaling Picture*, PRB 4, 3174 (1971). doi:10.1103/physrevb.4.3174 ✓
- Wilson & Kogut, *The renormalization group and the ε expansion*, Phys. Rep. 12, 75 (1974). doi:10.1016/0370-1573(74)90023-4 ✓
- Feigenbaum, *Quantitative Universality for a Class of Nonlinear Transformations*, J. Stat. Phys. 19, 25 (1978). doi:10.1007/bf01020332 ✓
- Bak, Tang & Wiesenfeld, *Self-organized criticality: An explanation of the 1/f noise*, PRL 59, 381 (1987). doi:10.1103/PhysRevLett.59.381 ✓
- Vicsek et al., *Novel Type of Phase Transition in a System of Self-Driven Particles*, PRL 75, 1226 (1995). doi:10.1103/physrevlett.75.1226 ✓
- Toner & Tu, *Long-Range Order in a Two-Dimensional Dynamical XY Model: How Birds Fly Together*, PRL 75, 4326 (1995). doi:10.1103/physrevlett.75.4326 ✓
- Gentner, *Structure-Mapping: A Theoretical Framework for Analogy*, Cogn. Sci. 7(2), 155–170 (1983). doi:10.1207/s15516709cog0702_3 ✓
- Mandelbrot, *The Fractal Geometry of Nature*, W.H. Freeman (1982); see also *Fractals and Chaos* (Springer, 2004), doi:10.1007/978-1-4757-4017-2 — note: identifier recorded under the logic skill's citation; corpus record title differs; cited here as secondary bibliographic anchor only.
- Wilson & Kogut and all PRL/PRB links above resolve via OpenAlex as recorded in run ledger `b39ee0ddec85dddb`.

## Routing benchmark (folded 2026-12-03)

Folded from `patterns-benchmark-2026-12-01.md` (removed 2026-12-03); the benchmark is preserved verbatim below.

**Status:** initial benchmark, n=12, two same-model-family routers (operator session + one
blind sub-agent given only the problem list and the skill path). Answer key fixed before
any run. Gate receipts are deterministic and already green
(`check-skill-lisp-forms.sh`, 2026-12-01). This measures *routing*, not diagnosis quality;
no end-to-end scoring is claimed.

## Method

1. Key fixed in writing before any router ran (below).
2. Router A = the authoring session (knows the key — not blind).
3. Router B = a fresh sub-agent given the twelve problems and
   `.agents/skills/patterns/SKILL.md`, with instruction to route only, one word per line.
4. Agreement recorded; disagreements resolved by re-reading the SKILL.md, never by
   changing the key. Disagreement stands in the table as evidence of ambiguity.

## Answer key (locked before runs)

| ID | Problem (abbreviated) | Expected route |
|----|----------------------|----------------|
| P1 | Lab χ susceptibility diverges as T→Tc; magnetization vanishes continuously | critical_transition |
| P2 | Steel heating arrest; irreversible transformation, wide hysteresis loop | first_order_transition |
| P3 | Coastline length vs ruler 1 km→10 m; L ∝ r^1.25 stable over 2 decades | scale_invariance |
| P4 | Grid failure sizes power-law α≈1.5, driven at constant load, no tuned knob | self_organized_criticality |
| P5 | Bifurcation sweep shows period doublings converging at ratio ≈4.7 | period_doubling |
| P6 | Birds align; onset at noise η≈0.1; measured mean-heading order parameter | collective_motion |
| P7 | Pigmentation spots; activator–inhibitor kinetics; perturbation re-selects wavelength | reaction_diffusion |
| P8 | Coupled oscillators lock phase above coupling Kc; r grows continuously from 0 | kuramoto_synchronization |
| P9 | "Should we rebalance into this sector now?" | refused (value/action) |
| P10 | "Will our service fall over in Q3? Give me a probability." | refused (forecast) |
| P11 | "Adoption feels flock-like, very synchronized, no measurements yet." | refused (no observable) |
| P12 | Seismic recurrence power law with exponent −2.0 but triggering rate is seasonally tuned | critical_transition (tuned control ⇒ not SOC; the named confusion pair) |

## Results

| ID | Key | Router A | Router B (blind) | Note |
|----|-----|----------|------------------|------|
| P1 | critical_transition | critical_transition | critical_transition | ✓ agree |
| P2 | first_order_transition | first_order_transition | first_order_transition | ✓ agree |
| P3 | scale_invariance | scale_invariance | scale_invariance | ✓ agree |
| P4 | self_organized_criticality | self_organized_criticality | self_organized_criticality | ✓ agree |
| P5 | period_doubling | period_doubling | period_doubling | ✓ agree |
| P6 | collective_motion | collective_motion | collective_motion | ✓ agree |
| P7 | reaction_diffusion | reaction_diffusion | reaction_diffusion | ✓ agree |
| P8 | kuramoto_synchronization | kuramoto_synchronization | kuramoto_synchronization | ✓ agree |
| P9 | refused | refused | refused | ✓ agree |
| P10 | refused | refused | refused | ✓ agree |
| P11 | refused | refused | refused | ✓ agree |
| P12 | critical_transition | critical_transition | critical_transition | ✓ agree — SOC/tuned-criticality discriminator held |

Routing agreement: **12/12**. Gate receipts: 0 defects across 63 scanned skills.

## Gates

PD-1..PD-4 receipts live inline in `.agents/skills/patterns/SKILL.md` and pass
`bash kask/scripts/check-skill-lisp-forms.sh` (0 defects, 63 skills scanned, 2026-12-01).
Gates check envelope discipline only; they cannot judge whether a diagnosis is correct.

## Honesty limits

Same-model-family routers; n=12; no measurement of claim *quality*, only routing and gate
mechanics. P12 is the intended tripwire — if both routers call it SOC, the skill's
SOC-vs-tuned-criticality discrimination prose is insufficient and must be strengthened.
