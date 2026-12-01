---
title: "patterns skill — routing benchmark (2026-12-01)"
audience: [developers, agents]
last_updated: 2026-12-01
version: "0.1.0"
status: "Active"
domain: "Composition"
mds_categories: [composition, lifecycle, trust]
---

# `patterns` skill — routing benchmark (2026-12-01)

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
