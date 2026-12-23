---
name: pragmatic-semantics
core: true
description: "Epistemic discipline for classifying statements by certainty level, constraint force, and domain ontology anchoring. Distinguish IS from OUGHT, declarative from probabilistic from subjunctive. Resolve conflicts using OT ranking. Route computation steps to deterministic or probabilistic machines (D/P labelling, P8.4)."
audience: curator
---

# Pragmatic Semantics

Epistemic discipline for classifying statements by certainty level, constraint force, and domain ontology anchoring. Distinguish IS from OUGHT, declarative from probabilistic from subjunctive. Classify provenance of facts and their resolver rung (domain supplement, derived, upper, general vocabulary, state axis, or no resolution). Resolve conflicts using OT ranking with ontology anchoring. Route computation steps to the machine whose conditional entropy matches the task's — D/P labelling per P8.4.

## Reference models

Hume's is–ought distinction (*A Treatise of Human Nature*, 1739); Optimality Theory's strict-domination ranking (Prince & Smolensky, 1993) for conflict resolution; epistemic modality (Palmer, *Mood and Modality*, 1986) for declarative / probabilistic / subjunctive. Entropy-matched computation (P8.4): Shannon (1948) and Jaynes (1957) for conditional entropy; Turing (1936, 1939) for deterministic computation and oracles; Tetlock & Gardner (2015) and Brier (1950) for calibrated forecasts — the four derived-registry rulings (entropy, deterministic computation, verification oracle, calibrated forecast; rulings 2026-09-27, state as of 2026-11-01). Amortized inference (Gershman & Goodman 2014; Hu et al. 2024) for learned computation has no published or derived match under `published-term-resolution-v4`; report that limitation and proceed without an ontology anchor.

## D/P labelling

Statement classification (all axes of semantics-classify-statement, the five-tier classifications and the resolution strategy of semantics-conflict-resolve, provenance-trace steps 1–7) and semantics-route-step's regime classification, mismatch flags, and hybrid labeling are P — judgment, critiqued by the operator (a mismatch flag naming a nonexistent oracle is checkably wrong against the available_oracles input; a classification that contradicts its traced provenance is a finding). The confidence computation with its provenance caps (`PS-1`), the lexicographic ranking, winner and escalation cases (`PS-2`), the routing-table check (`PS-3`) and the convergence gate are D (`lisp_eval`, the forms below). A D tag on a step with no real oracle is checkably wrong; a P tag on a step with a cheap deterministic checker is a precision-improvement candidate.

## Initial and target condition

- **Initial condition:** the statement(s) or computation step, system context and available oracles, plus the direct source material required to classify, trace provenance or resolve the named conflict.
- **Target condition:** every requested analysis carries an honest status; the provenance gate has zero unverifiable gaps and `chain_confidence >= 0.8`; conflicts either produce a strict ranked resolution or an explicit tie/escalation; routing leaves zero unrouted and zero ungated P steps. Verification recommendations permit one provenance re-trace; persistent gaps or skipped analyses are reported rather than promoted to a pass.

## When to Use

- When a statement needs classification on ontological (IS/OUGHT), epistemic (declarative/probabilistic/subjunctive), and domain ontology anchoring axes.
- When routing a computation step to the machine whose conditional entropy matches the task's — deterministic oracle versus learned model — and labelling its D/P regime (P8.4).
- When determining the constraint force (Prohibition, Guardrail, Guideline, Evidence, Hypothesis) and provenance of a statement.
- When tracing the origin and evidentiary chain of a factual claim through hKask's data layers to its authoritative source.
- When identifying gaps in a claim's derivation chain and recommending verification steps.
- When resolving conflicts between statements using 5-tier OT ranking (ontological type, epistemic mode, constraint force, evidence provenance, and ontology anchoring).
- When ranking contradictory statements to determine a winner based on constraint force hierarchy and provenance weighting.

## When NOT to Use

- Feedback-loop and variety analysis — use `pragmatic-cybernetics`.
- Extracting structured data from text — use `structured-extraction`; classification is not extraction.
- Rendering final verdicts on code findings — `code-review` embeds this lens but owns the adjudication.

## Instructions

### semantics-classify-statement

1. Classify the statement's ontological mode as either IS (descriptive) or OUGHT (prescriptive).
2. Determine the epistemic mode as declarative (high certainty), probabilistic (medium certainty), or subjunctive (low certainty).
3. Identify the resolver tier (`domain_supplement`, `derived`, `upper`, `general_vocabulary`, or `state_axis`), the specific ontology anchor, and its nullable `match_type`. If resolution finds no published or derived match, use `ontology_tier: null`, `ontology_anchor: null`, and `match_type: null`; report the limitation in `reasoning` and proceed without an ontology tag.
4. When artifact-axis selection is relevant, identify both the process axis (PKO) and state axis (DC+BIBO); this is separate from the resolver tier.
5. Map the statement to its constraint force (Prohibition, Guardrail, Guideline, Evidence, or Hypothesis) based on its ontological and epistemic modes.
6. Classify the provenance of the statement (Specification, Design, Implementation, Runtime, Memory, Inference, External, or Unknown — the trace's data-layer hierarchy; `Runtime` replaces the former `Observation`, same concept).
7. The render emits unadjusted `base_confidence` and `spec_checked`. Resolve the anchor with `onto_anchor`, then compute the final confidence with `lisp_eval` gate `PS-1`, which applies each ontology modifier once and then the provenance caps:
   - form: `(let ((adjusted (min 1.0 (max 0.0 (+ base_confidence (if domain_anchored 0.05 0.0) (if sumo_anchored 0.03 0.0) (if spec_checked 0.05 0.0)))))) (cond ((string= provenance "unknown") (min adjusted 0.3)) ((and (string= provenance "specification") (not spec_checked)) (min adjusted 0.3)) ((and (string= provenance "specification") spec_checked) (max adjusted 0.8)) (t adjusted)))`
   - env: `{ "base_confidence": <unadjusted base confidence from the render>, "provenance": <the render's provenance value>, "domain_anchored": <true|false from onto_anchor — true when the term resolves to the domain-supplement rung>, "sumo_anchored": <true|false — true only for a legitimate SUMO concept match>, "spec_checked": <true only if the named spec was verified current> }`
   - When no published or derived match is resolved, set `domain_anchored` and `sumo_anchored` false; no anchor modifier is applied. Report the limitation and proceed without an ontology tag.
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"PS-1","case":"no-modifier","env":{"base_confidence":0.7,"provenance":"runtime","domain_anchored":false,"sumo_anchored":false,"spec_checked":false},"expected":0.7}
     {"gate":"PS-1","case":"domain-anchor","env":{"base_confidence":0.7,"provenance":"runtime","domain_anchored":true,"sumo_anchored":false,"spec_checked":false},"expected":0.75}
     {"gate":"PS-1","case":"sumo-anchor","env":{"base_confidence":0.7,"provenance":"runtime","domain_anchored":false,"sumo_anchored":true,"spec_checked":false},"expected":0.73}
     {"gate":"PS-1","case":"no-resolution","env":{"base_confidence":0.7,"provenance":"runtime","domain_anchored":false,"sumo_anchored":false,"spec_checked":false},"expected":0.7}
     {"gate":"PS-1","case":"upper-clamp","env":{"base_confidence":0.99,"provenance":"runtime","domain_anchored":true,"sumo_anchored":false,"spec_checked":false},"expected":1.0}
     {"gate":"PS-1","case":"no-resolution-low-base","env":{"base_confidence":0.05,"provenance":"runtime","domain_anchored":false,"sumo_anchored":false,"spec_checked":false},"expected":0.05}
     {"gate":"PS-1","case":"unknown-provenance-cap","env":{"base_confidence":0.9,"provenance":"unknown","domain_anchored":true,"sumo_anchored":false,"spec_checked":false},"expected":0.3}
     {"gate":"PS-1","case":"unknown-below-cap-untouched","env":{"base_confidence":0.2,"provenance":"unknown","domain_anchored":false,"sumo_anchored":false,"spec_checked":false},"expected":0.2}
     {"gate":"PS-1","case":"unchecked-specification","env":{"base_confidence":0.9,"provenance":"specification","domain_anchored":false,"sumo_anchored":false,"spec_checked":false},"expected":0.3}
     {"gate":"PS-1","case":"checked-floor","env":{"base_confidence":0.5,"provenance":"specification","domain_anchored":false,"sumo_anchored":false,"spec_checked":true},"expected":0.8}
     {"gate":"PS-1","case":"checked-above-floor","env":{"base_confidence":0.9,"provenance":"specification","domain_anchored":false,"sumo_anchored":false,"spec_checked":true},"expected":0.9500000000000001}
     {"gate":"PS-1","case":"domain-anchor-plus-spec-checked","env":{"base_confidence":0.7,"provenance":"runtime","domain_anchored":true,"sumo_anchored":false,"spec_checked":true},"expected":0.8}
     ```
   - Unknown provenance, or a specification claimed but not checked, is capped at 0.3; a checked specification is held at 0.8 or above. The form applies both; do not adjust the result by hand.

### semantics-provenance-trace

1. Start with the claim as stated and identify its most direct source (specification, design, implementation, runtime, memory, inference, or unknown).
2. Trace the claim back recursively through derivation steps until reaching a primary source or an unverifiable gap.
3. Record the source, location, derivation type, transform, and confidence delta for each step in the provenance chain.
4. Flag any gaps in the chain where sources cannot be verified.
5. Determine `chain_confidence` (0.0–1.0) from the verified chain, and its confidence level (high, medium, low, or unverifiable). List unverified links in `unverifiable_gaps`; never apply an authority floor to a source not actually checked.
6. Detect any conflicting sources or contradictory evidence within the provenance chain.
7. Provide specific, actionable recommendations for verifying and strengthening the provenance chain.

### semantics-conflict-resolve

Runs only when the trace returned `conflicts_detected: true` or the caller supplied several statements. When it does not run, its outcome for the convergence gate is `no_conflict` if `conflicts_detected` was explicitly false, and `skipped` if the field was missing or the step was otherwise not run.

1. Render `pragmatic-semantics/semantics-conflict-resolve`. The model classifies each statement on the five tiers — ontological mode, epistemic mode, constraint force, provenance authority, ontology anchor — and proposes a resolution strategy (override, scope, defer, confirm). It does not rank.
2. Rank with `lisp_eval` gate `PS-2`, passing the returned `statements` unchanged:
   - form: `(begin (define rank-in (lambda (value order n) (if (is_null order) 99 (if (string= (car order) value) n (rank-in value (cdr order) (+ n 1)))))) (define anchor-rank (lambda (anchor) (cond ((is_null anchor) 0) ((starts-with "omc:" anchor) 1) ((starts-with "golem:" anchor) 2) ((starts-with "sepio:" anchor) 3) ((starts-with "pko:" anchor) 4) ((starts-with "dcterms:" anchor) 5) ((starts-with "bibo:" anchor) 5) ((starts-with "mls:" anchor) 6) ((starts-with "sumo:" anchor) 7) (t 0)))) (define ranks (lambda (s) (list (rank-in (assoc! "ontological_mode" s) (list "OUGHT" "IS") 1) (rank-in (assoc! "epistemic_mode" s) (list "declarative" "probabilistic" "subjunctive") 1) (rank-in (assoc! "constraint_force" s) (list "Prohibition" "Guardrail" "Guideline" "Evidence" "Hypothesis") 1) (rank-in (assoc! "provenance" s) (list "specification" "design" "implementation" "runtime" "memory" "external" "inference" "unknown") 1)))) (define cmp (lambda (a b) (cond ((is_null a) "tie") ((< (car a) (car b)) "first") ((> (car a) (car b)) "second") (t (cmp (cdr a) (cdr b)))))) (define cmp5 (lambda (x y) (let ((upper (cmp (ranks x) (ranks y))) (ax (anchor-rank (assoc "ontology_anchor" x))) (ay (anchor-rank (assoc "ontology_anchor" y)))) (if (not (string= upper "tie")) upper (if (or (= ax 0) (= ay 0)) "unranked" (cmp (list ax) (list ay))))))) (define invalid (lambda (ss) (if (is_null ss) (list) (if (member 99 (ranks (car ss))) (cons (assoc! "id" (car ss)) (invalid (cdr ss))) (invalid (cdr ss)))))) (define best (lambda (ss lead) (if (is_null ss) lead (best (cdr ss) (if (string= (cmp5 (car ss) lead) "first") (car ss) lead))))) (define rivals (lambda (ss lead kind) (if (is_null ss) (list) (if (and (not (string= (assoc! "id" (car ss)) (assoc! "id" lead))) (string= (cmp5 (car ss) lead) kind)) (cons (assoc! "id" (car ss)) (rivals (cdr ss) lead kind)) (rivals (cdr ss) lead kind))))) (define prohibitions (lambda (ss) (if (is_null ss) 0 (+ (if (string= (assoc! "constraint_force" (car ss)) "Prohibition") 1 0) (prohibitions (cdr ss)))))) (let ((bad (invalid statements))) (if (not (is_null bad)) (list (list "outcome" "invalid_classification") (list "invalid" bad)) (if (< (length statements) 2) (list (list "outcome" "no_conflict") (list "winner" (if (is_null statements) "" (assoc! "id" (car statements))))) (let ((lead (best (cdr statements) (car statements)))) (let ((ties (rivals statements lead "tie")) (unranked (rivals statements lead "unranked"))) (list (list "outcome" (cond ((> (prohibitions statements) 1) "escalate_prohibitions") ((not (is_null ties)) "escalate_tie") ((not (is_null unranked)) "escalate_unranked_anchor") (t "ranked"))) (list "winner" (assoc! "id" lead)) (list "tied" ties) (list "unranked_anchor" unranked) (list "winner_ranks" (append (ranks lead) (list (anchor-rank (assoc "ontology_anchor" lead))))))))))))`
   - env: `{ "statements": <the render's statements, each {id, ontological_mode, epistemic_mode, constraint_force, provenance, ontology_anchor?}>; ontology_anchor is a resolved published/derived string, JSON null, or absent; null and absent are unranked (rank 0) }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"PS-2","case":"ought-beats-is","env":{"statements":[{"id":"is","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"specification","ontology_anchor":"omc:Asset"},{"id":"ought","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"subjunctive","constraint_force":"Hypothesis","provenance":"unknown","ontology_anchor":null}]},"expected":{"outcome":"ranked","winner":"ought","tied":[],"unranked_anchor":[],"winner_ranks":[1,3,5,8,0]}}
     {"gate":"PS-2","case":"tier2-epistemic-decides","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"probabilistic","constraint_force":"Prohibition","provenance":"specification","ontology_anchor":"omc:X"},{"id":"b","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Hypothesis","provenance":"unknown","ontology_anchor":null}]},"expected":{"outcome":"ranked","winner":"b","tied":[],"unranked_anchor":[],"winner_ranks":[1,1,5,8,0]}}
     {"gate":"PS-2","case":"tier3-force-decides","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Guideline","provenance":"specification","ontology_anchor":"omc:X"},{"id":"b","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Guardrail","provenance":"unknown","ontology_anchor":null}]},"expected":{"outcome":"ranked","winner":"b","tied":[],"unranked_anchor":[],"winner_ranks":[1,1,2,8,0]}}
     {"gate":"PS-2","case":"tier4-external-below-memory-and-above-inference","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"inference","ontology_anchor":"omc:X"},{"id":"b","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"external","ontology_anchor":null}]},"expected":{"outcome":"ranked","winner":"b","tied":[],"unranked_anchor":[],"winner_ranks":[2,1,4,6,0]}}
     {"gate":"PS-2","case":"tier4-memory-over-external","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"memory","ontology_anchor":null},{"id":"b","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"external","ontology_anchor":"omc:X"}]},"expected":{"outcome":"ranked","winner":"a","tied":[],"unranked_anchor":[],"winner_ranks":[2,1,4,5,0]}}
     {"gate":"PS-2","case":"tier5-domain-over-sumo","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"b","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sepio:Assertion"}]},"expected":{"outcome":"ranked","winner":"b","tied":[],"unranked_anchor":[],"winner_ranks":[2,1,4,4,3]}}
     {"gate":"PS-2","case":"tier5-null-anchor-escalates","env":{"statements":[{"id":"a","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":null},{"id":"b","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"escalate_unranked_anchor","winner":"a","tied":[],"unranked_anchor":["b"],"winner_ranks":[2,1,4,4,0]}}
     {"gate":"PS-2","case":"tier5-absent-anchor-escalates","env":{"statements":[{"id":"first","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"second","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime"}]},"expected":{"outcome":"escalate_unranked_anchor","winner":"first","tied":[],"unranked_anchor":["second"],"winner_ranks":[2,1,4,4,7]}}
     {"gate":"PS-2","case":"three-statements","env":{"statements":[{"id":"low","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"top","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Guardrail","provenance":"design","ontology_anchor":"pko:Step"},{"id":"mid","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"probabilistic","constraint_force":"Guideline","provenance":"design","ontology_anchor":"pko:Step"}]},"expected":{"outcome":"ranked","winner":"top","tied":[],"unranked_anchor":[],"winner_ranks":[1,1,2,2,4]}}
     {"gate":"PS-2","case":"two-prohibitions-escalate","env":{"statements":[{"id":"p1","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Prohibition","provenance":"specification","ontology_anchor":"omc:X"},{"id":"p2","statement":"fixture","ontological_mode":"OUGHT","epistemic_mode":"declarative","constraint_force":"Prohibition","provenance":"design","ontology_anchor":"omc:X"}]},"expected":{"outcome":"escalate_prohibitions","winner":"p1","tied":[],"unranked_anchor":[],"winner_ranks":[1,1,1,1,1]}}
     {"gate":"PS-2","case":"five-tier-tie","env":{"statements":[{"id":"t1","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"dcterms:creator"},{"id":"t2","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"bibo:Article"}]},"expected":{"outcome":"escalate_tie","winner":"t1","tied":["t2"],"unranked_anchor":[],"winner_ranks":[2,1,4,4,5]}}
     {"gate":"PS-2","case":"unknown-mode","env":{"statements":[{"id":"x","statement":"fixture","ontological_mode":"MAYBE","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"ok","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"invalid_classification","invalid":["x"]}}
     {"gate":"PS-2","case":"unknown-force","env":{"statements":[{"id":"x","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Rule","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"ok","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"invalid_classification","invalid":["x"]}}
     {"gate":"PS-2","case":"capitalised-provenance","env":{"statements":[{"id":"x","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"Runtime","ontology_anchor":"sumo:Process"},{"id":"ok","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"invalid_classification","invalid":["x"]}}
     {"gate":"PS-2","case":"unranked-anchor-decided-higher","env":{"statements":[{"id":"q","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"design","ontology_anchor":"qb:Observation"},{"id":"w","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"omc:Asset"}]},"expected":{"outcome":"ranked","winner":"q","tied":[],"unranked_anchor":[],"winner_ranks":[2,1,4,2,0]}}
     {"gate":"PS-2","case":"unranked-anchor-tiers-tie-qb-first","env":{"statements":[{"id":"first","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"qb:Observation"},{"id":"second","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"escalate_unranked_anchor","winner":"first","tied":[],"unranked_anchor":["second"],"winner_ranks":[2,1,4,4,0]}}
     {"gate":"PS-2","case":"unranked-anchor-tiers-tie-sumo-first","env":{"statements":[{"id":"first","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"},{"id":"second","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"qb:Observation"}]},"expected":{"outcome":"escalate_unranked_anchor","winner":"first","tied":[],"unranked_anchor":["second"],"winner_ranks":[2,1,4,4,7]}}
     {"gate":"PS-2","case":"one-statement","env":{"statements":[{"id":"only","statement":"fixture","ontological_mode":"IS","epistemic_mode":"declarative","constraint_force":"Evidence","provenance":"runtime","ontology_anchor":"sumo:Process"}]},"expected":{"outcome":"no_conflict","winner":"only"}}
     {"gate":"PS-2","case":"no-statements","env":{"statements":[]},"expected":{"outcome":"no_conflict","winner":""}}
     ```
3. Read `outcome`. The tiers are compared in strict order — a lower tier is consulted only when every higher tier is equal (Optimality Theory's strict domination), so OUGHT never loses to IS:
   - `ranked` — `winner` strictly dominates; apply the proposed resolution strategy to the losers.
   - `escalate_prohibitions` — two or more Prohibitions conflict; escalate to human review and state the decision needed. Prohibitions are inviolable, so no ranking settles this.
   - `escalate_tie` — `tied` names statements equal to the winner on all five ranked tiers; escalate rather than choose.
   - `escalate_unranked_anchor` — `unranked_anchor` names statements equal to the winner on tiers 1–4 where one side's anchor is null, absent, or outside the Tier-5 ranking (for example `qb:` or `schema:`); the adoption ranking does not cover it, so escalate as unranked rather than choose or assign a substitute tier.
   - `invalid_classification` — `invalid` names statements carrying a value outside the tier 1–4 vocabularies; re-render once, then report the conflict unresolved.
   - `no_conflict` — fewer than two statements; nothing to rank.
   Tier 4 ranks External below every hKask layer and above inference; its domain authority flows through the Tier-5 anchoring (operator ruling 2026-09-30). Tier 5 is adoption-based (OMC, GOLEM, SEPIO, PKO, DC+BIBO, ML-Schema, legitimate SUMO concept matches) and is not the confidence modifier; an anchor from any other published source is consulted only when tiers 1–4 tie, and then escalates. A null or absent `ontology_anchor` is unranked (rank 0), never ranked above or below a real concept; an anchor-dependent tie escalates as unranked rather than assigning a substitute tier. Report the limitation and proceed without an ontology tag.

### semantics-route-step

Standalone analysis: it classifies computation steps (P8.4), not statements, and is not part of the three-analysis convergence gate (one statement × three analyses).

1. Classify the step's regime by the entropy-matching rule:
   - **D** — the answer is pinned and a deterministic checker exists. Name the oracle (`lisp_eval`, `lean_check`, `cargo`, a server-side oracle).
   - **P, propose-verify** — knowledge is exhibited only in data; the model proposes and a D gate collapses. Name the gate.
   - **P, explicit probabilistic compute** — the answer is genuinely a distribution; a D server computes over P inputs. Name the server.
   - **P, calibrated forecast** — no characterizable posterior and no cheap oracle; judgment scored against external ground truth. Name the resolution mechanism (resolved outcomes, Brier).
2. Emit the tag: `{ "step": <step id>, "regime": "D" | "P:propose-verify" | "P:probabilistic" | "P:forecast", "oracle": <the named oracle, gate, server or resolution mechanism>, "critique": <what checks this label>, "mismatch_diseases": <the flagged diseases, each naming its step> }`.
3. Flag both mismatch diseases: a P step that could be D is a precision-improvement candidate; a D step where the answer has genuine multiplicity is false certainty.
4. Label hybrid steps at sub-step granularity (precedent: `falsifiability` splits its step 5 into a P call and a D verdict). `render_template` is D (deterministic render) feeding P (model consumption) — label the render and the consumption separately.
5. (D) Once every step of the procedure has a tag, run `lisp_eval` gate `PS-3` over the collected tags, unchanged:
   - form: `(begin (define regimes (list "D" "P:propose-verify" "P:probabilistic" "P:forecast")) (define has-text (lambda (v) (and (stringp v) (not (string= v ""))))) (define unrouted (lambda (ts) (if (is_null ts) (list) (if (member (assoc! "regime" (car ts)) regimes) (unrouted (cdr ts)) (cons (assoc! "step" (car ts)) (unrouted (cdr ts))))))) (define unnamed (lambda (ts) (if (is_null ts) (list) (if (has-text (assoc! "oracle" (car ts))) (unnamed (cdr ts)) (cons (assoc! "step" (car ts)) (unnamed (cdr ts))))))) (define count-regime (lambda (ts d) (if (is_null ts) 0 (+ (if (eq (string= (assoc! "regime" (car ts)) "D") d) 1 0) (count-regime (cdr ts) d))))) (let ((u (unrouted tags)) (n (unnamed tags))) (list (list "passed" (and (> (length tags) 0) (is_null u) (is_null n))) (list "unrouted" u) (list "unnamed_oracle" n) (list "d_steps" (count-regime tags t)) (list "p_steps" (- (- (length tags) (length u)) (count-regime tags t))))))`
   - env: `{ "tags": <every step's tag, each {step, regime, oracle}> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"PS-3","case":"clean-table","env":{"tags":[{"step":"1","regime":"D","oracle":"lisp_eval"},{"step":"2","regime":"P:propose-verify","oracle":"PS-2"},{"step":"3","regime":"P:forecast","oracle":"resolved outcomes"}]},"expected":{"passed":true,"unrouted":[],"unnamed_oracle":[],"d_steps":1,"p_steps":2}}
     {"gate":"PS-3","case":"unknown-regime","env":{"tags":[{"step":"1","regime":"D","oracle":"cargo"},{"step":"2","regime":"P","oracle":"a gate"}]},"expected":{"passed":false,"unrouted":["2"],"unnamed_oracle":[],"d_steps":1,"p_steps":0}}
     {"gate":"PS-3","case":"no-oracle","env":{"tags":[{"step":"1","regime":"D","oracle":""},{"step":"2","regime":"P:probabilistic","oracle":""},{"step":"3","regime":"D","oracle":"lean_check"}]},"expected":{"passed":false,"unrouted":[],"unnamed_oracle":["1","2"],"d_steps":2,"p_steps":1}}
     {"gate":"PS-3","case":"empty-table","env":{"tags":[]},"expected":{"passed":false,"unrouted":[],"unnamed_oracle":[],"d_steps":0,"p_steps":0}}
     ```
   `unrouted` names steps whose regime is not one of the four; `unnamed_oracle` names steps — D or P — with no named oracle, gate, server or resolution mechanism. Either list non-empty fails the table.

### Convergence

Gate — call `lisp_eval` with:
   - form: `(let ((gaps (length unverifiable_gaps))) (let ((reasons (append (if (string= classification_provenance "unknown") (list "classification_provenance_unknown") (list)) (append (if (> gaps 0) (list "unverifiable_gaps") (list)) (append (if (>= chain_confidence 0.8) (list) (list "chain_confidence_below_0.8")) (if (member conflict_outcome (list "no_conflict" "ranked")) (list) (list (if (string= conflict_outcome "skipped") "conflict_resolution_skipped" "conflict_unresolved")))))))) (list (list "converged" (is_null reasons)) (list "reasons" reasons))))`
   - env: `{ "classification_provenance": <the classify render's provenance>, "unverifiable_gaps": <the trace's unverifiable_gaps list>, "chain_confidence": <the trace's chain_confidence>, "conflict_outcome": <the PS-2 outcome, or "no_conflict" / "skipped" when conflict resolution did not run> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"PS-convergence","case":"clean","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"no_conflict"},"expected":{"converged":true,"reasons":[]}}
     {"gate":"PS-convergence","case":"ranked-conflict","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"ranked"},"expected":{"converged":true,"reasons":[]}}
     {"gate":"PS-convergence","case":"chain-confidence-at-threshold","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.8,"conflict_outcome":"no_conflict"},"expected":{"converged":true,"reasons":[]}}
     {"gate":"PS-convergence","case":"a-gap","env":{"classification_provenance":"implementation","unverifiable_gaps":["missing spec"],"chain_confidence":0.85,"conflict_outcome":"no_conflict"},"expected":{"converged":false,"reasons":["unverifiable_gaps"]}}
     {"gate":"PS-convergence","case":"low-confidence","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.79,"conflict_outcome":"no_conflict"},"expected":{"converged":false,"reasons":["chain_confidence_below_0.8"]}}
     {"gate":"PS-convergence","case":"unknown-provenance","env":{"classification_provenance":"unknown","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"no_conflict"},"expected":{"converged":false,"reasons":["classification_provenance_unknown"]}}
     {"gate":"PS-convergence","case":"skipped-conflict-step","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"skipped"},"expected":{"converged":false,"reasons":["conflict_resolution_skipped"]}}
     {"gate":"PS-convergence","case":"escalated-tie","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"escalate_tie"},"expected":{"converged":false,"reasons":["conflict_unresolved"]}}
     {"gate":"PS-convergence","case":"two-prohibitions","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"escalate_prohibitions"},"expected":{"converged":false,"reasons":["conflict_unresolved"]}}
     {"gate":"PS-convergence","case":"invalid-classification","env":{"classification_provenance":"implementation","unverifiable_gaps":[],"chain_confidence":0.85,"conflict_outcome":"invalid_classification"},"expected":{"converged":false,"reasons":["conflict_unresolved"]}}
     {"gate":"PS-convergence","case":"every-condition-fails","env":{"classification_provenance":"unknown","unverifiable_gaps":["g"],"chain_confidence":0.1,"conflict_outcome":"skipped"},"expected":{"converged":false,"reasons":["classification_provenance_unknown","unverifiable_gaps","chain_confidence_below_0.8","conflict_resolution_skipped"]}}
     ```
   `converged` is true only when all three analyses hold: a known classification provenance, a gap-free trace at `chain_confidence >= 0.8`, and a conflict outcome of `no_conflict` or `ranked`. `reasons` names each failing condition; report them. Bound: one re-trace — apply the verification recommendations
   (semantics-provenance-trace step 7), re-run the trace and this gate; gaps that
   survive the second pass are reported as unverifiable (the honest exit
   semantics-provenance-trace step 5 defines).

## Registry Templates

| Template | Purpose |
|----------|---------|
| `semantics-classify-statement.j2` | Classify a statement on three axes: ontological (IS/OUGHT), epistemic (declarative/probabilistic/subjunctive), and domain ontology anchoring (domain_supplement/derived/upper/general_vocabulary/state_axis, or no resolution with JSON-null ontology fields and nullable resolver match_type). Determine its constraint force and provenance, and emit the unadjusted base confidence `PS-1` adjusts. |
| `semantics-provenance-trace.j2` | Trace the provenance of a claim through hKask's data layers. Identify evidence sources, unverifiable gaps, chain confidence, and verification recommendations. |
| `semantics-conflict-resolve.j2` | Classify each conflicting statement on the five OT tiers and propose a resolution strategy. `PS-2` ranks them, names the winner and decides escalation. |
| `semantics-route-step.j2` | Classify a computation step into its D/P regime per P8.4 (entropy-matched routing): D (named oracle), P:propose-verify (named gate), P:probabilistic (named server), P:forecast (named resolution mechanism). Emits the step tag and flags both mismatch diseases. |

To render a template, call the `render_template` tool with the template ref (e.g., `pragmatic-semantics/semantics-classify-statement`) and `context` as a JSON text string encoding an object with the required variables. Pass complete JSON text such as `"{\"task\":\"simplify\",\"items\":[1,2]}"`, not a wire-format object..

Copyable `render_template` context blocks (variable names from each template's `[inference]` contract):

`pragmatic-semantics/semantics-classify-statement`:
```json
"{\"statement\": \"<the statement>\", \"system_context\": \"<surrounding context, or an empty string>\"}"
```

`pragmatic-semantics/semantics-provenance-trace`:
```json
"{\"classification_result\": { \"<the whole classify output>\": \"\" }, \"statement\": \"<the statement>\", \"system_context\": \"<surrounding context, or an empty string>\"}"
```

`pragmatic-semantics/semantics-conflict-resolve`:
```json
"{\"provenance_result\": { \"<the whole trace output>\": \"\" }, \"classification_result\": { \"<the whole classify output>\": \"\" }, \"statements\": null}"
```
For the multi-statement case, pass complete JSON text such as `"{\"provenance_result\": { \"<the whole trace output>\": \"\" }, \"classification_result\": { \"<the whole classify output>\": \"\" }, \"statements\": [{ \"id\": \"S1\", \"statement\": \"<text>\" }]}"` instead of the `null` example.

`pragmatic-semantics/semantics-route-step`:
```json
"{\"step_description\": \"<the step, with its id>\", \"available_oracles\": \"<the oracles on hand, or an empty string>\"}"
```

## Regression case

The four forms are evaluated on passing and failing cases through the
`lisp-receipts` blocks beside each form (`bash kask/scripts/check-skill-lisp-forms.sh`;
the receipts carry the cases, the SKILL.md owns them, per the 2026-09-30 ruling):
`PS-1` holds unknown provenance and an unchecked specification at 0.3 and a
checked specification at 0.8 or above, with no anchor modifier when no resolution
is found; `PS-2` never lets IS beat OUGHT, breaks ties tier by tier down to a
ranked anchor, escalates two Prohibitions, a five-tier tie, and anchor-dependent
ties involving null, absent, or otherwise unranked anchors, and rejects a value
outside the tier vocabularies; `PS-3` names
an unrouted step and a D step with no oracle; the convergence gate fails on
unknown classification provenance or a skipped conflict resolution even over
a gap-free trace. `pragmatic_semantics_modifier_prose_matches_the_ps1_gate`
pins the modifier values stated in prose to the `PS-1` form.

## Constraints

- `semantics-classify-statement.j2`: IS-statements are never Prohibitions. Declarative OUGHT-statements map to Prohibition or Guardrail. Unknown provenance → confidence ≤ 0.3. Specification provenance → confidence ≥ 0.8 (verify spec is current). Ontology and spec modifiers are applied once, by gate `PS-1` only (domain_anchored +0.05, SUMO +0.03, spec_checked +0.05), which also applies the provenance caps; no resolution receives no anchor modifier. This template emits the unadjusted `base_confidence` and never applies them itself.
- `semantics-provenance-trace.j2`: Every step must identify a concrete location. Unknown source → confidence ≤ 0.2. Direct spec quotes → confidence ≥ 0.9. Inference steps reduce confidence by ≥ 0.1.
- `semantics-conflict-resolve.j2`: OUGHT never loses to IS. Two Prohibitions conflicting → escalate. Both are decided by `PS-2`, not by the model. Null or absent anchors are unranked (rank 0); anchor-dependent ties escalate rather than receiving a substitute tier. Strategy enum: override, scope, defer, confirm.
- `semantics-route-step.j2`: Every D tag names a real oracle; every P tag names its collapse path. A step tagged D where the answer has genuine multiplicity, or P where a deterministic checker exists, is flagged as a mismatch disease, never silently relabelled.
- Conflict resolution runs only if `conflicts_detected == true` or several statements were supplied. Its outcome for the convergence gate is `no_conflict` when the field was explicitly false, and `skipped` when the field was missing or the step did not run: a missing `conflicts_detected` field is not a no-conflict claim. If conflicts were detected, require a `ranked` outcome or report the unresolved conflict; never default a missing result and claim convergence.
- The convergence gate (D) covers all three analyses: classification provenance, the trace's gaps and chain confidence, and the conflict outcome.
