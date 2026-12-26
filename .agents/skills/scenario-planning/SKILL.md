---
name: scenario-planning
description: "Run a complete scenario-planning project: Schwartz framing, forces and divergent 2x2 narratives with an independent quality gate and early-warning indicators, then Tetlock quantification and Bayesian propagation, Brier-scored resolution, calibration tracking, and Chermack assessment, over the scenarios MCP server."
audience: user
---

# Scenario Planning

A complete scenario-planning project: frame the focal question
conversationally (Schwartz), quantify the event tree (Tetlock), update
on evidence, score resolutions, and assess the project itself (Chermack).
The scenarios server implements all three methodologies as one pipeline;
this skill is the operating procedure for that pipeline.

## Goal responsibilities

Follow [GOAL_INTERFACE.md](../../../kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md).
Keep project-goal acceptance separate from scenario event resolution and project-effectiveness assessment. A quantified tree does not close the human goal.

## Reference models

- Schwartz, *The Art of the Long View* (1991) — focal question, driving forces, 2x2 narratives, indicators.
- Tetlock & Gardner, *Superforecasting* (2015) — `onto_anchor` → derived `superforecasting`; Brier (1950) → derived `brier_score`.
- Chermack, *Scenario Planning in Organizations* (2011) — project assessment.
- MAIA, "Time Horizons, Expected Events and the Scenario Process" (operator corpus, `zk-reference/maia-corpus/`) — the event-based template the server's data model reifies: event composition, four scenario types, three time horizons, the certainty tiers.
- `onto_anchor` → derived `scenario_planning` (Schwartz 1991; Chermack 2011; operator ruling 2026-09-25) and derived `maia_event_based_scenario_template` (operator ruling 2026-10-06).
- Formal Lean spec pins: `kask/lean/event_tree_marginalization.lean` (event-tree marginalization and noisy-OR invariants for `scenario_quantify`/`scenario_propagate`) and `kask/lean/audit_scoring_invariants.lean` (binary Brier score `[0, 1]` bounds for `scenario_score`).

## Initial and target condition

- **Initial condition (T1):** the `scenario_triage` classification, the FramingDocument (`focal_question`, `time_horizon`, `in_scope`, `out_of_scope`), and — when prior projects exist — `scenario_calibration` (resolved count, Brier, bias) read as descriptive history only; no automatic bias correction from a small resolved sample. On a first run it is null.
- **Target condition (T2):** the Convergence gate below passes and the Chermack assessment is reported.

**D/P labelling.** Every `scenario_*` tool call is D (the server is the oracle: it rejects bad probabilities, conditional lengths and cycles, and computes marginals, Bayes, synthesis and Brier). The quadrant bucketing `SP-1`, the quality-gate pass predicate `SP-2`, the implications/indicator shape gate `SP-4`, and the Convergence gate (step 21) are D — `lisp_eval` forms over the scored counts and ratings. Framing answers are the operator's (human decision). Brainstorm events, conditionals, forces and narratives are P — including the `driving-forces` micro/STEEP enumeration and the `implications-indicators` render's strategies, indicators and monitoring plan — critiqued by the separate `scenario-quality-gate` render (scenarios) + `SP-2`, `scenario_cross_validate` (divergence > 0.15 → `grill-me`, probability estimates), and, at resolution, Brier (events). Force selection is critiqued by `driving-forces.j2`'s internal independence rule, `SP-1`'s quadrant check, and the gate's axis-span criterion.

## When to Use

- The operator faces a decision under uncertainty with a time horizon
  (a strategy, an investment, a policy).
- A forecasting question deserves the full treatment: framing,
  dependencies, calibrated probabilities, and later scoring.
- Re-running an existing scenario project with new evidence.

## When NOT to Use

- A single quick probability estimate — use the `superforecasting`
  skill instead (it is the Tetlock-only fast path).
- A probability-weighted risk measure over scenario branches — the
  scenarios server's `scenario_risk_measure` computes it over
  caller-supplied branch returns (this skill is the general event-tree
  pipeline).
- The question has no deadline or no resolution criteria — refine it
  first (`scenario_triage` will classify it needs_refinement).

## Instructions

### Phase 1 — Frame (Schwartz: the focal question)

1. Call `scenario_triage` with the question. If it classifies
   needs_refinement, work with the operator to sharpen it before
   proceeding; if well_specified, a base rate may suffice — say so and
   stop unless the operator wants the full project anyway.
2. Render `scenario-planning/type-framing` with the scenario type (one
   of the four generalized types grounded in Börjeson et al. 2006 / van Notten
   et al. 2003 / van der Heijden: `periodic_tracking`, `strategic_decision`,
   `structural_shift`, `normative_pathway` — from the framing conversation's
   use case or the operator's declaration) and the subject. Carry its defaults
   — horizon, subject semantics, event question patterns — into the framing
   conversation.
3. Call `scenario_frame` with the subject. Run the 7-turn framing
   conversation it prescribes WITH the operator — you are the coach,
   not an interviewer. Do not answer for the operator.
4. Call `scenario_frame_document` with the collected answers and a required
   `evidence_ledger` to produce the typed FramingDocument. Each entry carries
   `claim`, `source_refs`, `population_protocol`, `observed_at`, `basis`
   (`observed`, `model_derived`, or `assumed`), `uncertainty`, `confidence`
   (`low`, `medium`, `high`, or `unknown`), and `conflicts`. An empty ledger
   is valid only when no load-bearing framing claim is made; otherwise record
   the claim's evidence or mark it unknown rather than inventing support.
   Keep support for each framing claim separate from scenario event
   probability; `unknown` remains unverified.
5. Scaffold the project worklist: `kanban_board_create` named
   "<subject> scenarios"; `kanban_goal_create` with the framing
   document's focal question as `goal_text`, 2–4 observable criteria
   from its success criteria and the actual specification `source`; omit routine `forecast`. Retain the returned full goal `id`.

### Phase 2 — Diverge and structure (Schwartz: brainstorm)

6. Call `scenario_brainstorm` with the framed subject (the FramingDocument's subject; pass `research_context` when research is already in hand — the tool takes subject, personas, research_context, start_round, time_horizon). Run its 4-round protocol
   (DIVERGE with the personas, GROUND in facts and base rates, LINK
   causal chains, PRUNE to the final tree).
7. If research is needed, run web searches, then call `scenario_build`
   with the research context to get the extraction scaffold, and extract
   candidate events against it. Refine the candidates into `ScenarioEvent`
   objects (yes/no questions, deadlines, dependency edges with
   conditionals).
8. Call `scenario_quantify` with the events. It returns marginals, the
   joint probability, and a sensitivity ranking. Emit the `graph` viz
   block it describes so the operator sees the tree.
9. For each quantified event, `kanban_task_create` on the project
   board: the event's question as the title, the deadline and the
   marginal probability in the description, and one criterion —
   "outcome recorded by <deadline>". Resolution (Phase 4) closes each
   task with its observed outcome as the verification evidence.

### Phase 2b — Divergent 2x2 narratives (Schwartz: axes, stories, indicators)

Run when the uncertainty is structural (the operator needs distinct
futures to plan against, not one probability). It extends the framing into
the Schwartz narrative set; the event tree from Phase 2 remains the
quantified backbone.

10. Render `scenario-planning/driving-forces` with the FramingDocument's
   `focal_question`, `planning_horizon`, and `domain` to enumerate
   microenvironment key forces, map STEEP driving forces (rated 1–5 on
   importance and uncertainty), and select two independent critical
   uncertainties as axes. Then run `lisp_eval` `SP-1` to partition
   `driving_forces` into the 2×2 `importance_uncertainty_matrix` quadrants
   (`importance >= 4` and `uncertainty >= 4` for high/high) and verify both
   `critical_uncertainties` fall in the high-importance, high-uncertainty
   quadrant:
   - form: `(begin (define hi-hi (lambda (fs) (if (or (not (listp fs)) (is_null fs)) (list) (let ((f (car fs))) (if (and (listp f) (stringp (assoc "force" f)) (numberp (assoc "importance" f)) (numberp (assoc "uncertainty" f)) (>= (assoc "importance" f) 4) (>= (assoc "uncertainty" f) 4)) (cons (assoc "force" f) (hi-hi (cdr fs))) (hi-hi (cdr fs))))))) (let ((q1 (hi-hi driving_forces)) (two (and (listp critical_uncertainties) (= (length critical_uncertainties) 2) (listp (nth 0 critical_uncertainties)) (listp (nth 1 critical_uncertainties)) (stringp (assoc "force" (nth 0 critical_uncertainties))) (stringp (assoc "force" (nth 1 critical_uncertainties))) (not (string= (assoc "force" (nth 0 critical_uncertainties)) (assoc "force" (nth 1 critical_uncertainties))))))) (list q1 two (if two (member (assoc "force" (nth 0 critical_uncertainties)) q1) false) (if two (member (assoc "force" (nth 1 critical_uncertainties)) q1) false))))`
   - env: `{ "driving_forces": <driving_forces>, "critical_uncertainties": <critical_uncertainties> }`
   - receipts:
     ```lisp-receipts
     {"gate":"SP-1","case":"two-distinct-hi-hi-pass","env":{"driving_forces":[{"force":"F1","importance":5,"uncertainty":5},{"force":"F2","importance":4,"uncertainty":4}],"critical_uncertainties":[{"force":"F1"},{"force":"F2"}]},"expected":[["F1","F2"],true,true,true]}
     {"gate":"SP-1","case":"one-uncertainty-fails","env":{"driving_forces":[{"force":"F1","importance":5,"uncertainty":5},{"force":"F2","importance":4,"uncertainty":4}],"critical_uncertainties":[{"force":"F1"}]},"expected":[["F1","F2"],false,false,false]}
     {"gate":"SP-1","case":"second-axis-not-hi-hi","env":{"driving_forces":[{"force":"F1","importance":5,"uncertainty":5},{"force":"F2","importance":2,"uncertainty":4}],"critical_uncertainties":[{"force":"F1"},{"force":"F2"}]},"expected":[["F1"],true,true,false]}
     {"gate":"SP-1","case":"duplicate-axes-and-bad-rating-refused","env":{"driving_forces":[{"force":"F1","importance":5,"uncertainty":5},{"force":"F2","importance":"high","uncertainty":5}],"critical_uncertainties":[{"force":"F1"},{"force":"F1"}]},"expected":[["F1"],false,false,false]}
     {"gate":"SP-1","case":"non-list-driving-forces-safe","env":{"driving_forces":"bad","critical_uncertainties":[{"force":"F1"},{"force":"F2"}]},"expected":[[],true,false,false]}
     {"gate":"SP-1","case":"empty-uncertainties-safe","env":{"driving_forces":[{"force":"F1","importance":5,"uncertainty":5},{"force":"F2","importance":4,"uncertainty":4}],"critical_uncertainties":[]},"expected":[["F1","F2"],false,false,false]}
     ```
11. Render `scenario-planning/axes-and-narratives` with `focal_question`,
   `critical_uncertainties`, and `planning_horizon` for the four quadrant
   narratives, then `scenario-planning/scenario-quality-gate` with
   `scenarios`, `focal_question`, and the two axis definitions (`axis_1`,
   `axis_2`) — the gate's axis-span coverage criterion is checked against the
   actual axes, not inferred from narratives. A separate render, it scores
   divergence, consistency and coverage (0–1) and flags parametric variation.
   Compute `gate_pass` deterministically via `lisp_eval` `SP-2` over the two
   renders as returned:
   - form: `(begin (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define unit (lambda (obj key) (let ((v (if (listp obj) (assoc key obj) nil))) (if (and (numberp v) (>= v 0) (<= v 1)) v nil)))) (define subs (if (listp (assoc "sub_scores" quality)) (assoc "sub_scores" quality) nil)) (define div-sub (if (listp subs) (assoc "divergence" subs) nil)) (define con-sub (if (listp subs) (assoc "consistency" subs) nil)) (define cov-sub (if (listp subs) (assoc "coverage" subs) nil)) (define d1 (unit div-sub "structural_difference")) (define d2 (unit div-sub "axis_coverage")) (define d3 (unit div-sub "naming_distinctiveness")) (define d4 (unit div-sub "assumption_challenge")) (define c1 (unit con-sub "internal_logic")) (define c2 (unit con-sub "causal_chain")) (define c3 (unit con-sub "alignment")) (define v1 (unit cov-sub "axis_span")) (define v2 (unit cov-sub "blind_spots")) (define v3 (unit cov-sub "boundary_cases")) (define div (if (and (numberp d1) (numberp d2) (numberp d3) (numberp d4)) (/ (+ (* 40 d1) (* 30 d2) (* 15 d3) (* 15 d4)) 100) nil)) (define con (if (and (numberp c1) (numberp c2) (numberp c3)) (/ (+ (* 40 c1) (* 35 c2) (* 25 c3)) 100) nil)) (define cov (if (and (numberp v1) (numberp v2) (numberp v3)) (/ (+ (* 35 v1) (* 35 v2) (* 30 v3)) 100) nil)) (define flag (assoc "parametric_variation_flag" quality)) (define n (if (listp scenarios) (length scenarios) 0)) (define findings (if (listp (assoc "gate_findings" quality)) (assoc "gate_findings" quality) (list))) (define any-fail (lambda (fs) (if (is_null fs) (not t) (if (string= (text-of (car fs) "status") "fail") t (any-fail (cdr fs)))))) (define malformed (or (is_null div) (is_null con) (is_null cov) (not (or (eq flag t) (eq flag (not t)))))) (define reasons (if malformed (list) (append (if (= n 4) (list) (list "scenario_count_not_four")) (if (eq flag t) (list "parametric_variation") (list)) (if (>= div 0.6) (list) (list "divergence_below_0.6")) (if (>= con 0.6) (list) (list "consistency_below_0.6")) (if (>= cov 0.6) (list) (list "coverage_below_0.6"))))) (define pass (and (not malformed) (is_null reasons))) (list (list "gate_pass" pass) (list "verdict" (cond (malformed "malformed_render") (pass "pass") (t "revise"))) (list "reasons" reasons) (list "render_findings_agree" (if malformed (not t) (eq (any-fail findings) (not pass)))) (list "scenario_count" n) (list "divergence" div) (list "consistency" con) (list "coverage" cov)))`
   - env: `{ "scenarios": <the axes-and-narratives render's scenarios array>, "quality": <the scenario-quality-gate render output, unchanged> }`
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"SP-2","case":"pass","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"pass","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.8,"axis_coverage":0.8,"naming_distinctiveness":0.8,"assumption_challenge":0.8},"consistency":{"internal_logic":0.7,"causal_chain":0.7,"alignment":0.7},"coverage":{"axis_span":0.6,"blind_spots":0.6,"boundary_cases":0.6}},"parametric_variation_flag":false}},"expected":{"gate_pass":true,"verdict":"pass","reasons":[],"render_findings_agree":true,"scenario_count":4,"divergence":0.8,"consistency":0.7,"coverage":0.6}}
     {"gate":"SP-2","case":"divergence-below-floor","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"fail","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.5,"axis_coverage":0.5,"naming_distinctiveness":0.5,"assumption_challenge":0.5},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":false}},"expected":{"gate_pass":false,"verdict":"revise","reasons":["divergence_below_0.6"],"render_findings_agree":true,"scenario_count":4,"divergence":0.5,"consistency":0.8,"coverage":0.8}}
     {"gate":"SP-2","case":"silent-fail-disagrees","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"pass","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.5,"axis_coverage":0.5,"naming_distinctiveness":0.5,"assumption_challenge":0.5},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":false}},"expected":{"gate_pass":false,"verdict":"revise","reasons":["divergence_below_0.6"],"render_findings_agree":false,"scenario_count":4,"divergence":0.5,"consistency":0.8,"coverage":0.8}}
     {"gate":"SP-2","case":"three-scenarios","env":{"scenarios":[{},{},{}],"quality":{"gate_findings":[{"criterion":"divergence","status":"fail","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.8,"axis_coverage":0.8,"naming_distinctiveness":0.8,"assumption_challenge":0.8},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":false}},"expected":{"gate_pass":false,"verdict":"revise","reasons":["scenario_count_not_four"],"render_findings_agree":true,"scenario_count":3,"divergence":0.8,"consistency":0.8,"coverage":0.8}}
     {"gate":"SP-2","case":"parametric-variation","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"fail","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.8,"axis_coverage":0.8,"naming_distinctiveness":0.8,"assumption_challenge":0.8},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":true}},"expected":{"gate_pass":false,"verdict":"revise","reasons":["parametric_variation"],"render_findings_agree":true,"scenario_count":4,"divergence":0.8,"consistency":0.8,"coverage":0.8}}
     {"gate":"SP-2","case":"malformed-sub-score-above-one","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"pass","note":"n"}],"sub_scores":{"divergence":{"structural_difference":1.2,"axis_coverage":0.8,"naming_distinctiveness":0.8,"assumption_challenge":0.8},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":false}},"expected":{"gate_pass":false,"verdict":"malformed_render","reasons":[],"render_findings_agree":false,"scenario_count":4,"divergence":null,"consistency":0.8,"coverage":0.8}}
     {"gate":"SP-2","case":"malformed-text-flag","env":{"scenarios":[{"name":"a"},{"name":"b"},{"name":"c"},{"name":"d"}],"quality":{"gate_findings":[{"criterion":"divergence","status":"pass","note":"n"}],"sub_scores":{"divergence":{"structural_difference":0.8,"axis_coverage":0.8,"naming_distinctiveness":0.8,"assumption_challenge":0.8},"consistency":{"internal_logic":0.8,"causal_chain":0.8,"alignment":0.8},"coverage":{"axis_span":0.8,"blind_spots":0.8,"boundary_cases":0.8}},"parametric_variation_flag":"no"}},"expected":{"gate_pass":false,"verdict":"malformed_render","reasons":[],"render_findings_agree":false,"scenario_count":4,"divergence":0.8,"consistency":0.8,"coverage":0.8}}
     ```
   - `pass`, or `revise` with `reasons` (`scenario_count_not_four`, `parametric_variation`, `divergence_below_0.6`, `consistency_below_0.6`, `coverage_below_0.6`), or `malformed_render` (a score missing, non-numeric or outside 0–1, or a flag that is not a boolean). `render_findings_agree` is false when the quality render's `gate_findings` carry no `fail` for a failing gate (or a `fail` for a passing one) — report it; the computed verdict governs.
   A failing gate revises the narratives its fix notes name and re-runs once
   (max 2 cycles); a second failure delivers the scenarios with the fix notes
   shown.
12. Render `scenario-planning/implications-indicators` with `focal_question`
   and `scenarios`. Consume the richer output: stable indicator and strategy
   IDs, complete trigger/evidence objects, per-scenario `residual_risk`,
   top-level `action_comparison` (including the current plan, costs,
   feasibility, reversibility and unresolved assumptions), and `next_evidence`
   naming the next observation and its expected decision change. Limit every
   robustness claim to the constructed scenario set and report its costs and
   exceptions. Run `lisp_eval` `SP-4` over the actual output arrays; a shape
   failure returns the output for correction. SP-4 checks structure, not
   scenario truth. When SP-4 passes, read the current project with
   `scenario_project_get`, merge its existing `indicators` with the rendered
   `early_indicators` by stable `id` (rendered entries replace the same ID;
   legacy entries remain unchanged), then call `scenario_project_update` with
   `project_id` and the merged `indicators`. The update replaces the stored
   list, so never pass only the new render output when legacy indicators
   exist. Read the project back with `scenario_project_get` and verify the
   trigger/evidence round-trip; a persistence or read-back failure returns for
   correction, and probability tools remain unchanged. Carry whether
   indicators were defined into Phase 5's `scenario_assess`
   (`has_early_warning_indicators`, a boolean).
   #### SP-4 JSON type gate

   Run this `jq` filter over the actual output before SP-4. An empty array means all five inputs are arrays; a nonempty array names the invalid inputs and refuses them. This JSON-boundary check is required because the Lisp evaluator cannot distinguish an empty object from an empty array:

   ```jq
   . as $root
   | ["early_indicators", "robust_strategies", "contingent_strategies", "action_comparison", "next_evidence"]
   | map(select($root[.] | type != "array"))
   ```

   - form: `(begin (define rows (lambda (v) (if (listp v) v (list)))) (define text-of (lambda (row key) (if (and (listp row) (stringp (assoc key row))) (assoc key row) ""))) (define nonblank (lambda (row key) (boundary-ok "" (text-of row key)))) (define values (lambda (rs key) (if (is_null rs) (list) (cons (text-of (car rs) key) (values (cdr rs) key))))) (define invalid-ids (lambda (ids) (if (is_null ids) (list) (if (or (not (boundary-ok "" (car ids))) (member (car ids) (cdr ids))) (cons (car ids) (invalid-ids (cdr ids))) (invalid-ids (cdr ids)))))) (define indicator-ids (values (rows early_indicators) "id")) (define strategy-ids (append (values (rows robust_strategies) "strategy_id") (values (rows contingent_strategies) "strategy_id"))) (define unresolved-trigger-refs (lambda (rs) (if (is_null rs) (list) (let ((ref (text-of (car rs) "trigger_indicator_id"))) (if (and (> (length ref) 0) (member ref indicator-ids)) (unresolved-trigger-refs (cdr rs)) (cons ref (unresolved-trigger-refs (cdr rs)))))))) (define unresolved-action-refs (lambda (rs) (if (is_null rs) (list) (let ((ref (text-of (car rs) "strategy_id"))) (if (and (> (length ref) 0) (member ref strategy-ids)) (unresolved-action-refs (cdr rs)) (cons ref (unresolved-action-refs (cdr rs)))))))) (define complete-trigger (lambda (row) (let ((t (assoc "trigger" row))) (and (listp t) (nonblank t "measure") (nonblank t "threshold") (nonblank t "review_at") (nonblank t "owner") (nonblank t "action"))))) (define incomplete-triggers (lambda (rs) (if (is_null rs) (list) (if (complete-trigger (car rs)) (incomplete-triggers (cdr rs)) (cons (text-of (car rs) "id") (incomplete-triggers (cdr rs))))))) (define strings-ok (lambda (xs) (if (is_null xs) true (and (stringp (car xs)) (boundary-ok "" (car xs)) (strings-ok (cdr xs)))))) (define valid-evidence (lambda (row) (let ((e (assoc "evidence" row))) (and (listp e) (member (text-of e "basis") (list "observed" "model_derived" "assumed")) (member (text-of e "confidence") (list "low" "medium" "high" "unknown")) (listp (assoc "source_refs" e)) (> (length (assoc "source_refs" e)) 0) (strings-ok (assoc "source_refs" e)) (nonblank e "discriminating_observation") (nonblank e "residual_risk"))))) (define invalid-evidence (lambda (rs) (if (is_null rs) (list) (if (valid-evidence (car rs)) (invalid-evidence (cdr rs)) (cons (text-of (car rs) "id") (invalid-evidence (cdr rs))))))) (define complete-action (lambda (row) (and (or (eq (assoc "is_current_plan" row) true) (eq (assoc "is_current_plan" row) false)) (nonblank row "outcome") (nonblank row "cost") (nonblank row "feasibility") (nonblank row "reversibility") (listp (assoc "unresolved_assumptions" row)) (strings-ok (assoc "unresolved_assumptions" row))))) (define incomplete-actions (lambda (rs) (if (is_null rs) (list) (if (complete-action (car rs)) (incomplete-actions (cdr rs)) (cons (text-of (car rs) "strategy_id") (incomplete-actions (cdr rs))))))) (define current-plan-missing (lambda (rs) (if (is_null rs) true (if (eq (assoc "is_current_plan" (car rs)) true) false (current-plan-missing (cdr rs)))))) (define incomplete-next (lambda (rs i) (if (is_null rs) (list) (if (and (nonblank (car rs) "observation") (nonblank (car rs) "expected_decision_change") (nonblank (car rs) "owner") (nonblank (car rs) "review_at")) (incomplete-next (cdr rs) (+ i 1)) (cons i (incomplete-next (cdr rs) (+ i 1))))))) (if (not (and (listp early_indicators) (listp robust_strategies) (listp contingent_strategies) (listp action_comparison) (listp next_evidence))) (list (list "passed" false) (list "invalid_input_types" (append (if (listp early_indicators) (list) (list "early_indicators")) (if (listp robust_strategies) (list) (list "robust_strategies")) (if (listp contingent_strategies) (list) (list "contingent_strategies")) (if (listp action_comparison) (list) (list "action_comparison")) (if (listp next_evidence) (list) (list "next_evidence"))))) (let ((invalid-indicators (invalid-ids indicator-ids)) (invalid-strategy-ids (invalid-ids strategy-ids)) (unresolved (append (unresolved-trigger-refs (rows contingent_strategies)) (unresolved-action-refs (rows action_comparison)))) (incomplete-trigger-ids (incomplete-triggers (rows early_indicators))) (invalid-evidence-ids (invalid-evidence (rows early_indicators))) (incomplete-action-comparison (incomplete-actions (rows action_comparison))) (missing-current-plan (if (current-plan-missing (rows action_comparison)) (list "missing_current_plan") (list))) (incomplete-next-evidence (incomplete-next (rows next_evidence) 0))) (list (list "passed" (and (is_null invalid-strategy-ids) (is_null invalid-indicators) (is_null unresolved) (is_null incomplete-trigger-ids) (is_null invalid-evidence-ids) (is_null incomplete-action-comparison) (is_null missing-current-plan) (is_null incomplete-next-evidence))) (list "invalid_strategy_ids" invalid-strategy-ids) (list "invalid_indicator_ids" invalid-indicators) (list "unresolved_strategy_references" unresolved) (list "incomplete_trigger_ids" incomplete-trigger-ids) (list "invalid_evidence_ids" invalid-evidence-ids) (list "incomplete_next_evidence" incomplete-next-evidence) (list "incomplete_action_comparison" incomplete-action-comparison) (list "missing_current_plan" missing-current-plan)))))`
   - env: `{ "early_indicators": <early_indicators>, "robust_strategies": <robust_strategies>, "contingent_strategies": <contingent_strategies>, "action_comparison": <action_comparison>, "next_evidence": <next_evidence> }`
   - result: non-array top-level inputs return `passed: false` with `invalid_input_types`; indicator and strategy IDs must be nonblank and unique, with strategy failures reported in `invalid_strategy_ids`.
   - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
     ```lisp-receipts
     {"gate":"SP-4","case":"complete-unknown-evidence-passes","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"lead time","threshold":"> 16 weeks","review_at":"2027-01-15T12:00:00Z","owner":"procurement","action":"review sourcing"},"evidence":{"confidence":"unknown","basis":"assumed","source_refs":["report"],"discriminating_observation":"two reports","residual_risk":"lag"}}],"robust_strategies":[{"strategy_id":"strat-r"}],"contingent_strategies":[{"strategy_id":"strat-c","trigger_indicator_id":"ind-1"}],"action_comparison":[{"strategy_id":"strat-c","is_current_plan":true,"outcome":"o","cost":"c","feasibility":"f","reversibility":"r","unresolved_assumptions":[]}],"next_evidence":[{"observation":"two monthly reports","expected_decision_change":"switch suppliers","owner":"procurement","review_at":"2027-01-15T12:00:00Z"}]},"expected":{"passed":true,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":[]}}
     {"gate":"SP-4","case":"duplicate-indicator-id-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}},{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":["ind-1"],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"blank-indicator-id-fails","env":{"early_indicators":[{"id":"","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[""],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"unresolved-strategy-references-fail","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[{"strategy_id":"strat-r"}],"contingent_strategies":[{"strategy_id":"strat-c","trigger_indicator_id":"missing-ind"}],"action_comparison":[{"strategy_id":"missing-strat"}],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":["missing-ind","missing-strat"],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":["missing-strat"],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"incomplete-trigger-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":["ind-1"],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"invalid-evidence-vocabulary-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"certain","basis":"guessed"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":["ind-1"],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"incomplete-next-evidence-fails","env":{"early_indicators":[],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[{"observation":"two reports","expected_decision_change":"","owner":"o","review_at":"r"}]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[0],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"whitespace-trigger-owner-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"   ","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":["ind-1"],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"empty-evidence-source-refs-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":[],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":["ind-1"],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"blank-evidence-observation-fails","env":{"early_indicators":[{"id":"ind-1","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":" ","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":["ind-1"],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"incomplete-action-comparison-fails","env":{"early_indicators":[],"robust_strategies":[{"strategy_id":"strat-r"}],"contingent_strategies":[],"action_comparison":[{"strategy_id":"strat-r","is_current_plan":true,"outcome":"","cost":"c","feasibility":"f","reversibility":"r","unresolved_assumptions":[]}],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":["strat-r"],"missing_current_plan":[]}}
     {"gate":"SP-4","case":"missing-current-plan-fails","env":{"early_indicators":[],"robust_strategies":[{"strategy_id":"strat-r"}],"contingent_strategies":[],"action_comparison":[{"strategy_id":"strat-r","is_current_plan":false,"outcome":"o","cost":"c","feasibility":"f","reversibility":"r","unresolved_assumptions":[]}],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"incomplete-next-evidence-owner-fails","env":{"early_indicators":[],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[{"observation":"two reports","expected_decision_change":"switch","owner":"","review_at":"2027-01-15T12:00:00Z"}]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[0],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"wrong-top-level-types-fail-closed","env":{"early_indicators":"bad","robust_strategies":"bad","contingent_strategies":"bad","action_comparison":"bad","next_evidence":"bad"},"expected":{"passed":false,"invalid_input_types":["early_indicators","robust_strategies","contingent_strategies","action_comparison","next_evidence"]}}
     {"gate":"SP-4","case":"whitespace-indicator-id-fails","env":{"early_indicators":[{"id":"   ","trigger":{"measure":"m","threshold":"t","review_at":"r","owner":"o","action":"a"},"evidence":{"confidence":"low","basis":"observed","source_refs":["r"],"discriminating_observation":"d","residual_risk":"r"}}],"robust_strategies":[],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":[],"invalid_indicator_ids":["   "],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     {"gate":"SP-4","case":"duplicate-strategy-id-fails","env":{"early_indicators":[],"robust_strategies":[{"strategy_id":"strat-r"},{"strategy_id":"strat-r"}],"contingent_strategies":[],"action_comparison":[],"next_evidence":[]},"expected":{"passed":false,"invalid_strategy_ids":["strat-r"],"invalid_indicator_ids":[],"unresolved_strategy_references":[],"incomplete_trigger_ids":[],"invalid_evidence_ids":[],"incomplete_next_evidence":[],"incomplete_action_comparison":[],"missing_current_plan":["missing_current_plan"]}}
     ```

### Phase 3 — Quantify and update (Tetlock)

13. To compare an estimate with historical evidence, call `scenario_calibrate`
   with Fermi sub-questions and, when available, an `outside_view` containing
   `reference_class`, `source`, `outcome_count`, and `sample_size`. Read the
   Fermi summary and observed frequency separately. Neither adjusts or
   certifies the forecast.
14. On new evidence for a single event, call `scenario_update` (Bayes; it
   takes the project-wide `forecast_id`) and then `scenario_propagate`
   with the full event list and the event's new prior to recompute
   descendants and the joint (propagate takes events, event_id, new_prior
   — no forecast_id). Mint a `forecast_id` for each frozen prospective declaration. Call `scenario_declare` with `forecast_id`, full `events`, exact event-ID → UTC timestamp `resolution_at` map and a named `resolver` before outcome visibility. When declaring a reviewed tree, also pass its `reviewed_marginals` keyed by every event ID. If they do not match the server's recomputation, return to quantification and human review; do not retry without the check. Revised probabilities, propositions or horizons require a new identity; calibrate and propagate do not declare a forecast. The propagation
   journal is the audit
   record — report the deltas. When the evidence is an OBSERVATION (an
   observed probability, an occurred/not-occurred outcome, or a likelihood
   ratio) rather than a prior revision, call
   `scenario_recompute_posteriors` instead — it recomputes in BOTH
   directions (backward to ancestors as well as forward to descendants),
   on polytrees; the server refuses multiply-connected graphs. Inspect
   evidence on dependent events with `persist: false`: only root evidence
   can be persisted with the existing conditional tables.
15. When multiple independent perspectives exist, collect them and call
   `scenario_synthesize` (dragonfly-eye, explicitly equal weights; historical losses are not comparable reliability weights).
16. Call `scenario_cross_validate` comparing your estimate against
    the server-computed one. If divergence exceeds 0.15, activate the
    `grill-me` skill on the diverging sub-questions before proceeding,
    with `respondent: agent` (your own estimate is the work examined:
    a separate examiner session where one can be spawned, and every
    answer cites its evidence). The tool's `grill_me_questions` are
    offered to the examiner as candidate drafts, not asked verbatim.
    Bound: one grill-me pass per diverging sub-question set;
    divergence > 0.15 that persists after one pass is recorded with
    both estimates and flagged for operator adjudication.

### Phase 4 — Resolve and learn (the Brier loop)

Prospective admission requires `declared_at < resolution_at` for every event;
the map keys must exactly match event IDs and each cutoff's UTC date must match
its descriptive `deadline`. `scenario_score` cannot resolve before the cutoff.
The entire declaration is one synced journal event: same-ID identical retries
are idempotent even after cutoff, preserving original timestamps/probabilities;
changed membership/proposition/probability/cutoff/resolver conflicts. Old date-only
declarations remain unscored history; never repair them by post-outcome admission.

17. Before resolution, call `scenario_declare` with `forecast_id`, full events, exact event-ID → UTC timestamp `resolution_at` map and a named outcome-source `resolver` if not already declared, using the reviewed-tree check in step 14. Never declare after observing the outcome. At resolution call `scenario_score` with the same ID and the observed outcomes; the server reads the frozen events and resolver from the stored declaration. The server scores stored tree marginals, not resolution-time inputs; duplicate/conflicting outcomes are refused. Report raw loss, event counts, convention and limitations, not universal bands. Declaration records a caller-reported source rule, not authentication. A score is evidence for Review, never automatic task verification or human goal closure.
18. Call `scenario_calibration` for descriptive eligible-history bins. Report
    `signed_probability_error` (mean p−outcome in qualifying bins) with
    `signed_probability_error_sample_count`, `signed_probability_error_qualifying_bins`
    and `signed_probability_error_bin_min_count`. Empty/unqualified evidence is
    null/insufficient, not zero. Signed errors can cancel and flip when the event
    is complemented: they do not diagnose confidence or certify calibration.

### Phase 5 — Assess (Chermack)

19. Call `scenario_assess` with the project id (the framing
    document's subject, by default — the project record created at step 4
    is the assessment's anchor; an unknown id is not found). The record
    derives event and dependency counts from its stored tree and
    Preparation from its framing document; supply only what the record
    cannot know — perspective count, disagreement score, strategies
    generated and implemented, learning events, early-warning
    indicators. Report the per-phase scores, gaps, strengths, and
    recommendations.
20. Record worker progress with `kanban_goal_judge` against every criterion. Request native human closure separately; Chermack findings, worker claims, human choice and optional forecast results must not be conflated.

### Convergence

21. Gate `SP-3` — over the `scenario_score` response and the declared
    events. First compute the events past their deadline with `terminal`:
    `jq -c --arg today $(date -u +%F) -f due.jq` over `{"events": <the declared events>}`, with `due.jq` saved verbatim from:

    ```jq
    [.events[] | select(.deadline < $today) | .id]
    ```

    Then call `lisp_eval`:
    - form: `(begin (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define rows (if (and (listp score) (listp (assoc "per_event" score))) (assoc "per_event" score) (list))) (define scored (if (numberp (assoc "scored_count" score)) (assoc "scored_count" score) 0)) (define resolved-ids (lambda (rs) (if (is_null rs) (list) (if (or (eq (assoc "outcome" (car rs)) t) (eq (assoc "outcome" (car rs)) (not t))) (cons (text-of (car rs) "event_id") (resolved-ids (cdr rs))) (resolved-ids (cdr rs)))))) (define done (resolved-ids rows)) (define due (if (listp past_deadline_ids) past_deadline_ids (list))) (define missing (lambda (xs) (if (is_null xs) (list) (if (member (car xs) done) (missing (cdr xs)) (cons (car xs) (missing (cdr xs))))))) (define unresolved (missing due)) (define unmatched (if (listp (assoc "unmatched_outcome_ids" score)) (assoc "unmatched_outcome_ids" score) (list))) (list (list "verdict" (cond ((or (is_null score) (not (listp score)) (not (numberp (assoc "scored_count" score)))) "score_missing") ((not (is_null unmatched)) "outcomes_unmatched") ((not (is_null unresolved)) "unresolved_past_deadline") ((= scored 0) "nothing_scored") (t "complete"))) (list "scored_count" scored) (list "resolved_events" done) (list "unresolved_past_deadline" unresolved) (list "unmatched_outcome_ids" unmatched) (list "calibration_claimable" (>= scored 10))))`
    - env: `{ "score": <the scenario_score response, unchanged; null if the call failed>, "past_deadline_ids": <the jq output> }`
    - receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
      ```lisp-receipts
      {"gate":"SP-3","case":"complete","env":{"score":{"forecast_id":"f","event_count":2,"scored_count":2,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"},{"event_id":"e3","forecast_probability":0.6,"outcome":false,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":[]},"past_deadline_ids":["e1","e3"]},"expected":{"verdict":"complete","scored_count":2,"resolved_events":["e1","e3"],"unresolved_past_deadline":[],"unmatched_outcome_ids":[],"calibration_claimable":false}}
      {"gate":"SP-3","case":"unresolved-past-deadline","env":{"score":{"forecast_id":"f","event_count":2,"scored_count":2,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"},{"event_id":"e3","forecast_probability":0.6,"outcome":false,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":[]},"past_deadline_ids":["e1","e3","e4"]},"expected":{"verdict":"unresolved_past_deadline","scored_count":2,"resolved_events":["e1","e3"],"unresolved_past_deadline":["e4"],"unmatched_outcome_ids":[],"calibration_claimable":false}}
      {"gate":"SP-3","case":"future-dated-does-not-block","env":{"score":{"forecast_id":"f","event_count":2,"scored_count":2,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"},{"event_id":"e3","forecast_probability":0.6,"outcome":false,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":[]},"past_deadline_ids":["e1"]},"expected":{"verdict":"complete","scored_count":2,"resolved_events":["e1","e3"],"unresolved_past_deadline":[],"unmatched_outcome_ids":[],"calibration_claimable":false}}
      {"gate":"SP-3","case":"outcomes-unmatched","env":{"score":{"forecast_id":"f","event_count":1,"scored_count":2,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":["zz"]},"past_deadline_ids":[]},"expected":{"verdict":"outcomes_unmatched","scored_count":2,"resolved_events":["e1"],"unresolved_past_deadline":[],"unmatched_outcome_ids":["zz"],"calibration_claimable":false}}
      {"gate":"SP-3","case":"nothing-scored","env":{"score":{"forecast_id":"f","event_count":0,"scored_count":0,"per_event":[],"unmatched_outcome_ids":[]},"past_deadline_ids":[]},"expected":{"verdict":"nothing_scored","scored_count":0,"resolved_events":[],"unresolved_past_deadline":[],"unmatched_outcome_ids":[],"calibration_claimable":false}}
      {"gate":"SP-3","case":"null-score-missing","env":{"score":null,"past_deadline_ids":[]},"expected":{"verdict":"score_missing","scored_count":0,"resolved_events":[],"unresolved_past_deadline":[],"unmatched_outcome_ids":null,"calibration_claimable":false}}
      {"gate":"SP-3","case":"text-score-missing","env":{"score":"error","past_deadline_ids":[]},"expected":{"verdict":"score_missing","scored_count":0,"resolved_events":[],"unresolved_past_deadline":[],"unmatched_outcome_ids":null,"calibration_claimable":false}}
      {"gate":"SP-3","case":"twelve-claimable","env":{"score":{"forecast_id":"f","event_count":1,"scored_count":12,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":[]},"past_deadline_ids":["e1"]},"expected":{"verdict":"complete","scored_count":12,"resolved_events":["e1"],"unresolved_past_deadline":[],"unmatched_outcome_ids":[],"calibration_claimable":true}}
      {"gate":"SP-3","case":"nine-not-claimable","env":{"score":{"forecast_id":"f","event_count":1,"scored_count":9,"per_event":[{"event_id":"e1","forecast_probability":0.6,"outcome":true,"brier_score":0.16,"scoring_status":"scored"}],"unmatched_outcome_ids":["e1"]},"past_deadline_ids":["e1"]},"expected":{"verdict":"outcomes_unmatched","scored_count":9,"resolved_events":["e1"],"unresolved_past_deadline":[],"unmatched_outcome_ids":["e1"],"calibration_claimable":false}}
      ```
    - `complete`: every past-deadline event has a recorded outcome in `per_event` and at least one event was scored. `unresolved_past_deadline` names the events still open; `outcomes_unmatched` echoes the server's `unmatched_outcome_ids`; `nothing_scored` and `score_missing` are not completion. `calibration_claimable` is true only at `scored_count` ≥ 10 — below that, say the curve is thin.

## Regression case

`bash kask/scripts/check-skill-lisp-forms.sh` evaluates the authored `SP-1`, `SP-2`, and `SP-3` (their `lisp-receipts` blocks beside the forms): `SP-1` over two distinct high-importance/high-uncertainty axes, fewer than two uncertainties, an axis outside Q1, duplicate axes with a non-numeric rating, and malformed `driving_forces`; `SP-2` over four divergent scenarios at 0.8/0.7/0.6 (pass), divergence 0.59 and 0.5 (revise, named), three scenarios, the parametric flag set, a render whose findings disagree with the computed verdict, a textual score and a score above 1 (malformed); `SP-3` over two past-deadline events both scored (complete), a third past-deadline event unscored (unresolved, named), an unmatched outcome id, zero scored, a null response, and twelve scored (calibration claimable). `bash kask/scripts/cargo-test-nonzero.sh -p agent --lib scenario_planning_` runs the authored `due.jq` over events before, on and after today.

`SP-4` is evaluated over a complete output with `unknown` evidence confidence (pass), wrong-type top-level inputs (fail closed), duplicate, blank and whitespace indicator IDs, duplicate strategy IDs, unresolved indicator and strategy references, an incomplete trigger, invalid basis/confidence values, and next evidence missing its expected decision change. These receipts prove reference and field shape only; they do not establish that a scenario, trigger or evidence claim is true.

Render `scenario-planning/type-framing` once per scenario type
(`periodic_tracking`, `strategic_decision`, `structural_shift`,
`normative_pathway`) — each render emits that type's default horizon,
subject semantics, and event question patterns. Render
`scenario-planning/scenario-quality-gate` with a FOUR-scenario
divergent set (one per quadrant — the exactly-four threshold is part of
what the gate enforces; it must score divergence, consistency and
coverage) and with a near-duplicate pair (the divergence score must fall
and the parametric-variation flag must fire). The `scenario_*`
MCP seams need live server state; they are a recorded scope boundary, not
run here.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `type-framing.j2` | MAIA per-type framing defaults: default horizon, subject semantics, event question patterns, and basis guidance for the framing conversation. |
| `driving-forces.j2` | Enumerate microenvironment key forces, map STEEP driving forces on importance × uncertainty, and select two independent critical uncertainties. |
| `axes-and-narratives.j2` | Four divergent quadrant narratives on the two axes. |
| `scenario-quality-gate.j2` | Separate gate scoring divergence, consistency and coverage (0–1) with fix notes; `gate_pass` computed by `SP-2` `lisp_eval`. |
| `implications-indicators.j2` | Robust and contingent strategies with stable references, complete trigger/evidence objects, action comparison, residual risks and next evidence; shape-checked by `SP-4`. |

Copyable context documents (field names and types from each template's `[inference]` contract). Write each block below to a UTF-8 JSON file and pass its path as `context_path`, not as a wire-format `context` object; when using `context`, pass the complete JSON text string encoding the same object.

`scenario-planning/type-framing`:
```json
{
  "scenario_type": "<periodic_tracking|strategic_decision|structural_shift|normative_pathway>",
  "subject": "<subject>"
}
```

`scenario-planning/driving-forces`:
```json
{
  "focal_question": "<focal question>",
  "planning_horizon": "<tactical|strategic|long_term>",
  "domain": "<domain>"
}
```

`scenario-planning/axes-and-narratives`:
```json
{
  "focal_question": "<focal question>",
  "critical_uncertainties": [],
  "planning_horizon": "<tactical|strategic|long_term>"
}
```

`scenario-planning/scenario-quality-gate`:
```json
{
  "scenarios": [],
  "focal_question": "<focal question>",
  "axis_1": {},
  "axis_2": {}
}
```

`scenario-planning/implications-indicators`:
```json
{
  "focal_question": "<focal question>",
  "scenarios": []
}
```

## Constraints

- The kanban scaffold is the project's worklist: per-event tasks carry
  deadlines so resolution is trackable; do not create tasks for events
  pruned during brainstorming.
- `scenario_build` does NOT persist anything — do not tell the operator
  scenarios are "saved for later scoring". Persistence belongs to
  `scenario_frame_document`, `scenario_quantify`/`scenario_propagate`,
  `scenario_project_update`, `scenario_declare`, and `scenario_score`.
- Probabilities outside [0,1], conditionals whose length is not
  2^parents, and cycles are rejected by the server — fix the input,
  never work around the rejection.
- Scenarios are plausible narratives, not claims with a modality; quantified events are inductive/probable estimates — if any are exported as claims, `logic`'s LOG-1 applies to them; no scenario ever carries `certain`.
- Withhold is honest: an unverified or low-confidence external prior is
  an unknown, not a base rate. Report withheld inputs as unknowns.
- Keep the strength of support for an indicator separate from the probability
  of the scenario event; `unknown` remains unverified. `SP-4` checks shape and
  reference resolution only, not scenario truth.
- If any MCP tool call fails, call `curator_report_skill_use_issue`
  with skill_name "scenario-planning", the tool name, and the error;
  continue with the best available information.
