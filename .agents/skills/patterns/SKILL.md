---
name: patterns
description: "Structural diagnosis of organized behavior via reference dynamical patterns: critical transitions, first-order transitions, scale invariance, self-organized criticality, period doubling, flocking, Turing patterns, Kuramoto synchronization. Classifies the system against a closed set, tiers the claim (structural_analogy / measured_signature / established), and names rival, discriminator and falsifier. Refuses forecasts, value judgments and analogy-as-proof; gates the claim envelope with lisp_eval."
audience: user
---

# Patterns

## The convergent insight

Every rigorous use of a "pattern" is a **structure-mapping** (Gentner, *Structure-Mapping: A
Theoretical Framework for Analogy*, Cognitive Science 7(2), 1983,
doi:10.1207/s15516709cog0702_3): relations between entities are mapped, not surface
attributes, and the mapping is licensed by shared relational structure and *constrained* by
what does not map. The scientific patterns below (criticality, RG flow, SOC, …) earn their
keep because each carries a discriminating observable — an exponent, an order parameter, a
scaling window — that a lookalike does not share. A diagnosis that names no observable is a
metaphor, and metaphors do not make decisions.

This skill turns a system description into one of three things: a **tiered structural
diagnosis** with a named rival and falsifier, a **refusal** with a named reason, or a
**redirect** to the skill that owns the question. It never produces a probability forecast
and never upgrades analogy into proof.

## D/P labelling

- **P** (model judgment): pattern selection, tier assignment, rival enumeration,
  discriminator and falsifier choice. Each judgment names its answer space and its
  adjudicator below (Step 1–3).
- **D** (deterministic): PD-1..PD-4 via `lisp_eval`; template rendering via
  `render_template` (D feeding P — the rendered prompt a model consumes).
- The gates check the *envelope*, never the world; truth remains the oracle's job
  wherever one exists (an instrument, a reproduced measurement, `falsifiability`'s test).

## Initial and target condition

- **Initial condition:** a system description, the decision the diagnosis is meant to feed,
  and whatever evidence exists (external measurements, or none).
- **Target condition:** every verdict carries (a) one of the eight patterns or a refusal,
  (b) a tier consistent with its evidence (PD-2 passes), (c) a named rival and
  discriminator (PD-4), (d) a falsifier, and (e) `prediction` refused unless tier is
  `measured_signature` or `established` (PD-3). Unroutable requests end in a named refusal.

## When to Use

- "Is this system near a tipping point / critical transition?"
- "Is this distribution scale-free / SOC, or is it tuned criticality?"
- "Is this pattern (spots, stripes) a Turing pattern?"
- "Is this collective motion a flocking transition or imitation/fad?"
- "Is this oscillation synchronization or mere coincidence?"
- "Does this irregular time series show a period-doubling route?"
- Any question whose answer is: which of a closed set of dynamical patterns, at what
  epistemic tier, with what rival and falsifier.

## When NOT to Use

- **"Will X happen, and when?"** → `superforecasting` / `scenario-planning`. This skill
  diagnoses regime; it does not forecast events.
- **Designing the discriminating empirical test** → `falsifiability`.
- **Proving a claim** → `lean-prover`.
- **Value judgments** ("should we deploy/pull/hold?") → `pragmatic-semantics` first.
- **Open-ended design/architecture trade-offs** → `mcda`, not this skill.
- **Proof-shaped inference about an accepted diagnosis** → `logic`.
- **Visual resemblance without an observable** ("it looks fractal") → refused: no named
  scaling window and no rival means this is a mood, not a measurement.

## Composition

- `logic` — sibling. Once the diagnosis is stated, its *inference* is checked there.
- `falsifiability` — the structural claim is stated here; the test that discriminates the
  named rivals is designed there.
- `superforecasting` / `scenario-planning` — consumes the diagnosis as an outside view;
  never receives a probability from this skill.
- `pragmatic-semantics` — required before a diagnosis is used to justify action on people.
- `pragmatic-cybernetics` — control-loop structure (polarity, delay, gain, closure, fidelity) is diagnosed there; this skill refuses control-loop claims, and `pragmatic-cybernetics` refuses regime classification.
- `onto-anchor` — every load-bearing term is promoted to the derived rung **in
  source** as of the operator ruling 2026-12-01 (`hkask-bridge-ontology`, receipt test
  `patterns_ruling_2026_12_01_resolves_above_core_with_authority`). The running MCP
  server serves a compiled registry; until it is rebuilt and restarted against the
  2026-12-01 source, `onto_anchor` will report these terms as `5w1h_core`. Trust the
  source receipt, not the stale server, and flag the mismatch when it appears.
- `lean-prover` — never.
- `region-routing` — whole-task routing only.

## PDCA Loop

```
Plan:  Route      → render patterns/pattern-route; pick one of 8 patterns or refuse
Do:    Claim      → render patterns/pattern-claim; fill the envelope
Check: Gate       → PD-1 always; PD-2 tier discipline; PD-3 scope; PD-4 rival legitimacy
Act:   Converge   → fix the envelope that failed, or escalate/refuse; ≤3 gate-fix cycles
```

## Instructions

### Step 0 — Anchor (D for the tool call, P for term choice)

Call `onto_anchor` for every load-bearing domain term. The twelve pattern vocabulary
terms are promoted to the derived rung in source (ruling 2026-12-01); if the running
server still answers `5w1h_core` for them, that is the stale-registry condition described
under Composition — report it, don't re-anchor privately. If a term outside that set lands
on `5w1h_core`, say so — do not invent a private definition.

### Step 1 — Route (P, checked by PD-4 and the PD-1 pattern set)

Render `patterns/pattern-route` with the problem. The route is a bounded judgment: answer
space = the eight patterns or `refused`. Oracle: PD-4 rejects rivals outside the set, and
PD-1 rejects a routed claim whose `pattern` is not in the set; routing *correctness* is
adjudicated by the operator when `confidence` is not `high`. If refused → stop and report
the reason verbatim; do not re-route without new information.

Copyable `render_template` context:

```json
{"problem": "<the observed behavior to route>", "context": {"domain": "<system or codebase>", "notes": "<optional routing context>"}}
```

### Step 2 — Claim (P; answer spaces bounded, oracles named)

Render `patterns/pattern-claim`. The judgments and their oracles:

Copyable `render_template` context (`evidence` and `context` are optional;
empty defaults are shown):

```json
{"pattern": "critical_transition", "observation": "<the observed behavior>", "evidence": [], "context": {"notes": "<optional claim context>"}}
```

- `pattern` — answer space: the eight IDs; oracle: PD-1 membership check.
- `tier` — answer space: the three tiers; oracle: PD-2 (evidence-count rule).
- `rival` — answer space: the seven patterns other than `pattern`; oracle: PD-4.
- `signature` / `discriminator` / `falsifier` — unbounded text, but mandatory
  (PD-1) and read by the operator as the substance of the claim.

### Step 3 — Gate (D)

Run PD-1..PD-4 with `lisp_eval` using the env derived from your Step 2 output. All four
must pass; transcribe failures verbatim, fix the envelope, re-run. At most three
gate-fix cycles; on the third failure, stop and report the failing gate verbatim.

### Step 4 — Delegate (as scoped)

- Design the discriminating test → `falsifiability`.
- Argument about the diagnosis → `logic`.
- Anything about what will happen next or how likely → `superforecasting` /
  `scenario-planning`.
- Action justification on people → `pragmatic-semantics` first.
- Proof obligations → never here; `lean-prover`.

### Step 5 — Report (P)

Deliver: pattern, tier, signature, rival, discriminator, falsifier, evidence with sources,
residual unknowns, and the gate receipts. If any tier or gate was unverified, label it.
Never present `structural_analogy` as action-guiding without `pragmatic-semantics`.

## The claim envelope

Every verdict carries exactly these fields. Missing/empty ⇒ PD-1 refuses.

| Field | Content |
|---|---|
| `pattern` | one of: `critical_transition`, `first_order_transition`, `scale_invariance`, `self_organized_criticality`, `period_doubling`, `collective_motion`, `reaction_diffusion`, `kuramoto_synchronization` |
| `tier` | `structural_analogy` \| `measured_signature` \| `established` |
| `signature` | the observable(s) appealed to (e.g. susceptibility divergence, box-counting D, bifurcation diagram, order parameter) |
| `rival` | a different pattern from the set above — the live alternative |
| `discriminator` | the observation that separates `pattern` from `rival` |
| `falsifier` | the observation that would kill the claim |
| `evidence` | list of `[observable, value, source]` triples; required for `measured_signature` (≥1) and `established` (≥2); source `self`/`agent_estimate` never counts (operator decision 2026-12-01) |
| `prediction` | `refused` (default) or `qualified`; `structural_analogy` forces `refused` |

**Tiers are ceilings, not badges.** `measured_signature` requires external or deterministic
measurement — the agent's own estimate of an exponent or saturation level is
`structural_analogy` even if fluently argued. `established` requires ≥2
independent external/deterministic measurements; for the PD-2 gate,
independence means distinct `source` identifiers. `certain` does not exist
here.

## Reference patterns (v1 — eight)

Citations are admitted to `zk-ref-open` as operator-authorized own-words
definitional commentary (`commentary/patterns-reference-models.md`, D10
ruling 2026-12-03); origin works under publisher rights are not shipped.

1. **`critical_transition`** — continuous phase transition; order parameter vanishes;
   diverging susceptibility and correlation length; universal exponents.
   Onsager, *Phys. Rev.* 65, 117 (1944), doi:10.1103/PhysRev.65.117 · Wilson, *Phys. Rev.*
   **B** 4, 3174 (1971), doi:10.1103/physrevb.4.3174 · Wilson & Kogut, *Phys. Rep.* 12, 75
   (1974), doi:10.1016/0370-1573(74)90023-4. Discriminate from `first_order_transition`
   via continuity/hysteresis; from `self_organized_criticality` via presence of a tuned
   control parameter.
2. **`first_order_transition`** — discontinuous order parameter, coexistence, hysteresis,
   latent heat. The designated rival to (1); a claimed "tipping point" must say which it is.
3. **`scale_invariance`** — scale-free geometry; box-counting/correlation dimension over a
   stated scaling window. Mandelbrot, *The Fractal Geometry of Nature* (Freeman 1982);
   Mandelbrot, *Fractals and Chaos* (Springer 2004), doi:10.1007/978-1-4757-4017-2.
   Discriminate from `self_organized_criticality`: fractal geometry is static
   structure; SOC is a *driven, dissipative* process with scale-free
   event sizes.
4. **`self_organized_criticality`** — power-law event sizes without tuning, separated
   driving/relaxation timescales; 1/f spectra. Bak, Tang & Wiesenfeld, *Phys. Rev. Lett.*
   59, 381 (1987), doi:10.1103/PhysRevLett.59.381. Confusion pair with (1) — must name a
   driving mechanism and timescale separation.
5. **`period_doubling`** — Feigenbaum cascade in a one-parameter map; ratios → δ ≈ 4.669.
   Feigenbaum, *J. Stat. Phys.* 19, 25 (1978), doi:10.1007/bf01020332. Requires the
   bifurcation parameter and diagram evidence, not "chaotic-looking" output.
6. **`collective_motion`** — polar order from self-propulsion; Vicsek transition; moving
   ordered phase with anomalous hydrodynamics. Vicsek et al., *Phys. Rev. Lett.* 75, 1226
   (1995), doi:10.1103/physrevlett.75.1226 · Toner & Tu, *Phys. Rev. Lett.* 75, 4326
   (1995), doi:10.1103/physrevlett.75.4326. Requires an alignment mechanism and a moving
   order parameter — static spatial correlation is not flocking.
7. **`reaction_diffusion`** — Turing instability: differential diffusion destabilizes a
   homogeneous steady state; selected wavelength; activator–inhibitor pair. Turing,
   *Phil. Trans. R. Soc. B* 237, 37 (1952), doi:10.1098/rstb.1952.0012. Requires candidate
   kinetics and a wavelength argument; stripes alone prove nothing.
8. **`kuramoto_synchronization`** — population locking of coupled phase oscillators above
   critical coupling; continuous order-parameter onset. Kuramoto, *Self-entrainment of a
   population of coupled non-linear oscillators*, LNPhys 39 (Springer 1975),
   doi:10.1007/bfb0013365; *Chemical Oscillations, Waves, and Turbulence* (Springer 1984).
   Requires identified oscillators, a coupling, and an order parameter.

## PD-1 — claim envelope gate

Form:

```
(begin
  (define patterns (list "critical_transition" "first_order_transition" "scale_invariance" "self_organized_criticality" "period_doubling" "collective_motion" "reaction_diffusion" "kuramoto_synchronization"))
  (define tiers (list "structural_analogy" "measured_signature" "established"))
  (define nonblank (lambda (s) (and (stringp s) (not (string= s "")))))
  (and (member pattern patterns)
       (member tier tiers)
       (nonblank signature)
       (nonblank rival)
       (nonblank discriminator)
       (nonblank falsifier)))
```

Env: `{ "pattern": "...", "tier": "...", "signature": "...", "rival": "...", "discriminator": "...", "falsifier": "..." }`. Returns boolean.

```lisp-receipts
{"gate":"PD-1","case":"complete-envelope-passes","env":{"pattern":"critical_transition","tier":"measured_signature","signature":"diverging susceptibility","rival":"first_order_transition","discriminator":"order parameter vanishes continuously","falsifier":"discontinuous jump with hysteresis observed"},"expected":true}
{"gate":"PD-1","case":"unknown-pattern-refused","env":{"pattern":"tipping_point","tier":"structural_analogy","signature":"s","rival":"first_order_transition","discriminator":"d","falsifier":"f"},"expected":false}
{"gate":"PD-1","case":"structural-diagnostic-label-refused","env":{"pattern":"structural_diagnostic","tier":"structural_analogy","signature":"s","rival":"first_order_transition","discriminator":"d","falsifier":"f"},"expected":false}
{"gate":"PD-1","case":"missing-rival-refused","env":{"pattern":"scale_invariance","tier":"structural_analogy","signature":"box-counting D=1.4","rival":"","discriminator":"d","falsifier":"f"},"expected":false}
{"gate":"PD-1","case":"missing-falsifier-refused","env":{"pattern":"period_doubling","tier":"structural_analogy","signature":"s","rival":"kuramoto_synchronization","discriminator":"d","falsifier":""},"expected":false}
{"gate":"PD-1","case":"unknown-tier-refused","env":{"pattern":"period_doubling","tier":"certain","signature":"s","rival":"kuramoto_synchronization","discriminator":"d","falsifier":"f"},"expected":false}
```

## PD-2 — tier/evidence discipline gate

`structural_analogy` carries no evidence requirement; `measured_signature` requires ≥1
external/deterministic evidence triple; `established` requires ≥2 external
triples with distinct `source` identifiers. A source of `self` or
`agent_estimate` never counts. Triples are `[observable, value, source]`.

Form:

```
(begin
  (define is-array (lambda (x) (or (eq x (list)) (and (listp x) (not (is_null x))))))
  (define external (lambda (e)
    (and (listp e) (= (length e) 3)
         (stringp (car e)) (not (string= (car e) ""))
         (stringp (car (cdr (cdr e))))
         (not (string= (car (cdr (cdr e))) ""))
         (not (string= (car (cdr (cdr e))) "self"))
         (not (string= (car (cdr (cdr e))) "agent_estimate")))))
  (define count-ext (lambda (es)
    (if (is_null es) 0
        (+ (if (external (car es)) 1 0)
           (count-ext (cdr es))))))
  (define sources-of (lambda (es)
    (if (is_null es) (list)
        (if (external (car es))
            (cons (car (cdr (cdr (car es)))) (sources-of (cdr es)))
            (sources-of (cdr es))))))
  (define unique (lambda (xs)
    (if (is_null xs) (list)
        (if (member (car xs) (cdr xs))
            (unique (cdr xs))
            (cons (car xs) (unique (cdr xs)))))))
  (let ((es (if (is-array evidence) evidence (list))))
    (let ((ext (count-ext es)) (sources (unique (sources-of es))))
      (cond
        ((string= tier "structural_analogy") true)
        ((string= tier "measured_signature") (>= ext 1))
        ((string= tier "established") (and (>= ext 2) (>= (length sources) 2)))
        (true false)))))
```

Env: `{ "tier": "...", "evidence": [[obs, value, source], ...] | null }`. Returns boolean.

```lisp-receipts
{"gate":"PD-2","case":"analogy-needs-no-evidence","env":{"tier":"structural_analogy","evidence":null},"expected":true}
{"gate":"PD-2","case":"measured-one-external-passes","env":{"tier":"measured_signature","evidence":[["suspectibility exponent gamma","1.24","lab susceptibility scan 2026-11"]]},"expected":true}
{"gate":"PD-2","case":"measured-self-only-refused","env":{"tier":"measured_signature","evidence":[["gamma","about 1.2","agent_estimate"]]},"expected":false}
{"gate":"PD-2","case":"measured-zero-evidence-refused","env":{"tier":"measured_signature","evidence":[]},"expected":false}
{"gate":"PD-2","case":"established-one-external-refused","env":{"tier":"established","evidence":[["gamma","1.24","lab scan 2026-11"]]},"expected":false}
{"gate":"PD-2","case":"established-same-source-refused","env":{"tier":"established","evidence":[["gamma","1.24","lab scan 2026-11"],["nu","0.63","lab scan 2026-11"]]},"expected":false}
{"gate":"PD-2","case":"established-two-external-passes","env":{"tier":"established","evidence":[["gamma","1.24","lab scan 2026-11"],["nu","0.63","finite-size scaling, external dataset A"]]},"expected":true}
{"gate":"PD-2","case":"unknown-tier-refused","env":{"tier":"certain","evidence":[]},"expected":false}
```

## PD-3 — scope gate (no forecasts from an analogy)

`prediction` ∈ {`refused`, `qualified`}; a `structural_analogy` claim may only carry
`prediction: "refused"`. Value judgments and dated probabilities never originate here.

Form:

```
(begin
  (and (member prediction (list "refused" "qualified"))
       (if (string= tier "structural_analogy")
           (string= prediction "refused")
           true)))
```

Env: `{ "tier": "...", "prediction": "..." }`. Returns boolean.

```lisp-receipts
{"gate":"PD-3","case":"analogy-must-refuse-prediction","env":{"tier":"structural_analogy","prediction":"qualified"},"expected":false}
{"gate":"PD-3","case":"analogy-refusing-passes","env":{"tier":"structural_analogy","prediction":"refused"},"expected":true}
{"gate":"PD-3","case":"measured-may-qualify","env":{"tier":"measured_signature","prediction":"qualified"},"expected":true}
{"gate":"PD-3","case":"probability-forecast-refused","env":{"tier":"measured_signature","prediction":"70% by Q3"},"expected":false}
```

## PD-4 — rival legitimacy gate

The named rival must itself be a member of the pattern set and must differ from the claimed
pattern. Gate checks structure, not insight: the critically-designated confusion pairs
(`critical_transition`/`first_order_transition`, `critical_transition`/`self_organized_criticality`,
`scale_invariance`/`self_organized_criticality`) are documented here and in the benchmark,
not enforced — PD-4 only refuses non-rivals and self-rivalry.

Form:

```
(begin
  (define patterns (list "critical_transition" "first_order_transition" "scale_invariance" "self_organized_criticality" "period_doubling" "collective_motion" "reaction_diffusion" "kuramoto_synchronization"))
  (and (member rival patterns)
       (not (string= rival pattern))))
```

Env: `{ "pattern": "...", "rival": "..." }`. Returns boolean.

```lisp-receipts
{"gate":"PD-4","case":"distinct-named-rival-passes","env":{"pattern":"critical_transition","rival":"first_order_transition"},"expected":true}
{"gate":"PD-4","case":"self-rival-refused","env":{"pattern":"critical_transition","rival":"critical_transition"},"expected":false}
{"gate":"PD-4","case":"unlisted-rival-refused","env":{"pattern":"critical_transition","rival":"market panic"},"expected":false}
```

## Registry Templates

- `patterns/pattern-route.j2` — route to one of the eight patterns or refuse with a named
  reason.
- `patterns/pattern-claim.j2` — fill the claim envelope; the gate env mirrors its output.

## Constraints

- **No Rust, no new crates.** Gates are `lisp_eval`; anything beyond them is a documented
  limitation, not new tooling.
- **Measurement means external or deterministic measurement** (operator 2026-12-01):
  instrument output, published dataset, reproduced simulation. The agent's fluent estimate
  of an exponent or a saturation level is `structural_analogy`, full stop.
- **Gates verify the envelope, not the world.** A schema-valid claim can still be wrong;
  PD-1..PD-4 guarantee discipline, not truth.
- **The confusion pairs are the benchmark's job**, not the gate's: `critical_transition`
  vs `first_order_transition` (hysteresis test), `critical_transition` vs
  `self_organized_criticality` (tuned control parameter?), `scale_invariance` vs
  `self_organized_criticality` (static geometry vs driven process).
- **No forecasts, no values.** `prediction=refused` on every `structural_analogy`; dated
  probabilities route to `superforecasting`.
- **Ontology honesty.** All twelve physics/analogy terms resolve on the derived rung by the
  2026-12-01 operator ruling (`hkask-bridge-ontology/src/derived.rs`); nothing else was
  promoted. Do not cite retired anchors.
- **zk-ref-open admission.** The reference-model citations below are
  corpus-ingested as operator-authorized own-words definitional commentary
  (`commentary/patterns-reference-models.md`, D10 ruling 2026-12-03); origin
  works under publisher rights are not shipped.

## Reference models (corpus-ingested as operator-owned commentary)

- Onsager, *Crystal Statistics. I. A Two-Dimensional Model with an Order-Disorder
  Transition*, Physical Review 65, 117 (1944), doi:10.1103/PhysRev.65.117
- Wilson, *Renormalization Group and Critical Phenomena. I*, Physical Review B 4, 3174
  (1971), doi:10.1103/physrevb.4.3174
- Wilson & Kogut, *The renormalization group and the ε expansion*, Physics Reports 12, 75
  (1974), doi:10.1016/0370-1573(74)90023-4
- Feigenbaum, *Quantitative Universality for a Class of Nonlinear Transformations*,
  Journal of Statistical Physics 19, 25 (1978), doi:10.1007/bf01020332
- Bak, Tang & Wiesenfeld, *Self-organized criticality: An explanation of the 1/f noise*,
  Physical Review Letters 59, 381 (1987), doi:10.1103/PhysRevLett.59.381
- Vicsek, Czirók, Ben-Jacob, Cohen & Shochet, *Novel Type of Phase Transition in a System of
  Self-Driven Particles*, Physical Review Letters 75, 1226 (1995),
  doi:10.1103/physrevlett.75.1226
- Toner & Tu, *Long-Range Order in a Two-Dimensional Dynamical XY Model: How Birds Fly
  Together*, Physical Review Letters 75, 4326 (1995), doi:10.1103/physrevlett.75.4326
- Turing, *The chemical basis of morphogenesis*, Philosophical Transactions of the Royal
  Society B 237, 37 (1952), doi:10.1098/rstb.1952.0012
- Kuramoto, *Self-entrainment of a population of coupled non-linear oscillators*, in
  *Lecture Notes in Physics* 39, Springer (1975), doi:10.1007/bfb0013365; Kuramoto,
  *Chemical Oscillations, Waves, and Turbulence*, Springer (1984)
- Mandelbrot, *The Fractal Geometry of Nature*, W.H. Freeman (1982);
  Mandelbrot, *Fractals and Chaos*, Springer (2004),
  doi:10.1007/978-1-4757-4017-2
- Gentner, *Structure-Mapping: A Theoretical Framework for Analogy*, Cognitive Science
  7(2), 155–170 (1983), doi:10.1207/s15516709cog0702_3

## Regression case

All receipts above are produced live by `bash kask/scripts/check-skill-lisp-forms.sh`
(advisory; not CI-enforced). Re-run after any edit to the forms. A full routing benchmark
(the initial n=12 run is recorded in git history with the retired design doc; a full
n≥16 routing benchmark with ≥4 refusals and the three confusion pairs) is owed before
the skill is declared validated — mirroring `logic`'s benchmark discipline (2026-11-30).

## Failure surfacing

If any MCP tool call fails, call `curator_report_skill_use_issue` with
`skill_name: "patterns"`, the tool name, and the error; continue with the best available
information and label the affected output unverified.
