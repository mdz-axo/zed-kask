---
name: experimental-design
description: "Design discriminating hypothesis tests before scientific spend: preserve provenance, compare candidate designs through evidence and limitations, specify analysis and stopping, bind a real executor, and produce versioned DesignSpec and FindingsSpec artifacts without machine admission."
audience: user
---

# Experimental Design

Experimental design is the deep module between `falsifiability` and measurement. It determines exactly which observations would distinguish the live hypotheses and how to obtain them validly, efficiently, safely, and reproducibly. It does not frame the research question, invent rivals, execute measurements, operate the experiment registry, or resolve the human review.

## Ownership boundary

- `hypothesis-framer` owns the research question, H1/H0 and domain framing. PICO is an adapter for clinical questions, never a universal vocabulary.
- `falsifiability` owns admissibility, rival hypotheses, counterfactuals, falsifiers, and the test × hypothesis discrimination matrix.
- This skill owns candidate-design synthesis, measurement validity, identification, controls, allocation, information adequacy, preregistered analysis, stopping, executor binding, and the versioned `DesignSpec` / `FindingsSpec` artifacts.
- Domain harnesses, observation tools, or human-operated procedures execute measurements. Physical, biological, and human-subject procedures always stop at a human/operator boundary.
- `hypothesis-testing` owns the one end-to-end lifecycle and experimentation-registry adapter. This skill never calls `experiment_propose`, `variant_register`, `experiment_seal`, `fitness_record`, `final_evaluation_record`, or `selection_record`.
- `lean-prover` is optional and owns only exact finite or deterministic proof obligations; it cannot establish measurement validity or scientific intent.

## Reference models bound to the contract

| Authority | Operational binding |
|---|---|
| Platt, “Strong Inference,” DOI `10.1126/science.146.3642.347` | Rival-prediction traceability and discriminating observations. |
| NIST/SEMATECH Engineering Statistics Handbook, Process Improvement | Design-family selection, randomization/blocking/factorial structure, capable measurement systems, analysis and confirmation. |
| JCGM 100:2008, DOI `10.59161/JCGM100-2008E`, and VIM | Measurement model, calibration, metrological traceability and uncertainty. |
| Shadish–Cook–Campbell, *Experimental and Quasi-Experimental Designs for Generalized Causal Inference* (Houghton Mifflin, 2002; ISBN 0395615569) | Structural organizer for the four validity questions — statistical-conclusion, internal, construct, external/transport — mapped onto `DesignSpec` groups 4–7. **Partially verified** (research run `24d7fc791edc83f2`): only the publisher's bibliographic record and stated four-part structure were obtained; no accessible primary full text. Cite as an organizer, never quote, until the primary text is retrieved. |
| Wasserstein & Lazar, DOI `10.1080/00031305.2016.1154108`, and Greenland et al., DOI `10.1007/s10654-016-0149-3` | Outcome interpretation; a p-value is not effect size, truth probability or practical importance. |
| Lakens, Scheel & Isager, DOI `10.1177/2515245918770963` | Prespecified equivalence bounds and TOST-style bounded claims. |
| Lakens, DOI `10.1525/collabra.33267` | Sample-size justification by the inferential goal, not a universal power ritual. |
| Wald, DOI `10.1214/aoms/1177731118`, plus applicable anytime-valid guidance | Sequential designs require a prespecified stopping/error-control basis; naive repeated peeking is invalid. |
| Nosek et al., DOI `10.1073/pnas.1708274114` | Preregistration freezes confirmatory hypotheses, outcomes, analysis and stopping before confirmatory data inspection. |
| Munafò et al., DOI `10.1038/s41562-016-0021`, and NIH rigor guidance | Blinding, randomization, replication, transparency and reproducibility package. |
| NASA Glenn, “1901 Wind Tunnel Tests,” and Smithsonian Wright history | Measurement validity and transportability can fail while the focal hypothesis remains exposed: the Smeaton coefficient was revised; Lilienthal’s coefficients were valid for his geometry but did not transport to the Wrights’ different aspect ratio. |
| Mayo, *Statistical Inference as Severe Testing* (2018) | Optional severity check: a hypothesis is corroborated only when it passed a test that probably would not have passed so well were it false. Never an automatic verdict. |
| Lakatos, *The Methodology of Scientific Research Programmes* (1978) | The auxiliary-assumption ledger records progressive versus ad-hoc revisions as lineage context. It never protects a focal claim automatically. |
| Capabilities researcher corpus (`corpus:researcher:`) | Retrieve cross-domain reminders with source provenance: Henrich on transport to real life, Lidwell on artificial context and expectation effects, Miller & Page on alternative hypotheses, confounds and reproducibility. These inform design questions, not machine admission. Its same-named former skill is retired; query the corpus rather than activating it. |

Ontology anchors: resolve `experimental design`, `hypothesis testing`, `measurement uncertainty`, `randomized experiment`, `equivalence testing`, and `preregistration` through `onto_anchor` and cite only actual derived or published matches. `resolution: null` is a coverage limitation: proceed without an ontology tag and never invent a private definition or substitute category.

## When to Use

- A real hypothesis has passed framing/admissibility and needs a valid, discriminating study before scientific spend.
- Rival mechanisms predict potentially different observations, but measurement, identification, precision, controls or stopping remain undecided.
- An existing protocol needs review for construct validity, confounding, transportability, information adequacy or executor fit.
- A completed experiment needs a design-bound `FindingsSpec` and non-binary scientific outcome.

## When NOT to Use

- Generating the research question or H1/H0 — use `hypothesis-framer`.
- Generating rivals, counterfactuals or the discrimination matrix — use `falsifiability`.
- Running the complete lifecycle or writing the experiment registry — use `hypothesis-testing`.
- Executing physical, biological or human-subject procedures — bind a qualified human/operator executor.
- Forecasting without an intervention or measurement design — use `superforecasting`.

## Initial and target condition

- **Initial condition:** the outputs owned by `hypothesis-framer` and `falsifiability`, plus source provenance, unresolved assumptions, constraints, and executor inventory. No confirmatory observation may have been inspected for the design being authored.
- **Target condition:** a selected, versioned `DesignSpec` with an evidence-based rationale, strongest rejected alternative and disclosed limitations; or an explanation of what prevents a defensible design and who can supply the missing evidence. After execution, produce a `FindingsSpec` linked to the sealed design and real report references. Model-supplied assessments do not authorize execution or establish scientific validity.

## Step types (D/P labelling)

| Step | Type | Oracle / critique |
|---|---|---|
| Contract normalization, candidate generation and auxiliary-failure predictions | P | Source record, operator, domain expert, and the inherited discrimination matrix. |
| Load-bearing-field ownership check | D over P-classified missing fields | `lisp_eval` ED-0. |
| Candidate-set cardinality | D over generated drafts | `lisp_eval` ED-C. |
| Allocation-evidence shape | D over the declared JSON object | `jq` JSON types, then `lisp_eval` ED-UNIT; shape and conditional provenance only, never statistical adequacy. |
| Complexity evidence shape | D over the optional draft claim or supplied selection comparison and candidate ids | `lisp_eval` ED-CX; shape only, never equal-budget proof or efficacy. |
| Design assessment and comparison | P | Cited evidence, measurement/identification arguments, domain expertise and the user's functional constraints; no boolean admission test. |
| Formal finite invariants | D when used | `lean_check` with axiom audit; no `sorry`. |
| Findings consistency and label mapping | D over P-classified inputs | ED-2I checks stated consistency/report presence; ED-2 maps those classifications to a label, not scientific truth or clearance. |
| Grounding and omissions audit | P + D | Decoupled `grounding-verify`, mechanical citation checks, operator review. |

## Canonical contracts

### `HypothesisSpec` — `hypothesis-spec-v1`

A normalized, provenance-carrying object with:

- `spec_version`, `spec_id`, `predecessor_spec_id`, `revision_reason`;
- `research_question`, `domain`;
- `hypotheses`: H1, H0 and relevant rivals with `id`, `statement`, `prediction`, `falsifier` and `provenance`; unresolved threats stay disclosed rather than being labeled tested;
- `unit_population_or_system`, `intervention_or_exposure`, `comparator`;
- `estimand`, `observable_outcomes`, `practical_effect_or_equivalence_margin` when applicable;
- `constraints`: ethical, safety, resource and feasibility;
- `falsifiability_inputs`: admitted target, counterfactuals and discrimination matrix by reference, never regenerated here;
- `source_provenance`, `unresolved_assumptions`.

Missing ownership is strict: question/H1/H0/unit/intervention/comparator/estimand/outcomes/margin → return to `hypothesis-framer`; rivals/predictions/operational falsifiers/admission/counterfactuals/discrimination matrix → return to `falsifiability`; provenance/constraints/assumptions → block for the operator or source retrieval. Never fabricate a load-bearing value.

Preserve the owning `falsifiability` skill's unresolved threats and missing tests. A scoped control does not resolve its broader parent threat.

### `DesignSpec` — `design-spec-v1`

The canonical product contains:

1. identity, version and `hypothesis_spec_id`;
2. traceability from every hypothesis to distinct predicted observations;
3. selected design family and rationale;
4. units, sampling frame, factors, treatments, comparator, assignment, randomization, blocking, matching, blinding and counterbalancing, with justified omissions, consolidated in one `allocation_evidence` object: `{assignment_unit: string, observation_units: string[], independent_replicate_unit: string, unit_relationship: same|nested|crossed|other, randomization_status: randomized|not_randomized|unknown, nesting_analysis: string|null, allocation_schedule: {reference: string|null, seed: integer|null, run_order: string|null}, limitations: string[]}`. `nested`/`crossed`/`other` require nonblank `nesting_analysis`; `randomized` requires schedule `reference`, integer `seed` and `run_order`; `not_randomized` requires a nonblank limitation justifying the omission; `unknown` requires a nonblank limitation and is not readiness;
5. measurement model: construct→observable mapping, instruments, calibration, metrological traceability/uncertainty, scope/transportability, positive/negative/orthogonal controls, auxiliary-assumption ledger, and—when validity is uncertain—a bounded calibration sub-experiment with its trigger, acceptance criterion, budget and failure disposition;
6. identification: identifying contrast, causal model where applicable, assumptions and non-identifiable remainder;
7. information/precision justification: power/MDE, confidence-width target, equivalence margin, simulation, sensitivity analysis, or another sourced method appropriate to the design;
8. preregistered analysis: model/statistic, exclusions, missing data, multiplicity, robustness/sensitivity, thresholds, confirmatory/exploratory boundary, including the analysis/nesting match declared by `allocation_evidence.nesting_analysis` when required;
9. stopping/adaptation rule, interim schedule, error-control basis and positive `max_runs`;
10. executor binding: exact harness/tool/human procedure, input/output contracts, report schema/provenance and typed failures (`executor_unavailable`, `protocol_deviation`, `measurement_failed`, `scientific_non_result`), including replay of `allocation_evidence.allocation_schedule` (`reference`, `seed`, `run_order`) for randomized designs and the justified omissions otherwise;
11. outcome rule, ethics/safety controls, limitations and reproducibility package;
12. candidate ledger including the selected design and strongest rejected alternative with rejection reason, each preserving its `allocation_evidence`. Every candidate-ledger entry, including the selected design and strongest rejected alternative, always carries `complexity_comparison` as an object (never omitted or null): `{applicable: boolean, reason: string, minimal_core_candidate_id: string|null, equal_budget_evidence: object|null, what_complexity_buys: string|null, limitations: string[]}`. No claim requires `applicable=false` with a nonblank `reason`; `applicable=true` requires a retained minimal-core candidate ID and nonblank compute/tuning/`what_complexity_buys`; `applicable=false` requires a nonblank `reason`.

### `FindingsSpec` — `findings-spec-v1`

Contains `design_spec_id`, seal/fingerprint when registered, real executor report references, observations, effect/uncertainty, deviations, missingness, validity limitations, auxiliary-failure localization, per-hypothesis conclusion, typed scientific outcome, exploratory findings, and reproduction/audit references. Evidence used to invent a refinement is exploratory; a refinement creates a new `HypothesisSpec` with lineage and requires a fresh sealed experiment or disjoint confirmatory set. When registered, keep the registry's stage-labelled report references (`baseline`, `admission`, `confirmation`, `held_out`) as distinct evidence classes; `declared_assumptions` remain unverified statements, not report references.

## Instructions

### 1. Normalize without stealing ownership

Normalize the actual upstream artifacts using `experimental-design/normalize-hypothesis`. Its seven output fields feed ED-0R and ED-0 directly; missing arrays are errors, not implicit empty lists. Rendering a prompt is not executing normalization.

```json
{
  "framing_artifact": {},
  "falsifiability_artifact": {},
  "source_provenance": [],
  "constraints": {},
  "unresolved_assumptions": []
}
```

Classify missing fields from actual retained text/provenance, not inherited completeness flags. Every owner-return reason cites the artifact/pointer and absent evidence. Keep an explicit unknown unknown; keep disclosed unresolved scientific assumptions without mistaking them for missing disclosure, and do not require an inapplicable margin. Current PI amendments supersede only the constraints they address; authorization is not scientific validity. Preserve scoped rival limitations and prospective matrix semantics, with no invented observations or scientific verdicts.

Before routing, reconcile the unchanged semantic output with ED-0R. Pass the entire seven-key object as the gate environment, without reconstructing partitions or adding status keys. This form checks nullability, unique missing fields, unique owner rows, owner coverage and partition coverage directly over those arrays (the JSON-shape and owner-agreement checks above remain separate):

```lisp
(begin (define unique-strings (lambda (xs seen) (if (= 0 (length xs)) true (if (member (car xs) seen) false (unique-strings (cdr xs) (cons (car xs) seen)))))) (define unique-owner-fields (lambda (rows seen) (if (= 0 (length rows)) true (let ((field (assoc "field" (car rows)))) (if (or (is_null field) (member field seen)) false (unique-owner-fields (cdr rows) (cons field seen))))))) (define fields-covered (lambda (xs fields) (if (= 0 (length xs)) true (and (member (car xs) fields) (fields-covered (cdr xs) fields))))) (define owners-covered (lambda (rows fields) (if (= 0 (length rows)) true (and (member (assoc "field" (car rows)) fields) (owners-covered (cdr rows) fields))))) (let ((partition_fields (append framer_missing (append falsifiability_missing (append provenance_missing constraints_missing))))) (and (unique-strings missing_fields (list)) (unique-strings partition_fields (list)) (unique-owner-fields owner_returns (list)) (fields-covered partition_fields missing_fields) (owners-covered owner_returns missing_fields) (= (length missing_fields) (length owner_returns)) (= (length missing_fields) (length partition_fields)) (if (= (length missing_fields) 0) (not (is_null hypothesis_spec)) (is_null hypothesis_spec)))))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate": "ED-0R", "case": "complete", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": true}
{"gate": "ED-0R", "case": "all-missing-owners-retained", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": true}
{"gate": "ED-0R", "case": "missing-fields-with-a-nonnull-spec", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "dropped-owner", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "duplicate-owner", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "question"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "unknown-owner-field", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "other"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "owner-without-a-field", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "duplicate-missing-field", "env": {"hypothesis_spec": null, "missing_fields": ["question", "question"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "overlapping-partitions", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": ["question"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "unknown-partition-field", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": ["other"], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "missing-partition-emptied", "env": {"hypothesis_spec": null, "missing_fields": ["question", "rivals"], "owner_returns": [{"field": "question"}, {"field": "rivals"}], "framer_missing": ["question"], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": false}
{"gate": "ED-0R", "case": "complete-fields-require-a-spec", "env": {"hypothesis_spec": null, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": false}
```

A false ED-0R result returns to normalization, at most twice; a third false result stops and reports the unreconciled fields and owners; no owner or missing field may disappear at the seam. Then run ED-0. The arrays are observations from the normalization result; do not reconstruct field completeness from memory.

```lisp
(cond ((> (length framer_missing) 0) "return_to_framer") ((> (length falsifiability_missing) 0) "return_to_falsifiability") ((> (length provenance_missing) 0) "blocked: provenance") ((> (length constraints_missing) 0) "blocked: constraints") ((is_null hypothesis_spec) "blocked: malformed_normalization") (t "ready"))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate": "ED-0", "case": "ready", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": "ready"}
{"gate": "ED-0", "case": "framing", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": ["question"], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": "return_to_framer"}
{"gate": "ED-0", "case": "falsifiability", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": ["rivals"], "provenance_missing": [], "constraints_missing": []}, "expected": "return_to_falsifiability"}
{"gate": "ED-0", "case": "provenance", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": ["source"], "constraints_missing": []}, "expected": "blocked: provenance"}
{"gate": "ED-0", "case": "constraints", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": ["ethics"]}, "expected": "blocked: constraints"}
{"gate": "ED-0", "case": "null-spec", "env": {"hypothesis_spec": null, "missing_fields": [], "owner_returns": [], "framer_missing": [], "falsifiability_missing": [], "provenance_missing": [], "constraints_missing": []}, "expected": "blocked: malformed_normalization"}
{"gate": "ED-0", "case": "framing-precedes-later-owners", "env": {"hypothesis_spec": {"spec_version": "hypothesis-spec-v1"}, "missing_fields": [], "owner_returns": [], "framer_missing": ["question"], "falsifiability_missing": ["rivals"], "provenance_missing": ["source"], "constraints_missing": ["ethics"]}, "expected": "return_to_framer"}
```

`ready` denotes normalization completeness, not scientific readiness. Keep bounded pilot/calibration objectives separate from powered confirmation of H1; design, measurement, precision and executor questions still require evidence. A return carries **all** missing field names to their owning skill or operator; the first status identifies the earliest pipeline owner, not permission to drop later owners.

### 2. Synthesize materially different designs

Render `experimental-design/synthesize-designs` to generate candidate drafts only:

```json
{
  "hypothesis_spec": {},
  "discrimination_matrix": {},
  "domain_evidence": [],
  "executor_inventory": [],
  "design_constraints": {}
}
```

Generate 2–5 materially different candidates when possible. If only one credible design exists, return the one candidate draft with a non-empty `only_credible_explanation` naming why the materially different alternatives cannot answer the question. ED-C checks the emitted drafts directly for unique, non-empty IDs and cardinality before any validity judgment:

```lisp
(begin (define unique-candidate-ids (lambda (drafts seen) (if (= 0 (length drafts)) true (let ((id (assoc "candidate_id" (car drafts)))) (if (or (is_null id) (string= "" id) (member id seen)) false (unique-candidate-ids (cdr drafts) (cons id seen))))))) (let ((candidate_count (length candidate_drafts))) (and (unique-candidate-ids candidate_drafts (list)) (cond ((and (>= candidate_count 2) (<= candidate_count 5)) true) ((and (= candidate_count 1) (not (is_null only_credible_explanation)) (not (string= "" only_credible_explanation))) true) (t false)))))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate": "ED-C", "case": "candidate-count-0", "env": {"candidate_drafts": [], "only_credible_explanation": null}, "expected": false}
{"gate": "ED-C", "case": "candidate-count-1", "env": {"candidate_drafts": [{"candidate_id": "c0"}], "only_credible_explanation": null}, "expected": false}
{"gate": "ED-C", "case": "candidate-count-2", "env": {"candidate_drafts": [{"candidate_id": "c0"}, {"candidate_id": "c1"}], "only_credible_explanation": null}, "expected": true}
{"gate": "ED-C", "case": "candidate-count-3", "env": {"candidate_drafts": [{"candidate_id": "c0"}, {"candidate_id": "c1"}, {"candidate_id": "c2"}], "only_credible_explanation": null}, "expected": true}
{"gate": "ED-C", "case": "candidate-count-4", "env": {"candidate_drafts": [{"candidate_id": "c0"}, {"candidate_id": "c1"}, {"candidate_id": "c2"}, {"candidate_id": "c3"}], "only_credible_explanation": null}, "expected": true}
{"gate": "ED-C", "case": "candidate-count-5", "env": {"candidate_drafts": [{"candidate_id": "c0"}, {"candidate_id": "c1"}, {"candidate_id": "c2"}, {"candidate_id": "c3"}, {"candidate_id": "c4"}], "only_credible_explanation": null}, "expected": true}
{"gate": "ED-C", "case": "candidate-count-6", "env": {"candidate_drafts": [{"candidate_id": "c0"}, {"candidate_id": "c1"}, {"candidate_id": "c2"}, {"candidate_id": "c3"}, {"candidate_id": "c4"}, {"candidate_id": "c5"}], "only_credible_explanation": null}, "expected": false}
{"gate": "ED-C", "case": "justified-sole-candidate", "env": {"candidate_drafts": [{"candidate_id": "a"}], "only_credible_explanation": "Other designs cannot identify this contrast"}, "expected": true}
{"gate": "ED-C", "case": "empty-sole-justification", "env": {"candidate_drafts": [{"candidate_id": "a"}], "only_credible_explanation": ""}, "expected": false}
{"gate": "ED-C", "case": "duplicate-ids", "env": {"candidate_drafts": [{"candidate_id": "a"}, {"candidate_id": "a"}], "only_credible_explanation": null}, "expected": false}
{"gate": "ED-C", "case": "empty-id", "env": {"candidate_drafts": [{"candidate_id": "a"}, {"candidate_id": ""}], "only_credible_explanation": null}, "expected": false}
{"gate": "ED-C", "case": "missing-id", "env": {"candidate_drafts": [{"candidate_id": "a"}, {}], "only_credible_explanation": null}, "expected": false}
```

A false ED-C result returns to synthesis, at most twice; it never proceeds by quietly dropping alternatives. A third false result stops and reports the candidate-set defect.

#### ED-UNIT allocation-evidence shape gate (I2)

Every candidate and each selected/rejected ledger entry carries one `allocation_evidence` object; do not split it into parallel prose. `nested`, `crossed` and `other` require nonblank `nesting_analysis`. `randomized` requires nonblank schedule `reference` and `run_order` plus an integer `seed`. `not_randomized` requires a nonblank limitation justifying the omission. `unknown` always requires a nonblank limitation and is not readiness. Required strings and limitation entries must not be empty or whitespace-only. A legacy draft missing `allocation_evidence` is refused and must be normalized from source evidence before ED-UNIT; do not emit an empty substitute. A legacy nonrandomized draft with proven units may be normalized to `not_randomized` with a nonblank justified limitation; otherwise, when the units are source-proven but the allocation status or justification is not, use `unknown` with a nonblank limitation and do not treat the draft as readiness. Never invent units; unproven units leave the draft refused. ED-UNIT checks only the object's shape and these conditionals: it does not judge statistical adequacy, whether subsamples are truly independent, or whether the analysis is correct. Required keys are read with `assoc!`, so a missing key is refused; explicit null follows each field's nullable contract, and empty objects/arrays are null-like in the evaluator. A null or empty allocation object returns false before any key lookup. The one-plate/three-subsample receipt pins the required nesting disclosure; a shape pass never counts subsamples as independent replicates by itself.

```lisp
(begin (define text (lambda (row key) (if (listp row) (let ((v (assoc! key row))) (if (stringp v) v "")) ""))) (define nonblank (lambda (row key) (boundary-ok "" (text row key)))) (define strings-ok (lambda (xs) (if (is_null xs) true (and (stringp (car xs)) (boundary-ok "" (car xs)) (strings-ok (cdr xs)))))) (define has-nonblank (lambda (xs) (if (is_null xs) false (if (and (stringp (car xs)) (boundary-ok "" (car xs))) true (has-nonblank (cdr xs)))))) (define nullable-text (lambda (row key) (let ((v (assoc! key row))) (or (is_null v) (and (stringp v) (boundary-ok "" v)))))) (define integer-or-null (lambda (v) (or (is_null v) (and (numberp v) (eq (- v v) 0))))) (define schedule-ok (lambda (s) (and (listp s) (not (is_null s)) (nullable-text s "reference") (integer-or-null (assoc! "seed" s)) (nullable-text s "run_order")))) (define schedule-complete (lambda (s) (and (nonblank s "reference") (numberp (assoc! "seed" s)) (eq (- (assoc! "seed" s) (assoc! "seed" s)) 0) (nonblank s "run_order")))) (let ((a allocation_evidence)) (if (or (is_null a) (not (listp a))) false (let ((relationship (text a "unit_relationship")) (status (text a "randomization_status")) (schedule (assoc! "allocation_schedule" a)) (limitations (assoc! "limitations" a)) (nesting (assoc! "nesting_analysis" a))) (and (nonblank a "assignment_unit") (listp (assoc! "observation_units" a)) (> (length (assoc! "observation_units" a)) 0) (strings-ok (assoc! "observation_units" a)) (nonblank a "independent_replicate_unit") (member relationship (list "same" "nested" "crossed" "other")) (member status (list "randomized" "not_randomized" "unknown")) (or (is_null nesting) (and (stringp nesting) (boundary-ok "" nesting))) (listp limitations) (strings-ok limitations) (schedule-ok schedule) (if (member relationship (list "nested" "crossed" "other")) (and (stringp nesting) (boundary-ok "" nesting)) true) (cond ((string= status "randomized") (schedule-complete schedule)) ((string= status "not_randomized") (has-nonblank limitations)) ((string= status "unknown") (has-nonblank limitations)) (t false)))))))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate":"ED-UNIT","case":"randomized-complete-same-units","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":true}
{"gate":"ED-UNIT","case":"randomized-missing-allocation-schedule","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A","well-B","well-C"],"independent_replicate_unit":"well","unit_relationship":"nested","randomization_status":"randomized","nesting_analysis":"Three subsample wells nested within one assigned plate","allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"randomized-missing-seed","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":null,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"randomized-float-seed","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":1.5,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"one-plate-three-subsamples-missing-nesting-analysis","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A","well-B","well-C"],"independent_replicate_unit":"well","unit_relationship":"nested","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["Convenience sample; no randomized schedule"]}},"expected":false}
{"gate":"ED-UNIT","case":"crossed-blank-nesting-analysis","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A"],"independent_replicate_unit":"plate","unit_relationship":"crossed","randomization_status":"not_randomized","nesting_analysis":"","allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["Convenience sample; no randomized schedule"]}},"expected":false}
{"gate":"ED-UNIT","case":"other-missing-nesting-analysis","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A"],"independent_replicate_unit":"plate","unit_relationship":"other","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["Convenience sample; no randomized schedule"]}},"expected":false}
{"gate":"ED-UNIT","case":"not-randomized-justified-omission","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A","well-B","well-C"],"independent_replicate_unit":"plate","unit_relationship":"nested","randomization_status":"not_randomized","nesting_analysis":"Wells are subsamples nested within the assigned plate; plate is the replicate","allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["Convenience sample; randomization was not feasible"]}},"expected":true}
{"gate":"ED-UNIT","case":"not-randomized-unjustified-omission","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"not-randomized-complete-schedule-without-justification","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"not-randomized-complete-schedule-with-justification","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":["Pre-registered nonrandomized allocation"]}},"expected":true}
{"gate":"ED-UNIT","case":"unknown-with-limitation-shape-only","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"unknown","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["Allocation procedure was not recorded"]}},"expected":true}
{"gate":"ED-UNIT","case":"unknown-without-limitation","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"unknown","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"invalid-unit-relationship","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"independent","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"invalid-randomization-status","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"yes","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"missing-assignment-unit","env":{"allocation_evidence":{"assignment_unit":"","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"empty-observation-units","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":[],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"missing-allocation-evidence-object","env":{"allocation_evidence":null},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-assignment-unit","env":{"allocation_evidence":{"assignment_unit":"   ","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-observation-unit","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["   "],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-independent-replicate-unit","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"   ","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-nesting-analysis","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["well-A"],"independent_replicate_unit":"plate","unit_relationship":"nested","randomization_status":"randomized","nesting_analysis":"   ","allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-schedule-reference","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"   ","seed":17,"run_order":"A-B-C"},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"whitespace-schedule-run-order","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"   "},"limitations":[]}},"expected":false}
{"gate":"ED-UNIT","case":"randomized-whitespace-limitation-entry","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"randomized","nesting_analysis":null,"allocation_schedule":{"reference":"alloc/v1","seed":17,"run_order":"A-B-C"},"limitations":["Recorded limitation","   "]}},"expected":false}
{"gate":"ED-UNIT","case":"not-randomized-whitespace-limitation","env":{"allocation_evidence":{"assignment_unit":"plate","observation_units":["plate"],"independent_replicate_unit":"plate","unit_relationship":"same","randomization_status":"not_randomized","nesting_analysis":null,"allocation_schedule":{"reference":null,"seed":null,"run_order":null},"limitations":["   "]}},"expected":false}
```

#### ED-UNIT JSON type gate

Run this `jq` filter over the actual JSON `allocation_evidence` before ED-UNIT. The Lisp evaluator cannot distinguish an empty object from an empty array, so JSON array/object types must be checked at the JSON boundary rather than inferred from `listp`:

```jq
def nullable_string: . == null or type == "string";
def nullable_integer: . == null or ((type == "number") and (floor == .));
.allocation_evidence as $a
| (($a | type) == "object"
   and ($a.assignment_unit | type) == "string"
   and ($a.observation_units | type) == "array"
   and ($a.independent_replicate_unit | type) == "string"
   and ($a.unit_relationship | type) == "string"
   and ($a.randomization_status | type) == "string"
   and ($a.nesting_analysis | nullable_string)
   and ($a.allocation_schedule | type) == "object"
   and ($a.allocation_schedule.reference | nullable_string)
   and ($a.allocation_schedule.seed | nullable_integer)
   and ($a.allocation_schedule.run_order | nullable_string)
   and ($a.limitations | type) == "array")
```

A false result refuses the allocation object for correction; it is a type check, not statistical validation.

Deliberately vary the source of discrimination where justified: randomized intervention; blocked/factorial or fractional-factorial; matching/counterbalancing; calibration/orthogonal measurement; positive/negative controls; natural experiment/IV/RD/DID with a named causal model; sequential/adaptive with valid error control; measurement-first pilot for uncertain instruments or transportability; computational benchmark.

For every candidate, emit `allocation_evidence` and tabulate the expected observation under each rival **and** each material auxiliary failure: calibration error, leakage, confounding, model misspecification and domain shift. The auxiliary-failure matrix includes explicit assignment-unit versus observation-unit versus independent-replicate-unit predictions, so subsamples cannot be silently counted as independent replicates. Reject any design whose possible outcomes cannot distinguish rivals or localize major failures. When measurement validity or transportability is uncertain, the draft includes a bounded calibration sub-experiment with its own acceptance criterion and `max_runs`; this localizes the fault without exonerating H1. ED-UNIT checks the emitted object's shape and conditional provenance only, not statistical adequacy.

### 3. Assess and compare designs

For each candidate, examine the actual evidence: can the proposed observations distinguish rivals or test a prespecified equivalence claim? What identifies the contrast? Are instruments and reference data calibrated for this population or system? What precision is achievable, which biases remain, and can the analysis, stopping rule and procedure be reproduced? Address ethics, safety and feasibility with concrete controls and constraints, not asserted completeness flags.

A suspect instrument, reference table or transport assumption calls for the bounded calibration sub-experiment. Localize instrument error, invalid reference data, analysis error or domain shift; none automatically exonerates H1. Disclose unresolved validity questions rather than converting them to permission through a boolean formula.

Render `experimental-design/select-design` over the retained candidate drafts and source-backed design constraints:

```json
{
  "hypothesis_spec": {},
  "candidate_drafts": [],
  "design_constraints": {}
}
```

Compare discrimination/elimination power, expected information, measurement and identification strength, robustness to auxiliary failure, cost, time, risk and reversibility. Efficiency cannot compensate for a known validity failure. Explain the selected design and strongest rejected alternative using their evidence and limitations, including a direct comparison of their `allocation_evidence` (assignment, observation and independent-replicate units, relationship, randomization and schedule provenance). Preserve candidate provenance and each alternative's `allocation_evidence`; a revision must say what changed and why, never silently rewrite the comparison.

#### ED-CX conditional complexity-claim shape gate (I6)

Consolidate the generic cost/time comparison with a conditional minimal-core comparator, not a universal comparator requirement. A draft's optional `complexity_claim` is null when no real minimal-core implementation and comparable budget exist; in that case the draft must not attribute improvement to complexity. Every selection candidate-ledger entry still carries an always-present `complexity_comparison` object: no claim means `applicable=false` with a nonblank reason. `applicable=true` requires a retained minimal-core candidate and nonblank compute/tuning/`what_complexity_buys`; `applicable=false` requires a nonblank reason and may retain nonblank evidence showing unequal budgets while declining attribution. Preserve the strongest rejected alternative and its limitations.

For ED-CX, `candidates` is the retained candidate ledger. Exact `complexity_comparison=null` means the selection object was not supplied, so the gate evaluates the draft-only `complexity_claim`: null means no claim and no draft requirement; a nonnull claim carries nonblank `claim`, `minimal_core_candidate_id`, `equal_budget_evidence` (`compute`, `tuning`) and `expected_discrimination`. A supplied `complexity_comparison` is instead checked as the selection object: boolean `applicable`, string `reason`, nonblank reason when false, a limitations array with nonblank entries, and—when true—id resolution plus nonblank compute/tuning/`what_complexity_buys`. The draft's `expected_discrimination` states the proposed contrast; selection's `what_complexity_buys` records the compared benefit, and one never substitutes for the other. No claim with a supplied object requires `applicable=false`. Required selection-object keys are read with `assoc!`, so omission is refused. The gate checks only shape and the stated conditionals. It does not read `allocation_evidence`, prove that budgets were equal, infer improvement, or certify efficacy; evidence showing unequal budgets requires declining the attribution in selection, not rationalizing it through this gate. The branch distinguishes exact JSON null from empty objects/arrays: only exact null selects the draft-only path, while a supplied empty object/array fails; empty values remain null-like inside individual field checks.

```lisp
(begin (define exact-null (lambda (v) (and (is_null v) (not (eq v (list)))))) (define text (lambda (row key) (if (and (listp row) (stringp (assoc key row))) (assoc key row) ""))) (define nonblank (lambda (row key) (boundary-ok "" (text row key)))) (define strings-ok (lambda (xs) (if (is_null xs) true (and (stringp (car xs)) (boundary-ok "" (car xs)) (strings-ok (cdr xs)))))) (define nullable-string (lambda (row key) (let ((v (assoc! key row))) (or (is_null v) (stringp v))))) (define resolves (lambda (id rows) (if (is_null rows) false (if (and (listp (car rows)) (stringp (assoc "candidate_id" (car rows))) (string= id (assoc "candidate_id" (car rows)))) true (resolves id (cdr rows)))))) (define evidence-shape (lambda (evidence) (or (is_null evidence) (listp evidence)))) (define draft-claim-ok (lambda (claim) (if (exact-null claim) true (if (not (listp claim)) false (let ((id (text claim "minimal_core_candidate_id")) (evidence (assoc "equal_budget_evidence" claim))) (and (listp candidates) (nonblank claim "claim") (nonblank claim "minimal_core_candidate_id") (resolves id candidates) (listp evidence) (not (is_null evidence)) (nonblank evidence "compute") (nonblank evidence "tuning") (nonblank claim "expected_discrimination"))))))) (define selection-comparison-ok (lambda (comparison) (if (or (is_null comparison) (not (listp comparison))) false (let ((applicable (assoc! "applicable" comparison)) (reason (assoc! "reason" comparison)) (id (assoc! "minimal_core_candidate_id" comparison)) (evidence (assoc! "equal_budget_evidence" comparison)) (limitations (assoc! "limitations" comparison))) (and (or (eq applicable true) (eq applicable false)) (stringp reason) (listp limitations) (strings-ok limitations) (nullable-string comparison "minimal_core_candidate_id") (nullable-string comparison "what_complexity_buys") (evidence-shape evidence) (or (not (is_null complexity_claim)) (eq applicable false)) (if (eq applicable true) (and (listp candidates) (nonblank comparison "minimal_core_candidate_id") (resolves id candidates) (listp evidence) (not (is_null evidence)) (nonblank evidence "compute") (nonblank evidence "tuning") (nonblank comparison "what_complexity_buys")) (nonblank comparison "reason"))))))) (if (exact-null complexity_comparison) (draft-claim-ok complexity_claim) (selection-comparison-ok complexity_comparison)))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate":"ED-CX","case":"no-claim-no-requirement","env":{"candidates":[],"complexity_claim":null,"complexity_comparison":null},"expected":true}
{"gate":"ED-CX","case":"no-claim-ignores-candidate-shape","env":{"candidates":"not-a-list","complexity_claim":null,"complexity_comparison":null},"expected":true}
{"gate":"ED-CX","case":"resolved-claim-with-nonblank-evidence","env":{"candidates":[{"candidate_id":"core"},{"candidate_id":"complex"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":true}
{"gate":"ED-CX","case":"unresolved-minimal-core-candidate","env":{"candidates":[{"candidate_id":"core"},{"candidate_id":"complex"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"missing","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"blank-compute","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"blank-tuning","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":""},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"blank-expected-discrimination","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":""},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"blank-claim","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"   ","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"draft-selection-field-does-not-substitute","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"what_complexity_buys":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"missing-equal-budget-evidence","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":null,"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"unequal-budget-claim-without-comparable-evidence","env":{"candidates":[{"candidate_id":"core"},{"candidate_id":"complex"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"","tuning":""},"expected_discrimination":"Claimed improvement"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"empty-minimal-core-id","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"candidates-not-a-list","env":{"candidates":"not-a-list","complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"empty-draft-claim-object","env":{"candidates":[],"complexity_claim":{},"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"empty-draft-claim-array","env":{"candidates":[],"complexity_claim":[],"complexity_comparison":null},"expected":false}
{"gate":"ED-CX","case":"no-claim-selection-not-applicable","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":null,"complexity_comparison":{"applicable":false,"reason":"No minimal-core candidate was retained","minimal_core_candidate_id":null,"equal_budget_evidence":null,"what_complexity_buys":null,"limitations":[]}},"expected":true}
{"gate":"ED-CX","case":"no-claim-selection-applicable","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":null,"complexity_comparison":{"applicable":true,"reason":"No claim was made","minimal_core_candidate_id":null,"equal_budget_evidence":null,"what_complexity_buys":null,"limitations":[]}},"expected":false}
{"gate":"ED-CX","case":"empty-selection-object","env":{"candidates":[],"complexity_claim":null,"complexity_comparison":{}},"expected":false}
{"gate":"ED-CX","case":"selection-applicable-valid","env":{"candidates":[{"candidate_id":"core"},{"candidate_id":"complex"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":{"applicable":true,"reason":"Retained core with proposed comparable budget","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"what_complexity_buys":"Better discrimination","limitations":["Shape only; not efficacy"]}},"expected":true}
{"gate":"ED-CX","case":"selection-unresolved-minimal-core","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":{"applicable":true,"reason":"Claimed core comparator","minimal_core_candidate_id":"missing","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"what_complexity_buys":"Better discrimination","limitations":[]}},"expected":false}
{"gate":"ED-CX","case":"selection-whitespace-compute","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"same max_runs","tuning":"same search"},"expected_discrimination":"Better discrimination"},"complexity_comparison":{"applicable":true,"reason":"Retained core","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"   ","tuning":"same search"},"what_complexity_buys":"Better discrimination","limitations":[]}},"expected":false}
{"gate":"ED-CX","case":"selection-whitespace-reason","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":null,"complexity_comparison":{"applicable":false,"reason":"   ","minimal_core_candidate_id":null,"equal_budget_evidence":null,"what_complexity_buys":null,"limitations":[]}},"expected":false}
{"gate":"ED-CX","case":"selection-whitespace-limitation","env":{"candidates":[{"candidate_id":"core"}],"complexity_claim":null,"complexity_comparison":{"applicable":false,"reason":"No claim was made","minimal_core_candidate_id":null,"equal_budget_evidence":null,"what_complexity_buys":null,"limitations":["   "]}},"expected":false}
{"gate":"ED-CX","case":"selection-unequal-budget-declined","env":{"candidates":[{"candidate_id":"core"},{"candidate_id":"complex"}],"complexity_claim":{"claim":"Complexity improves discrimination","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"twice the max_runs","tuning":"extra search"},"expected_discrimination":"Claimed improvement"},"complexity_comparison":{"applicable":false,"reason":"Budgets were unequal, so complexity attribution is declined","minimal_core_candidate_id":"core","equal_budget_evidence":{"compute":"complex candidate receives twice the max_runs","tuning":"complex candidate receives extra search"},"what_complexity_buys":null,"limitations":["Unequal compute and tuning prevent attribution"]}},"expected":true}
```

If no defensible design is available, report the missing evidence or unavailable executor and the next useful action; do not fabricate a selection. The human retains functional decisions, judgment and veto. This design comparison neither authorizes measurements nor creates a new mandatory approval loop.

### 4. Specify precision, analysis and stopping

Choose an information justification that matches the estimand. Failure to reject without adequate precision is a design void or inconclusive observation, never support. Equivalence/non-inferiority requires a prespecified practically meaningful margin and adequate interval precision.

Freeze primary outcomes, analysis, exclusions, missing-data handling, multiplicity, stopping and adaptation before confirmatory data. Freeze the analysis/nesting match declared by `allocation_evidence.nesting_analysis` when `nested`, `crossed` or `other` applies; later departures are recorded as findings deviations, not silent redesign. Fixed-N designs stop at N. Sequential/adaptive designs cite the applicable theorem/procedure and state alpha/error spending or anytime-valid evidence. Naive optional stopping is rejected.

Use `lean-prover` only when an exact finite proposition is useful (for example outcome-enum disjointness or a deterministic stopping-state invariant). Run `lean_check`, audit axioms and reject `sorry`. General optional-stopping validity stays with published statistical theory plus analytic checks or deterministic simulation unless its probability model/library is actually formalized.

### 5. Bind the executor and hand off

Name the exact executable seam and its typed report. Software/agent designs may bind test harnesses; empirical/observational designs may bind recorded external datasets or research runs when a live executor exists; physical, biological and human-subject designs bind a human-operated protocol and stop. For randomized designs, bind replay of the allocation schedule's `reference`, integer `seed` and `run_order`; for other statuses, carry the justified omissions and limitations in the executor/report contract. An unavailable executor is not a negative scientific result.

Return the complete `DesignSpec` to `hypothesis-testing`. Do not call the registry here. A revised `DesignSpec` is a new declaration with its own predecessor lineage; `hypothesis-testing` passes `continues_experiment_id` when that revision follows an earlier registry experiment. Continuation does not copy the parent's seal, variants, runs, budget, or resolution, and it is not an `experiment_key` replay.

Before handoff, an optional read-only prior-art check may use the registry's `population_query`: newest-first compact summaries (id, hypothesis, layer, status) filtered by `layer` and `status`, 50 by default and at most 200. Step-1 normalization fixes the hypothesis; `layer` is the registry layer (`experiment_propose`'s closed enum), not the design's domain. Matching is the designer's judgment, not a deterministic duplicate test: a revision names the earlier experiment's id for `hypothesis-testing` to pass as `continues_experiment_id`, an independent replication proceeds, and only a non-revision duplicate stops before scientific spend. With no offset parameter, no match means only “no match in the returned page” — raise the limit and iterate `created_since` windows before claiming more; absence is not novelty evidence (FINER novelty stays with `hypothesis-framer`), and presence or resolution is not a scientific verdict. Open a specific experiment with `lineage_read` when the summary is not enough; compact summaries do not authenticate reports. Record the query's filters, limit, date and matched ids — or “no match in returned page” — in `DesignSpec` provenance. This inspection never writes: the write tools remain `hypothesis-testing`'s.

### 6. Interpret executed evidence

After execution, render `experimental-design/interpret-findings` with the sealed `DesignSpec`, real reports, observations, deviations and audit sources. Write the following JSON object document to a UTF-8 file and pass its path as `context_path`; do not pass the object itself as `context`. When using `context` instead, supply the complete JSON text string encoding the same object:

```json
{
  "design_spec": {},
  "registry_identity": null,
  "run_reports": [],
  "observations": [],
  "deviations": [],
  "audit_sources": []
}
```

The template proposes evidence classifications with cited bases; it does not establish their truth. Record the observed assignment, observation and independent-replicate units, the realized analysis/nesting match, and every allocation-schedule or randomization deviation in `findings_spec`; field presence alone never establishes scientific validity. Use the registry's `lineage_read.review` as the read-only cross-check for contract state, remaining budget, per-variant stage counts, report references, assumptions, and resolution; it does not rank a winner or authenticate those references. ED-2I checks internal consistency and report presence only:

```lisp
(and (not (and prediction_contradicted equivalence_met)) (if equivalence_met equivalence_prespecified true) (if (= (length run_reports) 0) (not measurement_valid) true))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate": "ED-2i", "case": "reported-observation", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": true}
{"gate": "ED-2i", "case": "contradiction", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": true, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": true}
{"gate": "ED-2i", "case": "prespecified-equivalence", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": true, "equivalence_met": true, "severe": false, "run_reports": ["fixture:report"]}, "expected": true}
{"gate": "ED-2i", "case": "contradiction-and-equivalence", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": true, "precision_adequate": true, "equivalence_prespecified": true, "equivalence_met": true, "severe": false, "run_reports": ["fixture:report"]}, "expected": false}
{"gate": "ED-2i", "case": "post-hoc-equivalence", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": true, "severe": false, "run_reports": ["fixture:report"]}, "expected": false}
{"gate": "ED-2i", "case": "missing-reports-claimed-valid", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": []}, "expected": false}
{"gate": "ED-2i", "case": "missing-reports-surfaced-as-invalid", "env": {"design_valid": true, "measurement_valid": false, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": []}, "expected": true}
```

A false result returns to findings reconciliation, at most twice; a third false result stops before ED-2 and reports the inconsistency, with no label attached. `run_reports` is the exact array supplied to the template, so report presence is computed rather than model-typed. A missing report must set `measurement_valid=false`; an invalidating protocol breach or failed measurement does the same. A valid observation with no decisive result is `scientific_non_result`, not a measurement failure.

Then call ED-2:

```lisp
(cond ((not design_valid) "design_void") ((not measurement_valid) "measurement_void") ((and prediction_contradicted precision_adequate) "rejected") ((and equivalence_prespecified equivalence_met precision_adequate) "evidence_of_practical_equivalence") ((and severe precision_adequate) "corroborated") (t "inconclusive"))
```

Receipts (beside the form; `check-skill-lisp-forms` evaluates each line's env over the form above and compares the expected result exactly):

```lisp-receipts
{"gate": "ED-2", "case": "neutral", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": "inconclusive"}
{"gate": "ED-2", "case": "invalid-design", "env": {"design_valid": false, "measurement_valid": true, "prediction_contradicted": true, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": "design_void"}
{"gate": "ED-2", "case": "invalid-measurement-cannot-refute", "env": {"design_valid": true, "measurement_valid": false, "prediction_contradicted": true, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": "measurement_void"}
{"gate": "ED-2", "case": "precise-contradiction", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": true, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": "rejected"}
{"gate": "ED-2", "case": "imprecise-contradiction", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": true, "precision_adequate": false, "equivalence_prespecified": false, "equivalence_met": false, "severe": false, "run_reports": ["fixture:report"]}, "expected": "inconclusive"}
{"gate": "ED-2", "case": "equivalence", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": true, "equivalence_met": true, "severe": false, "run_reports": ["fixture:report"]}, "expected": "evidence_of_practical_equivalence"}
{"gate": "ED-2", "case": "imprecise-equivalence", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": false, "equivalence_prespecified": true, "equivalence_met": true, "severe": false, "run_reports": ["fixture:report"]}, "expected": "inconclusive"}
{"gate": "ED-2", "case": "severe-precise-test", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": true, "equivalence_prespecified": false, "equivalence_met": false, "severe": true, "run_reports": ["fixture:report"]}, "expected": "corroborated"}
{"gate": "ED-2", "case": "imprecision-cannot-corroborate", "env": {"design_valid": true, "measurement_valid": true, "prediction_contradicted": false, "precision_adequate": false, "equivalence_prespecified": false, "equivalence_met": false, "severe": true, "run_reports": ["fixture:report"]}, "expected": "inconclusive"}
```

Attach the exact ED-2 result as `FindingsSpec.typed_scientific_outcome`, alongside the evidence bases and uncertainty of its input classifications. This deterministic mapping is not independent scientific adjudication, execution clearance or human acceptance; a label cannot strengthen its evidence.

- `rejected`: an adequate discriminating design contradicted the prediction.
- `corroborated`: the hypothesis survived a realistic opportunity for rejection; never proved.
- `evidence_of_practical_equivalence`: prespecified bound met with adequate precision.
- `inconclusive`: inadequate precision, materially broad interval, or neutral observation.
- `measurement_void`: invalid instrument, missing/untrustworthy measurement or protocol breach.
- `design_void`: non-identifiable contrast, no information headroom or unusable design.

`design_void`, `measurement_void` and `inconclusive` are never scored as refuted scientific claims.

### 7. Check and improve (bounded PDCA)

Run `bash kask/scripts/check-skill-lisp-forms.sh`. After corpus parsing, the same gate evaluates the `lisp-receipts` blocks beside the **actual authored forms**, using the production evaluator; zero matching tests is a failure.

The suite exercises the authored ED-0R/ED-0 ownership reconciliation and routing, ED-C cardinality/unique ids, ED-UNIT allocation shape/conditional provenance, ED-CX draft-claim and selection-comparison shape, ED-2I report-presence/consistency checks, and all six ED-2 label mappings. Negative cases include a missing allocation object, whitespace-only units/nesting/schedule/limitations, a randomized design missing schedule provenance, one plate with three subsamples but no nesting analysis, unjustified nonrandomized omission, unknown status without a limitation, an unresolved minimal-core candidate, blank or whitespace-only compute/tuning, a draft missing `expected_discrimination` or attempting to substitute selection's `what_complexity_buys`, an unequal-budget claim without comparable evidence, imprecise contradiction, equivalence and contradictory findings. Selection receipts also cover no-claim/not-applicable, valid applicable with nonblank `what_complexity_buys`, and genuinely unequal-budget/declined comparisons. These checks do not establish whether the supplied scientific classifications are correct, whether the design is statistically adequate, whether budgets were actually equal, or whether complexity improved anything.

These tests check decision logic over classified inputs, not scientific validity or study execution. JSON null and empty objects/arrays are null-like in Lisp; ED-0R tests use a nonempty versioned spec for the nonnull case.

Revise a design when new evidence or an identified repair warrants it, preserving the reason and lineage. Each revision names the evidence or repair that triggers it and re-enters synthesis (step 2); make at most two revisions in one run, and treat any further revision as a new run with its own initial condition. If no useful next step is available, report the limitation rather than looping or weakening the scientific question.

## Registry Templates

| Template | Purpose |
|---|---|
| `normalize-hypothesis.j2` | Normalize upstream framing and falsifiability artifacts into `hypothesis-spec-v1`, preserving provenance and returning missing load-bearing fields to their owner rather than inventing them. |
| `synthesize-designs.j2` | Generate materially different candidate drafts with rival-and-auxiliary predictions, consolidated `allocation_evidence`, independent optional `complexity_claim`, evidence bases and limitations. |
| `select-design.j2` | Compare retained drafts and produce the selected `design-spec-v1`, strongest rejected alternative and evidence-based rationale, preserving allocation evidence and emitting an always-present, conditionally applicable minimal-core comparison for every ledger entry. |
| `interpret-findings.j2` | Reconcile real executor reports against the sealed `DesignSpec` and emit `findings-spec-v1` with observations, uncertainty, observed units/nesting/allocation deviations, limitations and ED-2 inputs; never turn imprecision, invalid measurement or field presence into support. |

Copy these complete context documents at the render call sites; do not reconstruct them from prose. Write each block to a UTF-8 JSON file and pass its path as `context_path`, or pass the complete JSON text string encoding the same object as `context`.

`experimental-design/normalize-hypothesis`:

```json
{"framing_artifact": {}, "falsifiability_artifact": {}, "source_provenance": [], "constraints": {}, "unresolved_assumptions": []}
```

`experimental-design/synthesize-designs`:

```json
{"hypothesis_spec": {}, "discrimination_matrix": {}, "domain_evidence": [], "executor_inventory": [], "design_constraints": {}}
```

`experimental-design/select-design`:

```json
{"hypothesis_spec": {}, "candidate_drafts": [], "design_constraints": {}}
```

`experimental-design/interpret-findings`:

```json
{"design_spec": {}, "registry_identity": null, "run_reports": [], "observations": [], "deviations": [], "audit_sources": []}
```

## Constraints

- No confirmatory data inspection before the design is complete and handed to `hypothesis-testing` for declaration. `experiment_propose` is preregistration; `experiment_seal` is the later fingerprint/headroom attestation.
- **Pre-seal adversarial validation (`derived:adversarial_validation`, `A4`):** before sealing, red-team the rubric bundle for Goodhart shortcuts; add explicit `disqualifier` rubrics where corner-cutting would void the outcome, and pin each rubric's assessment `authority` (`deterministic`, `pinned_ai_judge`, or `named_human`) so one authority never stands in for another. Every `kind: disqualifier` rubric requires `authority` in `{"deterministic", "named_human"}` (never `pinned_ai_judge` alone). Before `selection_record` or human PI handoff, evaluate the 3-layer non-compensable verdict via `lisp_eval` gate **`RUBRIC-VERDICT-1`** (never let advisory AI-judge passes compensate for a triggered disqualifier or missing deterministic coverage; never emit automated closure):
  - form: `(if (not (and (numberp det_passed) (numberp det_total) (numberp disqualifiers_triggered) (numberp ai_judge_pass_count) (numberp ai_judge_total) (>= det_passed 0) (>= det_total 0) (<= det_passed det_total) (>= disqualifiers_triggered 0) (>= ai_judge_pass_count 0) (>= ai_judge_total 0) (<= ai_judge_pass_count ai_judge_total))) "invalid_inputs" (cond ((> disqualifiers_triggered 0) (list (list "status" "voided_by_disqualifier") (list "blocks_selection" true) (list "human_closure_required" true))) ((= det_total 0) (list (list "status" "insufficient_deterministic_coverage") (list "blocks_selection" true) (list "human_closure_required" true))) ((< det_passed det_total) (list (list "status" "failed_deterministic_gate") (list "blocks_selection" true) (list "human_closure_required" true))) (true (list (list "status" (if (< ai_judge_pass_count ai_judge_total) "ready_for_human_pi_review_with_advisory_flags" "ready_for_human_pi_review")) (list "blocks_selection" false) (list "ai_judge_passed" ai_judge_pass_count) (list "ai_judge_total" ai_judge_total) (list "human_closure_required" true)))))`
  - env: `{ "det_passed": <int>, "det_total": <int>, "disqualifiers_triggered": <int>, "ai_judge_pass_count": <int>, "ai_judge_total": <int> }`
  - receipts:
    ```lisp-receipts
    {"gate":"RUBRIC-VERDICT-1","case":"clean-pass-for-human-pi","env":{"det_passed":4,"det_total":4,"disqualifiers_triggered":0,"ai_judge_pass_count":3,"ai_judge_total":3},"expected":{"ai_judge_passed":3,"ai_judge_total":3,"blocks_selection":false,"human_closure_required":true,"status":"ready_for_human_pi_review"}}
    {"gate":"RUBRIC-VERDICT-1","case":"advisory-p-flag-no-disqualifier","env":{"det_passed":4,"det_total":4,"disqualifiers_triggered":0,"ai_judge_pass_count":2,"ai_judge_total":3},"expected":{"ai_judge_passed":2,"ai_judge_total":3,"blocks_selection":false,"human_closure_required":true,"status":"ready_for_human_pi_review_with_advisory_flags"}}
    {"gate":"RUBRIC-VERDICT-1","case":"disqualifier-voids-despite-perfect-ai-judge","env":{"det_passed":4,"det_total":4,"disqualifiers_triggered":1,"ai_judge_pass_count":5,"ai_judge_total":5},"expected":{"blocks_selection":true,"human_closure_required":true,"status":"voided_by_disqualifier"}}
    {"gate":"RUBRIC-VERDICT-1","case":"zero-deterministic-coverage-blocks","env":{"det_passed":0,"det_total":0,"disqualifiers_triggered":0,"ai_judge_pass_count":3,"ai_judge_total":3},"expected":{"blocks_selection":true,"human_closure_required":true,"status":"insufficient_deterministic_coverage"}}
    {"gate":"RUBRIC-VERDICT-1","case":"negative-count-refused","env":{"det_passed":-1,"det_total":4,"disqualifiers_triggered":0,"ai_judge_pass_count":0,"ai_judge_total":0},"expected":"invalid_inputs"}
    ```
  **Request-answerability screen (`RUBRIC-LEAK-1`):** a criterion that names an identifier absent from the task request measures implementation form, not the stated requirement (the Co-Design Bench leakage finding: 38 of 40 identifier mentions in implementation-form criteria were absent from the request). Before sealing a rubric whose criteria derive from a task request, extract each criterion's identifier-like tokens (backtick spans, paths, selectors, snake/camel-case names) — the extraction is P — and check them against the request text with `lisp_eval` (D). A criterion with an absent identifier must be marked `implementation_form: true` with `authority: named_human`, or rewritten in request terms; an undisclosed one is a defect. This is a disclosure gate, not an auto-rejection: expert-added architectural constraints are legitimate, but they must not masquerade as request satisfaction. The extraction is the weak point (a lazy extraction can pass) — expert disposition is the backstop:
  - form: `(if (not (and (listp criteria) (stringp request_text))) "invalid_inputs" (begin (define f (lambda (r k) (if (listp r) (assoc k r) (quote ())))) (define absent-id (lambda (id) (and (stringp id) (not (string= id "")) (or (string= request_text "") (> (length id) (length request_text)) (not (string-contains id request_text)))))) (define absent (lambda (ids) (if (not (listp ids)) (list) (if (is_null ids) (list) (if (absent-id (car ids)) (cons (car ids) (absent (cdr ids))) (absent (cdr ids))))))) (define malformed (lambda (r) (not (listp r)))) (define undisclosed (lambda (cs) (if (is_null cs) 0 (+ (if (or (malformed (car cs)) (and (not (is_null (absent (f (car cs) "identifiers")))) (not (eq (f (car cs) "implementation_form") true)))) 1 0) (undisclosed (cdr cs)))))) (list (list "criteria" (length criteria)) (list "undisclosed" (undisclosed criteria)))))`
  - env: `{ "criteria": [{"id", "identifiers": [<identifier-like tokens extracted from the criterion>], "implementation_form": <bool>}], "request_text": <the task request the rubric derives from> }`
  - receipts:
    ```lisp-receipts
    {"gate":"RUBRIC-LEAK-1","case":"empty","env":{"criteria":[],"request_text":"Add a dark mode toggle"},"expected":{"criteria":0,"undisclosed":0}}
    {"gate":"RUBRIC-LEAK-1","case":"all-identifiers-present","env":{"criteria":[{"id":"r1","identifiers":["dark mode","toggle"],"implementation_form":false}],"request_text":"Add a dark mode toggle"},"expected":{"criteria":1,"undisclosed":0}}
    {"gate":"RUBRIC-LEAK-1","case":"absent-identifier-undisclosed","env":{"criteria":[{"id":"r2","identifiers":["data-testid=theme-toggle"],"implementation_form":false}],"request_text":"Add a dark mode toggle"},"expected":{"criteria":1,"undisclosed":1}}
    {"gate":"RUBRIC-LEAK-1","case":"absent-identifier-disclosed","env":{"criteria":[{"id":"r3","identifiers":["data-testid=theme-toggle"],"implementation_form":true}],"request_text":"Add a dark mode toggle"},"expected":{"criteria":1,"undisclosed":0}}
    {"gate":"RUBRIC-LEAK-1","case":"empty-request-fails-closed","env":{"criteria":[{"id":"r5","identifiers":["theme-toggle"],"implementation_form":false}],"request_text":""},"expected":{"criteria":1,"undisclosed":1}}
    {"gate":"RUBRIC-LEAK-1","case":"malformed-row-fail-closed","env":{"criteria":["not_a_criterion",{"id":"r4","identifiers":[],"implementation_form":false}],"request_text":"Add a dark mode toggle"},"expected":{"criteria":2,"undisclosed":1}}
    ```
- Never “blame the instrument first.” Localize faults among hypothesis, instrument, reference data, analysis and domain shift using calibration, controls, orthogonal measurements and rival predictions.
- Observational causal claims require a causal model and explicit residual-confounding limitations.
- Cost and speed do not compensate for known validity, ethics or feasibility problems; state the evidence and unresolved constraints.
- Recorded runs name real executor reports. Synthetic cases are smoke tests, not capability validation.
- Proposed checks and executed checks are reported separately.
- ED-UNIT and ED-CX are independent shape gates: allocation evidence never satisfies or triggers a complexity claim, and a complexity claim never substitutes for allocation provenance. At selection stage, every candidate-ledger entry requires a `complexity_comparison` object; the draft-only ED-CX path accepts exact null. The minimal-core comparator remains conditionally applicable, not an equal-budget proof or an efficacy test.
- Semantic templates propose designs and evidence classifications. Structural checks establish only the invariants they compute; ED-2 maps supplied classifications to labels. None certifies scientific validity or grants execution authority.
- A findings audit uses `grounding-verify` and is never labeled simply “verified.”
