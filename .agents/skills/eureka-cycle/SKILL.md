---
name: eureka-cycle
description: "Run one human-chaired discovery cycle over the Open Questions board: intake and routing (research-resolvable vs experiment-requiring vs forecasting), recall-cited candidate generation, the PI funding gate, delegated lifecycles (hypothesis-testing, self-improvement, research runs), sealed pre-registered experiments, resolution at the gemba walk, and a study report. A loop orchestrator and router — it owns no lifecycle."
audience: user
dependencies: [hypothesis-testing, self-improvement, superforecasting, scenario-planning]
---

# Eureka Cycle

One invocation runs one full discovery cycle, session-chaired: the operator holds
the question, the funding gate and selection. This skill is the loop layer above
the lifecycle owners — it never frames, designs, executes or audits an experiment
itself; it routes to the owners and carries the cycle's memory.

## Reference models

- **Socher, *The Eureka Machine* (2026)** — the vision of a full-stack scientific
  superintelligence (a living map of human knowledge, a model of physical reality,
  simulations, autonomous labs, an agent swarm of AI scientists on top), and
  **Recursive's automated-research system**: it "automates the full research loop:
  proposing ideas, implementing them, testing them, and using the results to decide
  what to try next. It explores multiple directions in parallel, builds on earlier
  experiments, and combines promising ideas", validating results "for reward hacks
  and variance before treating improved performance as real progress"
  (`recursive.com/updates/first-steps-toward-automated-ai-research` and
  `recursive.com/updates/introducing-recursive-flint`, both headed "Oct 18,
  2026" when read 2026-12-14, research run `8b810eea2947e042`; the first
  page's related-card label reads "Jun 11, 2026", so no original publication
  date is asserted).
  The name borrows the loop **topology**, not the autonomy claims: this platform's
  pole is human-chaired (the co-research charter,
  `kask/docs/architecture/core/co-research-environment.md`). No parity with
  Recursive's machine is claimed.
- **The P8 experiment protocol**
  (`kask/docs/research/experimentation-reference-model.md`): declare / vary /
  test / select / retain; the pre-registered, Brier-scored prediction as the
  controller; Q1=b budgeted auto-run for deterministic-fitness experiments; Q4=A
  the gemba walk as the single selection surface; the headroom pre-check.
- **The delegated lifecycles**: `hypothesis-testing` (the one end-to-end
  scientific inquiry lifecycle — its SKILL.md pipeline is the protocol this loop
  hands each scientific candidate to) and `self-improvement` (artifact lifecycles
  plus the `si-agenda-generator`, the machine-side intake whose `proposed`
  experiment queue this loop reads at ORIENT and never re-hosts).
- **Tetlock question triage** (`scenario_triage`, `superforecasting` stage 0) —
  the anchored vocabulary for resolvability judgment at the ROUTE step; a
  forecasting question routes onward to `superforecasting` rather than being
  re-triaged here.

## Initial and target condition

- **Initial condition:** funded question(s) on the Open Questions board (the PI has moved
  them to `ready`), operator authority to run one session-chaired cycle, and the
  recall context assembled at ORIENT.
- **Target condition:** every funded question of the cycle reaches a resolution record
  (adopt / fossil / answer) or a typed stop, with a grounding-verified study
  report on the question's board card; nothing routed to spend without the
  funding gate; every prediction's confidence recorded pre-seal.

## When to Use

- One or more funded questions are waiting on the Open Questions board and the
  operator asks for a discovery cycle.
- The operator files a new question and asks for intake, routing and candidate
  generation.
- A cycle's resolution records exist and the operator asks for the study report.

## When NOT to Use

- One scientific hypothesis needs its full lifecycle — use `hypothesis-testing`
  directly; this skill routes to it and never replaces it.
- One artifact / self-improvement experiment — use `self-improvement`.
- Forecasting one resolvable question — use `superforecasting`.
- Project-scale scenario construction (forces, 2x2 narratives, early-warning
  indicators) — use `scenario-planning` directly; this loop's forecasting route
  estimates probabilities, it does not build scenarios.
- The question is not on the board — file it first; the board is the only intake
  this loop reads.

## Step types (D/P labelling)

| # | Step | D/P | Oracle / gate |
| --- | --- | --- | --- |
| 1 | ORIENT — board + registry + lineage + curator reads | D | the kanban and experimentation servers |
| 2 | ROUTE — research-resolvable / experiment-requiring / forecasting | P:propose-verify | the PI's confirmation at the funding gate |
| 3 | GENERATE — recall-cited fanout | P:propose-verify; D:EU-G | the triage brief's grounding check + `lisp_eval` EU-G (provenance shape only) |
| 4 | FUNDING GATE — the PI chairs | human chair | the gate for steps 2-3; the board's `ready` state |
| 5 | FRAME (the handoff) — route each funded candidate to its owning lifecycle: scientific → `hypothesis-testing` (its pipeline runs hypothesis-framer → falsifiability → experimental-design), artifact → `self-improvement`, research-resolvable → the research-run path | P:propose-verify | the funded-kind confirmation at the funding gate; the delegated lifecycle's own gates (`falsifiability-admit`, the declare boundary) apply downstream — this loop never runs them |
| 6 | DECLARE + SEAL — the registry's contract path | D | schema validation, SHA-256 fingerprint, headroom |
| 7 | EXECUTE — the delegated lifecycle's bound protocol | P execution, D measurement | sealed rubric evaluators |
| 8 | MEASURE — `fitness_record` under the budget | D | the server's typed `BudgetExhausted` refusal |
| 9 | RESOLVE — verdict at the gemba walk | human chair, D record | the single selection surface |
| 10 | DEPOSIT + BACK-EDGE — study report | P report, D gates | `EUR-1` reconciliation + `EUR-2` Brier receipts; `grounding-verify` |

## Instructions

1. **ORIENT.** Read the Open Questions board (`kanban_task_list` with `view: "full"` — pull only
   `ready` cards; the description carries the provenance, so the compact default is not enough),
   the agenda queue (`population_query` over `proposed`
   experiments — read, never re-host), prior lineage (`lineage_read`) and curator
   memory (`curator_semantic_search` / `curator_federated_search`). Dedup: a
   question with a live experiment on the same
   subject is not funded twice. Move exactly one card to `in_progress` — one cycle
   per card at a time; the board columns are the concurrency lock.
2. **ROUTE.** Classify each funded question: research-resolvable (answerable by
   evidence, no experiment), experiment-requiring, or forecasting. Nothing routes
   to spend without the PI's confirmation at step 4. The classification is a
   proposal, not a verdict. A forecasting-routed question is a **typed stop**
   for this cycle: record a `routed` disposition on the card citing the
   `superforecasting` invocation, hand the question to that pipeline, and close
   the cycle's work when the forecast is declared — the forecast's Brier-scored
   resolution lands as a card comment when it resolves (the forecasting
   lifecycle owns the resolution; this loop never scores it).
3. **GENERATE.** Render `eureka-cycle/eureka-generate` with the copyable
   context below. Every candidate carries a unique, non-empty, stable
   `candidate_id` and `recombination_evidence` (`object|null`), and cites at
   least one prior artifact; when the question's lineage is empty, the source
   signals ride `prior_context` and the brief states the empty context
   explicitly (the citation requirement never silently drops all candidates).
   Include one recombination candidate over previously selected lineages with
   complete provenance: `changed_constraint`, `constraint_basis`
   (`hard|soft|hidden|unknown`), a non-empty `mechanism_mapping` whose entries
   have nonblank `source_concept`, `target_concept`, `relation` and
   `evidence_ref`, and `review_note`. These fields are provenance for PI
   review, not proof of structural fidelity or efficacy; a surface-only analogy
   remains marked for downstream discrimination. Explicit `null` marks a
   non-recombination candidate; a missing `recombination_evidence` key is a
   contract defect, not legacy null. Legacy candidates must first be normalized
   outside EU-G to carry their stable `candidate_id` and explicit
   `recombination_evidence:null`; EU-G does not invent IDs or normalize keys,
   and a missing `candidate_id` remains invalid. Run EU-G below before funding:
   `shape_pass` is only a shape result. Uncited candidates are dropped. When
   `prior_context` carries fossils, check whether any blocking assumption has
   changed since rejection ("What Changed?"); distinguish problem-first
   candidates from solution-first ones in `expected_value_sketch` and name which
   rival hypotheses or blocking assumptions each candidate discriminates so the
   PI funding gate can weigh discriminating power alongside demand and cost. Framing,
   design, execution and audit remain with their downstream owners (router-not-owner).

   `eureka-cycle/eureka-generate`:
   ```json
   {
     "question": "<the funded question verbatim>",
     "prior_context": ["<id + what it established, one entry per recalled artifact — carries the source signals when the lineage is empty>"],
     "personas": ["<persona names>"],
     "aperture": "<the cycle's aperture>",
     "n_candidates": <the candidate count>
   }
   ```

   **EU-G (candidate provenance shape; D):** `shape_pass` checks only candidate
   ID presence/uniqueness and recombination-evidence key presence/shape. Explicit
   null is valid non-recombination evidence; a missing key emits
   `missing_recombination_evidence_keys`. An empty object or array is supplied
   evidence, not null, and is invalid when incomplete. Every non-null evidence
   object must be complete, and at least one complete object is required. `assessment_scope`
   is constant: EU-G does not rate structural analogy, structural fidelity, or
   efficacy.

   form:
   ```lisp
   (begin
     (define exact-null (lambda (v) (and (is_null v) (not (eq v (list))))))
     (define text-of (lambda (row key) (if (and (listp row) (stringp (assoc key row))) (assoc key row) "")))
     (define nonblank (lambda (row key) (boundary-ok "" (text-of row key))))
     (define has-key (lambda (row key) (if (not (listp row)) false (if (is_null row) false (if (and (listp (car row)) (stringp (car (car row))) (string= (car (car row)) key)) true (has-key (cdr row) key))))))
     (define evidence-of (lambda (c) (if (listp c) (assoc "recombination_evidence" c) nil)))
     (define valid-entry (lambda (m) (and (listp m) (nonblank m "source_concept") (nonblank m "target_concept") (nonblank m "relation") (nonblank m "evidence_ref"))))
     (define entries-ok (lambda (ms) (if (is_null ms) t (and (valid-entry (car ms)) (entries-ok (cdr ms))))))
     (define mapping-ok (lambda (ms) (and (listp ms) (not (is_null ms)) (entries-ok ms))))
     (define complete-evidence (lambda (e) (and (listp e) (nonblank e "changed_constraint") (member (text-of e "constraint_basis") (list "hard" "soft" "hidden" "unknown")) (nonblank e "review_note") (mapping-ok (assoc "mechanism_mapping" e)))))
     (define complete-ids (lambda (cs) (if (is_null cs) (list) (if (complete-evidence (evidence-of (car cs))) (cons (text-of (car cs) "candidate_id") (complete-ids (cdr cs))) (complete-ids (cdr cs))))))
     (define invalid-evidence (lambda (cs) (if (is_null cs) nil (if (and (not (exact-null (evidence-of (car cs)))) (not (complete-evidence (evidence-of (car cs))))) t (invalid-evidence (cdr cs))))))
     (define missing-evidence (lambda (cs) (if (is_null cs) nil (if (and (listp (car cs)) (not (has-key (car cs) "recombination_evidence"))) t (missing-evidence (cdr cs))))))
     (define missing-ids (lambda (cs) (if (is_null cs) 0 (+ (if (nonblank (car cs) "candidate_id") 0 1) (missing-ids (cdr cs))))))
     (define duplicate-ids (lambda (cs seen) (if (is_null cs) nil (let ((id (text-of (car cs) "candidate_id"))) (if (string= id "") (duplicate-ids (cdr cs) seen) (if (member id seen) t (duplicate-ids (cdr cs) (cons id seen))))))))
     (define objects-ok (lambda (cs) (if (is_null cs) t (and (listp (car cs)) (objects-ok (cdr cs))))))
     (define result (lambda (cs) (let ((ids (complete-ids cs)) (bad-evidence (invalid-evidence cs)) (missing-keys (missing-evidence cs)) (missing (missing-ids cs)) (dupe (duplicate-ids cs (list)))) (let ((problems (append (if (objects-ok cs) (list) (list "invalid_candidates")) (if (= missing 0) (list) (list "missing_candidate_ids")) (if missing-keys (list "missing_recombination_evidence_keys") (list)) (if dupe (list "duplicate_candidate_ids") (list)) (if bad-evidence (list "invalid_recombination_evidence") (list)) (if (is_null ids) (list "missing_complete_recombination_evidence") (list))))) (list (list "shape_pass" (is_null problems)) (list "problems" problems) (list "complete_recombination_candidates" ids) (list "assessment_scope" "provenance_shape_only_not_structural_fidelity_or_efficacy"))))))
     (if (listp candidates)
         (result candidates)
         (list (list "shape_pass" (not t)) (list "problems" (list "invalid_candidates")) (list "complete_recombination_candidates" (list)) (list "assessment_scope" "provenance_shape_only_not_structural_fidelity_or_efficacy"))))
   ```
   - env: `{ "candidates": <the generated candidate objects> }`

   ```lisp-receipts
   {"gate":"EU-G","case":"complete-recombination-and-null-candidate","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":null},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"Require a mechanism citation","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"constraint rotation","target_concept":"mechanism mapping","relation":"documents","evidence_ref":"lineage-2"}],"review_note":"PI must discriminate the mechanism downstream."}},{"candidate_id":"c3","recombination_evidence":{"changed_constraint":"Soften the citation rule","constraint_basis":"soft","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r3"}],"review_note":"Review soft constraint."}},{"candidate_id":"c4","recombination_evidence":{"changed_constraint":"Expose a hidden assumption","constraint_basis":"hidden","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r4"}],"review_note":"Review hidden constraint."}},{"candidate_id":"c5","recombination_evidence":{"changed_constraint":"Unknown basis","constraint_basis":"unknown","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r5"}],"review_note":"Review unknown basis."}}]},"expected":{"shape_pass":true,"problems":[],"complete_recombination_candidates":["c2","c3","c4","c5"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"missing-recombination-evidence-key","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2"}]},"expected":{"shape_pass":false,"problems":["missing_recombination_evidence_keys"],"complete_recombination_candidates":["c1"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"duplicate-candidate-ids","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c1","recombination_evidence":null}]},"expected":{"shape_pass":false,"problems":["duplicate_candidate_ids"],"complete_recombination_candidates":["c1"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"missing-candidate-id","env":{"candidates":[{"candidate_id":"","recombination_evidence":null},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["missing_candidate_ids"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"no-complete-recombination","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":null},{"candidate_id":"c2","recombination_evidence":null}]},"expected":{"shape_pass":false,"problems":["missing_complete_recombination_evidence"],"complete_recombination_candidates":[],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"open-constraint-basis","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"medium","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"empty-mechanism-mapping","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"incomplete-mapping-entry","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":""}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"blank-mapping-fields","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"","target_concept":"","relation":"","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"blank-changed-constraint","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"blank-review-note","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":""}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"surface-only-analogy-remains-shape-only","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":null},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"Use an analogy","constraint_basis":"unknown","mechanism_mapping":[{"source_concept":"alpha","target_concept":"beta","relation":"sounds similar","evidence_ref":"persona-prose"}],"review_note":"Surface-only analogy; downstream falsifiability must discriminate it."}}]},"expected":{"shape_pass":true,"problems":[],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"whitespace-only-fields","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"   ","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"\t","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c2"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"empty-evidence-object","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":{}}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c1"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"empty-evidence-array","env":{"candidates":[{"candidate_id":"c1","recombination_evidence":{"changed_constraint":"x","constraint_basis":"hard","mechanism_mapping":[{"source_concept":"a","target_concept":"b","relation":"maps","evidence_ref":"r"}],"review_note":"review"}},{"candidate_id":"c2","recombination_evidence":[]}]},"expected":{"shape_pass":false,"problems":["invalid_recombination_evidence"],"complete_recombination_candidates":["c1"],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   {"gate":"EU-G","case":"non-list-candidates-refused","env":{"candidates":"bad"},"expected":{"shape_pass":false,"problems":["invalid_candidates"],"complete_recombination_candidates":[],"assessment_scope":"provenance_shape_only_not_structural_fidelity_or_efficacy"}}
   ```

4. **FUNDING GATE.** Render `eureka-cycle/eureka-triage-brief` with the copyable
   context below: candidates ranked, each with citations, expected-value sketch,
   and a structured `budget_ask` (`{unit, amount}`) **in the unit its lifecycle
   will enforce** (`max_runs` for experiments, `call_cap` for research runs).
   Before rendering, compute the per-unit totals with the budget-totals form
   below and pass them as `budget_totals`; the brief renders them verbatim and
   never sums them. The PI funds K. The funding gate funds board cards only —
   promoting an agenda-registry candidate is the explicit act of filing it on
   the board with provenance.

   Budget-totals form (D):
   ```lisp
   (begin
     (define rows candidates)
     (define ask-of (lambda (c) (if (listp c) (assoc "budget_ask" c) nil)))
     (define valid-ask (lambda (c) (let ((b (ask-of c))) (and (listp b) (stringp (assoc "unit" b)) (member (assoc "unit" b) (list "max_runs" "call_cap")) (numberp (assoc "amount" b)) (>= (assoc "amount" b) 0)))))
     (define all-valid (lambda (cs) (if (is_null cs) t (and (valid-ask (car cs)) (all-valid (cdr cs))))))
     (define amount-for (lambda (c u) (let ((b (ask-of c))) (if (and (listp b) (stringp (assoc "unit" b)) (string= (assoc "unit" b) u) (numberp (assoc "amount" b))) (assoc "amount" b) 0))))
     (define total-for (lambda (cs u) (if (is_null cs) 0 (+ (amount-for (car cs) u) (total-for (cdr cs) u)))))
     (if (and (listp candidates) (all-valid rows))
         (list (list "max_runs" (total-for rows "max_runs"))
               (list "call_cap" (total-for rows "call_cap")))
         "invalid_budget_ask"))
   ```
   - env: `{ "candidates": <the ranked candidates, each with a structured budget_ask> }`
   - receipts:
     ```lisp-receipts
     {"gate":"budget-totals","case":"mixed-units","env":{"candidates":[{"budget_ask":{"unit":"max_runs","amount":10}},{"budget_ask":{"unit":"max_runs","amount":5}},{"budget_ask":{"unit":"call_cap","amount":3}}]},"expected":{"max_runs":15,"call_cap":3}}
     {"gate":"budget-totals","case":"empty","env":{"candidates":[]},"expected":{"max_runs":0,"call_cap":0}}
     {"gate":"budget-totals","case":"string-ask-refused","env":{"candidates":[{"budget_ask":"max_runs: 10"}]},"expected":"invalid_budget_ask"}
     {"gate":"budget-totals","case":"missing-ask-refused","env":{"candidates":[{"hypothesis":"h1"}]},"expected":"invalid_budget_ask"}
     {"gate":"budget-totals","case":"non-object-candidate-refused","env":{"candidates":["bad"]},"expected":"invalid_budget_ask"}
     ```

   `eureka-cycle/eureka-triage-brief`:
   ```json
   {
     "question": "<the funded question verbatim>",
     "candidates": [{"candidate_id": "c1", "hypothesis": "...", "citations": ["..."], "expected_value_sketch": "...", "budget_ask": {"unit": "max_runs", "amount": 0}, "resolution_path_guess": "...", "recombination_evidence": {"changed_constraint": "...", "constraint_basis": "hard", "mechanism_mapping": [{"source_concept": "...", "target_concept": "...", "relation": "...", "evidence_ref": "..."}], "review_note": "..."}}],
     "budget_totals": {"max_runs": 0, "call_cap": 0},
     "empty_context_note": "<stated when the lineage is empty, else null>"
   }
   ```
5. **FRAME.** For each funded scientific candidate, hand off to the
   `hypothesis-testing` pipeline (hypothesis-framer → falsifiability →
   experimental-design); artifact candidates go to `self-improvement`;
   research-resolvable questions go to the research server path
   (`begin_research_run` → run-scoped `web_search`/`web_extract` →
   `evaluate_evidence` → `annotate_research_run` → `finish_research_run`). Accept
   `hypothesis-testing`'s registry-compatibility classification as binding: a
   non-compatible candidate resolves through its typed stop.
6. **DECLARE + SEAL.** `experiment_propose` (pre-registered prediction with
   confidence, rubrics, `budget.max_runs`), then `variant_register` (baseline),
   then the baseline's **pre-seal measurement** via `fitness_record` with
   `seal_id: null` (the sanctioned path — the seal refuses a baseline with no
   recorded fitness), then `experiment_seal`. For single-arm designs supply the
   `scientific_headroom` rationale, never a fabricated pass rate. A candidate
   refused at any gate (falsifiability-admit, no-headroom, incompatibility)
   returns to the card as a cheap fossil — "refused at gate X, reason Y" — and
   the cycle continues with the survivors.
7. **EXECUTE.** The delegated lifecycle runs the bound protocol. Delegated
   worktree execution is one executor among several (data pullers, `lean_check`,
   job execution, research runs); the lifecycle binds the executor per its DesignSpec.
8. **MEASURE.** `fitness_record` under the server-enforced budget; a typed
   `BudgetExhausted` refusal is surfaced to the PI, never retried silently.
9. **RESOLVE.** `final_evaluation_record` on the selection set; the verdict lands
   at the gemba walk (the human chair — the single selection surface;
   adoption is never recorded from this loop or the board's `Done` column).
   `selection_record` is the record path.
10. **DEPOSIT + BACK-EDGE.** Compute the cycle's deterministic receipts through
    `lisp_eval` first — the engine owns the counts and the arithmetic; the
    report renders around them and never re-types them.

    **`EUR-1` (reconciliation receipt)** — run over the PI's recorded funding
    decision (the card comment from step 4, as `[{candidate_id}]`), the
    rendered report's `candidate_sections` (each carrying its `candidate_id`
    and `experiment_id`) and a fresh **unfiltered** `population_query`
    readback taken at DEPOSIT — not ORIENT's `proposed`-only agenda queue, so a
    cited experiment that has advanced to `running`/`resolved` is present —
    before posting:
    form: `(begin (define text-of (lambda (row key) (if (stringp (assoc key row)) (assoc key row) ""))) (define rows (lambda (v) (if (listp v) v (list)))) (define funded-ids (lambda (cs) (if (is_null cs) (list) (cons (text-of (car cs) "candidate_id") (funded-ids (cdr cs)))))) (define section-ids (lambda (ss) (if (is_null ss) (list) (cons (text-of (car ss) "candidate_id") (section-ids (cdr ss)))))) (define experiment-ids (lambda (ss) (if (is_null ss) (list) (let ((e (text-of (car ss) "experiment_id"))) (if (> (length e) 0) (cons e (experiment-ids (cdr ss))) (experiment-ids (cdr ss))))))) (define known (lambda (es) (if (is_null es) (list) (cons (text-of (car es) "id") (known (cdr es)))))) (define not-in (lambda (xs ys) (if (is_null xs) (list) (if (member (car xs) ys) (not-in (cdr xs) ys) (cons (car xs) (not-in (cdr xs) ys)))))) (define has-confidence (lambda (e) (let ((p (assoc "prediction" e))) (and (listp p) (numberp (assoc "confidence" p)))))) (define unconfident (lambda (es ids) (if (is_null es) (list) (if (and (member (text-of (car es) "id") ids) (not (has-confidence (car es)))) (cons (text-of (car es) "id") (unconfident (cdr es) ids)) (unconfident (cdr es) ids))))) (define funded (funded-ids (rows funded_candidates))) (define sections (section-ids (rows candidate_sections))) (define cited (experiment-ids (rows candidate_sections))) (define population (rows (assoc "experiments" readback))) (define resolvable (known population)) (define problems (append (if (is_null funded) (list "no_funded_candidates") (list)) (if (is_null (not-in funded sections)) (list) (list "funded_without_section")) (if (is_null (not-in sections funded)) (list) (list "section_without_funding")) (if (is_null (not-in cited resolvable)) (list) (list "experiment_ids_unresolved")) (if (is_null (unconfident population cited)) (list) (list "confidence_not_recorded")))) (list (list "verdict" (if (is_null problems) "reconciled" "unreconciled")) (list "problems" problems) (list "funded" (length funded)) (list "sections" (length sections)) (list "funded_without_section" (not-in funded sections)) (list "section_without_funding" (not-in sections funded)) (list "unresolved_experiment_ids" (not-in cited resolvable)) (list "confidence_not_recorded" (unconfident population cited))))`
    env: `{ "funded_candidates": <the funded list from the step-4 card comment>, "candidate_sections": <the report render's candidate_sections>, "readback": <a fresh unfiltered population_query response taken at DEPOSIT, unchanged> }`
    receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
      ```lisp-receipts
      {"gate":"EUR-1","case":"reconciled","env":{"funded_candidates":[{"candidate_id":"c1"},{"candidate_id":"c2"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-a"},{"candidate_id":"c2","experiment_id":"exp-b"}],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"reconciled","problems":[],"funded":2,"sections":2,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"funded-without-section","env":{"funded_candidates":[{"candidate_id":"c1"},{"candidate_id":"c2"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-a"}],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"unreconciled","problems":["funded_without_section"],"funded":2,"sections":1,"funded_without_section":["c2"],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"section-without-funding","env":{"funded_candidates":[{"candidate_id":"c1"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-a"},{"candidate_id":"c2","experiment_id":"exp-b"}],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"unreconciled","problems":["section_without_funding"],"funded":1,"sections":2,"funded_without_section":[],"section_without_funding":["c2"],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"experiment-ids-unresolved","env":{"funded_candidates":[{"candidate_id":"c1"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-z"}],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"unreconciled","problems":["experiment_ids_unresolved"],"funded":1,"sections":1,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":["exp-z"],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"confidence-not-recorded","env":{"funded_candidates":[{"candidate_id":"c1"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-a"}],"readback":{"experiments":[{"id":"exp-a","prediction":{"claim":"c"}}]}},"expected":{"verdict":"unreconciled","problems":["confidence_not_recorded"],"funded":1,"sections":1,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":["exp-a"]}}
      {"gate":"EUR-1","case":"research-run-resolution","env":{"funded_candidates":[{"candidate_id":"c1"}],"candidate_sections":[{"candidate_id":"c1"}],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"reconciled","problems":[],"funded":1,"sections":1,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"no-funded-candidates","env":{"funded_candidates":[],"candidate_sections":[],"readback":{"count":2,"experiments":[{"id":"exp-a","prediction":{"claim":"c","confidence":0.7}},{"id":"exp-b","prediction":{"claim":"d","confidence":0.4}}]}},"expected":{"verdict":"unreconciled","problems":["no_funded_candidates"],"funded":0,"sections":0,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      {"gate":"EUR-1","case":"non-proposed-status-readback","env":{"funded_candidates":[{"candidate_id":"c1"}],"candidate_sections":[{"candidate_id":"c1","experiment_id":"exp-a"}],"readback":{"count":1,"experiments":[{"id":"exp-a","status":"running","prediction":{"claim":"c","confidence":0.7}}]}},"expected":{"verdict":"reconciled","problems":[],"funded":1,"sections":1,"funded_without_section":[],"section_without_funding":[],"unresolved_experiment_ids":[],"confidence_not_recorded":[]}}
      ```
    `reconciled`, or `unreconciled` with `problems` and the ids behind each:
    `funded_without_section`, `section_without_funding`,
    `experiment_ids_unresolved` (a section's experiment id absent from the
    readback), `confidence_not_recorded` (a cited experiment whose stored
    `prediction.confidence` is not a number — the seal records it, so its
    absence means the declaration was not sealed as stated), `no_funded_candidates`.
    The study report's reconciliation field states the EUR-1 result verbatim.

    **`EUR-2` (prediction Brier)** — over the cycle's resolved claims, each
    `{claim, confidence, outcome}` with `outcome` true (held), false
    (refuted) or null (open):
    form: `(begin (define sq (lambda (x) (* x x))) (define rows (if (listp predictions) predictions (list))) (define one (lambda (p) (let ((pr (assoc "confidence" p)) (o (assoc "outcome" p))) (if (and (numberp pr) (>= pr 0) (<= pr 1) (or (eq o t) (eq o (not t)))) (sq (- pr (if (eq o t) 1 0))) nil)))) (define scores (lambda (ps) (if (is_null ps) (list) (cons (one (car ps)) (scores (cdr ps)))))) (define numeric (lambda (xs) (if (is_null xs) (list) (if (numberp (car xs)) (cons (car xs) (numeric (cdr xs))) (numeric (cdr xs)))))) (define sum (lambda (xs) (if (is_null xs) 0 (+ (car xs) (sum (cdr xs)))))) (define briers (scores rows)) (define scored (numeric briers)) (list (list "per_prediction" briers) (list "scored" (length scored)) (list "unscored" (- (length briers) (length scored))) (list "cycle_mean_brier" (if (is_null scored) nil (/ (sum scored) (length scored))))))`
    env: `{ "predictions": <the cycle's prediction records, confidence from the sealed declaration, outcome from the selection record> }`
    receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):
      ```lisp-receipts
      {"gate":"EUR-2","case":"mixed","env":{"predictions":[{"claim":"a","confidence":0.7,"outcome":true},{"claim":"b","confidence":0.4,"outcome":false},{"claim":"c","confidence":0.9,"outcome":null}]},"expected":{"per_prediction":[0.09000000000000002,0.16000000000000003,null],"scored":2,"unscored":1,"cycle_mean_brier":0.12500000000000003}}
      {"gate":"EUR-2","case":"confidence-out-of-range","env":{"predictions":[{"confidence":1.2,"outcome":true}]},"expected":{"per_prediction":[null],"scored":0,"unscored":1,"cycle_mean_brier":null}}
      {"gate":"EUR-2","case":"textual-confidence","env":{"predictions":[{"confidence":"0.7","outcome":true}]},"expected":{"per_prediction":[null],"scored":0,"unscored":1,"cycle_mean_brier":null}}
      {"gate":"EUR-2","case":"none-scored","env":{"predictions":[]},"expected":{"per_prediction":[],"scored":0,"unscored":0,"cycle_mean_brier":null}}
      {"gate":"EUR-2","case":"extremes","env":{"predictions":[{"confidence":1.0,"outcome":true},{"confidence":1.0,"outcome":false}]},"expected":{"per_prediction":[0.0,1.0],"scored":2,"unscored":0,"cycle_mean_brier":0.5}}
      ```
    Returns `per_prediction` (a Brier per record, null for an open or
    malformed one), `scored`, `unscored` and `cycle_mean_brier` (null when
    nothing is scored). The report's `brier_readback` is caller-attached from
    this output as returned; the mean is never recomputed by hand and the model
    is not asked to re-emit the field.

    Render `eureka-cycle/eureka-study-report` with the copyable context below:
    per-candidate sections reference the delegated lifecycle's own report output,
    plus the cross-candidate outcomes table, the EUR-1 reconciliation result, the
    EUR-2 Brier readback, and evaluator-hardening candidates (filed on the `Gemba walk` board via
    `kanban_task_create` or escalated via `curator_directive` `escalate_domain`
    when gaming was detected — as the search strengthens, the evaluator must
    strengthen too). Lessons from the cycle land in memory through the memory
    architecture's automatic thread distillation — this loop proposes no memory
    candidates and never calls a memory tool (corrected 2026-10-24: the earlier
    candidate-approval design misread the D5 bar, which forbids automated
    memory_insert paths in loops, not natural thread capture). Post the report
    on the question's board card; spawn or file follow-up questions. Empty
    generation files a finding on the card and ends the cycle — no silent retry
    loop.

    `eureka-cycle/eureka-study-report`:
    ```json
    {
      "question": "<the funded question verbatim>",
      "cycle": {"candidates": ["<id, resolution path, registry/experiment id, verdict, prediction (claim + confidence), outcome>"], "question_id": "<the board card id>", "routing": "<the routing summary>"},
      "brier_readback": {"predictions": ["<the EUR-2 env records, with each per_prediction value beside its record>"], "cycle_mean_brier": "<EUR-2's cycle_mean_brier as returned>"},
      "evaluator_hardening": [],
      "reconciliation": {"verdict": "<reconciled | unreconciled>", "problems": [], "funded_without_section": [], "section_without_funding": [], "unresolved_experiment_ids": [], "confidence_not_recorded": []}
    }
    ```

    After the render, attach the same `brier_readback` object to the report
    directly from EUR-2's output; the template renders it with `tojson` and
    the model's returned JSON must not re-emit it.

    **DEPOSIT bound (one re-entry).** EUR-1, EUR-2 and the grounding audit
    must pass before the cycle is complete. If EUR-1 is `unreconciled` or the
    grounding audit fails, re-enter DEPOSIT at most once to correct the named
    defect — refresh the unfiltered readback, repair `candidate_sections`, or
    re-run the audit — and record `deposit_attempts` on the card (1 for the
    first pass, 2 for the re-entry). A second failure stops the cycle with a
    typed terminal on the card:

    ```json
    {
      "terminal": "blocked | partial",
      "failed_gate": "EUR-1 | grounding-verify",
      "attempts": 2,
      "problems": ["<the named unresolved defects>"]
    }
    ```

    `blocked` means no complete report can be posted (structural
    reconciliation failure). `partial` means some candidate outcomes are
    usable; record them with `verification_scope_limitations` and the typed
    terminal, never as complete. There is no third attempt and no silent
    retry.


Card conventions: title = the question; description = provenance (filed-by,
signal source, context links) — the description is the readback-verifiable
provenance carrier (`kanban_task_list` needs `view: "full"` to surface it; the
compact default omits descriptions; the full view also surfaces `labels`, but
labels stay advisory). One row-mutating kanban call per task per tool batch,
and a
`kanban_task_comment` only in a batch carrying no other mutation for that task.
Every step's durable state lands in the board or the registry: an interrupted
cycle resumes at ORIENT or the card returns to `ready`; an experiment abandoned
mid-flight belongs to the regulation loop's stale-experiment sensor.

## Registry Templates

| Template | Purpose |
|----------|---------|
| `eureka-generate.j2` | Recall-cited candidate fanout across personas, with the recombination line |
| `eureka-triage-brief.j2` | The PI's funding brief: ranked candidates, citations, budget asks in enforced units |
| `eureka-study-report.j2` | The cycle-aggregation envelope over the delegated lifecycles' own reports, with Brier readback |

## Regression case

The T0 rehearsal (2026-10-23, live, one pass): board `8a62f1e1` created; card
EUREKA-0 (`5f4c5ff5`) filed with provenance and walked backlog → ready →
in_progress → review → done; paired experiment `exp_6e55581d74964701837dddad62f7bbb8`
declared with prediction (confidence 0.9), baseline variant
`var_30632f415c32492db9c242e0bab5df6d`, pre-seal fitness `fit_d9010287412a4f41aeefa3eb387b9792`
(4/4 branch receipts true via `lisp_eval` string-contains, needle first), seal
`seal_2debfa6efdce459babbe536912f2dd6e` (fingerprint `cdc4f09d…`), resolution
`sel_ac7505f3bf0d4f6e9e9e89341d383509` — `corroborated`. Two seam findings the
rehearsal forced into this text: (1) the seal ordering — the baseline's pre-seal
`fitness_record` (`seal_id: null`) must precede `experiment_seal` (the server's
typed `failed_precondition` taught the order); (2) at the time, `kanban_task_list`
did not surface card labels — the description was the provenance carrier (the
full view now carries `labels`; they remain advisory).

`bash kask/scripts/check-skill-lisp-forms.sh` evaluates the authored `EU-G`,
`EUR-1`, `EUR-2`, and budget-totals forms (their `lisp-receipts` blocks beside the
forms): `EUR-1` over two funded candidates
with two sections resolving to two sealed experiments (reconciled), a
funded candidate with no section, a section citing an experiment absent
from the readback, a cited experiment with no recorded confidence, a
section with no experiment id (allowed — a research-run resolution), and
no funded candidates; `EUR-2` over held 0.7, refuted 0.4 and an open claim
(0.09, 0.16, null; mean 0.125 over the two scored), a confidence above 1
(unscored) and no predictions (null mean); budget-totals over mixed units,
empty candidates, and string/missing asks (`invalid_budget_ask`). `EU-G` covers
complete evidence beside a null non-recombination candidate, a missing
recombination-evidence key beside complete evidence, all four closed
`constraint_basis` values, duplicate and missing candidate IDs, no complete
recombination, an open basis, empty and incomplete mappings, blank required
strings, a surface-only analogy (shape only, never structural validity), and
non-list input.

## Constraints

- **Router-not-owner (Prohibition):** this skill owns no lifecycle; drifting into
  framing, designing, executing or auditing experiments directly is the
  co-scientist failure mode and grounds for retirement.
- **Single selection surface (Prohibition, Q4=A):** adoption verdicts happen only
  at the gemba walk; the board's `Done` means the question is answered,
  never that a variant was adopted.
- **No memory-candidate machinery (Prohibition, corrected 2026-10-24):** lesson
  capture is automatic — the memory architecture's thread distillation parses
  threads into durable lessons on its own; this loop proposes no memory
  candidates and never calls a memory tool. The D5 bar (2026-10-15) forbids
  automated `memory_insert` paths in loops — it never gated natural thread
  capture; the candidate-approval design misread it and was removed.
- **Proposes, never commits:** no git commits, no file mutations outside the
  board card and the report.
- **No per-cycle doc files:** the board card plus the registry are the record; a
  finding worth durable publication goes through `doc-update`.
- **One row-mutating kanban call per task per batch; comments alone.**
- **Budget honesty:** every budget ask names its enforced unit; every typed
  refusal is surfaced, never retried silently.
