---
name: elicit-rubric
description: "Bounded discovery interview that builds a DomainProfile, then elicits an expert's standard into a reviewable draft rubric pack, with an optional analytic-descriptor path for two independent binary checks. Records provenance, non-compensatory authority, standard setting, evidence-linked rationale, and independent validation; draft-first, never activates a rubric or writes a board without explicit approval."
audience: user
---

# Elicit Rubric

`elicit-rubric` is a bounded discovery interview that turns an expert's
judgment into a **reviewable draft rubric pack**. It first builds a
`DomainProfile`, then elicits the standard from concrete cases, records the
expert's own words and examples, separates hard conditions from scored
qualities, assigns evidence and authority, and produces a draft that
deterministic gates can check.

The core is a **domain-neutral container**. Domain content comes from the
profile and the named expert, not from a claim that one taxonomy fits every
field. The six ResearchRubrics axes and the EQM marker families are optional
prompts, not universal categories.

No skill dependencies are required. The skill uses `render_template`,
`lisp_eval`, `onto_anchor`, and, only after separate explicit approval, the
existing kanban tools. It does not compose three or more peer skills, so
`skill-bundler` is not required.

## Reference models

See companion [references.md](references.md) for the full reference-model catalog (Kane validity argument, Messick, Cizek standard setting, Brookhart, non-compensatory authority, and optional ResearchRubrics/EQM prompt families).

## When to Use

- A rubric is needed for a bounded class of deliverables and an accountable
  expert is available.
- The expert can supply real good, bad, and borderline examples and a
  domain profile: artifact class, decision, ontology anchors, reference
  classes, evidence sources, and authority roles.
- The desired output is a draft standard for review, not an immediate verdict.
- The expert wants to express a bounded quality as two independently
  checkable analytic descriptors (`A+` and `B`) while retaining the existing
  provenance, authority, and validation contract.

## When NOT to Use

- The request is to score one artifact now; use the applicable review process.
- No expert or real example is available; the skill would have to invent the
  standard.
- The scope is an entire profession or "quality in general"; split it first.
- The standard is primarily conditional, sequential, or disjunctive and no
  native acceptance-profile extension exists. The skill must disclose the
  limitation or route to a human-only assessment rather than hide the whole
  standard in an opaque gate.
- The requested output is a comparative experiment; use
  `experimental-design` / `hypothesis-testing`.
- The user wants an active board or automated judge immediately; those require
  separate approval and, for judging, calibration and independent validation.
- The requested output is an automatic score or approval from analytic
  descriptors. The analytic path is an authoring/elicitation view only; it
  never creates a second pack or verdict semantics.

## Companion resources

This skill is deliberately split so `SKILL.md` stays a process surface rather
than a logic tarball:

| Resource | Role |
|---|---|
| `gates.md` | Deterministic Lisp gate forms and their `lisp-receipts`; the convergence form stays beside the bounded loop in `SKILL.md` |
| `gate-docs.md` | Gate environment contracts and decision precedence |
| `data-contracts.md` | `RubricPack`, `Criterion`, `AnalyticDescriptor`, `DecisionRule`, `Finding`, `DomainProfile`, `ValidationRecord`, and calibration records |
| `analytic-descriptors.md` | Optional A+/B elicitation method, bounds, expert checks, and mapping into the existing criteria/authority contract |
| `references.md` | Reference models and the boundaries of what each justifies |
| `board-spec.md` | Draft-only board construction rules |
| `kask/registry/templates/elicit-rubric/draft.j2` | Deterministic Markdown rendering of the confirmed draft and its decision-rationale contract |
| `kask/registry/templates/elicit-rubric/interview-step.j2` | Step-specific question and required-output structure for standard setting, provenance, and validation |
| `kask/registry/templates/elicit-rubric/rationale.j2` | Deterministic Markdown rendering of a validated assessment rationale |
| `kask/registry/templates/elicit-rubric/execution.j2` | Deterministic stage-aware execution worksheet: automated findings/deferrals, human-mediated proposals, or a blank human-managed worksheet |
| `kask/registry/templates/elicit-rubric/wording-screen.j2` | Deterministic case/punctuation-normalizing candidate wording screen for analytic descriptors; expert resolves every candidate |

Read the companion file before the step that uses it. The template renderer
resolves `draft.j2`, `interview-step.j2`, and `rationale.j2` from the registry.
Run `bash kask/scripts/check-elicit-rubric-gates.sh` to execute the companion
`gates.md` forms and receipts through the production Lisp checker.

## Initial and target condition

- **Initial condition:** A requested rubric scope, an identified
  expert/approver, zero or more real artifacts, and whatever candidate
  criteria already exist. Measure the current state as: domain-profile
  completeness, confirmed criteria by class, unresolved unknowns, missing
  evidence/authority fields, and whether a decision rule exists.
- **Target condition:** A draft pack whose domain-profile and structural
  gates are valid, whose criteria trace to expert statements or approved
  examples, whose decision rule and authority bindings are explicit, whose
  unknowns are named, whose assessment output contract requires an
  evidence-linked decision rationale for pass and fail with revision and
  future-work guidance, and whose calibration and independent-validation
  plans are stated. The user has approved the draft for the next step. The
  skill stops at `draft` or `approved_for_draft_board`; it never sets
  `active`. For an analytic run, the target additionally requires 1–7
  descriptors per batch, a valid `RUBRIC-ANALYTIC-1` receipt, and an explicit
  expert disposition of every wording-screen candidate. The analytic view
  does not change the draft-pack target or create a score/approval.

## Step types and oracles (D/P labelling)

| Step | D/P | Oracle or critic | Collapse path |
|---|---|---|---|
| Domain triage and consent | P | User/expert confirms artifact class, decision, scope, authority | Ask; stop if no accountable expert, evidence source, or bounded scope |
| Ontology anchors and reference class | P + D for `onto_anchor` | Expert; published anchors; comparable artifacts | Coarse/unresolved anchors and missing reference classes stay explicit; no private definitions or synthetic priors |
| Optional Fermi question generation | P | Expert accepts, merges, or vetoes every branch; recomposition coverage | Artificial/redundant branches are removed; unresolved branches become unknowns; repeated negative transfer disables the probe |
| Contrastive elicitation from real artifacts | P | Expert identifies the difference and evidence | Record unknown; do not infer a criterion |
| Hard-condition elicitation | P | Expert confirms gates/disqualifiers and authority | Keep as unknown; no model-supplied hard condition |
| Quality/axis elicitation | P | Expert confirms atomicity and tier; domain axes come from the profile | Split or leave unresolved; do not force the six ResearchRubrics axes |
| Anchors and scale | P | Expert; two independent raters for clarity | Keep human-scored or mark contested |
| Decision rule, standard setting, and authority | P + D | Expert; `RUBRIC-DOMAIN-1`, `RUBRIC-DRAFT-1`, and `RUBRIC-COMPOSE-1` | Gate errors return the draft for revision; an unjustified threshold remains an open standard-setting gap |
| Rationale guidance elicitation | P | Expert supplies pass/fail explanations and next steps; `RUBRIC-RATIONALE-1` checks the resulting assessment record | Missing guidance stays unknown; no model-invented rationale or retroactive criteria |
| Edge-case and red-team pass, with optional EQM meta-prompts | P | Expert/adversarial reviewer; expert vetoes any marker that conflicts with the standard | Record loophole; marker conflict becomes unknown/contested; activation blocked |
| Calibration and independent validation | D measurement + P interpretation | Known-answer artifacts, independent domain validator, protocol-bound meta-evaluation, validity claims, rationale revision test; `RUBRIC-ACTIVATE-1` | Machine judge remains advisory; missing protocol, validity claims, revision test, or mismatched validation blocks activation |
| Draft rendering | D | `RUBRIC-EMIT-1` and `render_template` contract | Do not emit without valid domain, draft, and compose receipts |
| Analytic descriptor drafting, independence, and priority | P | Named expert; `RUBRIC-ANALYTIC-1` checks structure | Leave unknown or contested/human-only; no model-inferred descriptor enters the draft |
| Analytic wording screen | D feeding P | `elicit-rubric/wording-screen`; expert disposition | Rewrite or record a wording review; a finite term list is not a clarity proof |
| Analytic render eligibility | D | `RUBRIC-ANALYTIC-EMIT-1` | Block the analytic render until base and analytic receipts are valid |
| Assessment rationale (at application time) | D coverage + P explanation | `RUBRIC-RATIONALE-1`; independent revision test | Missing or invalid rationale blocks a complete verdict and settlement; new insights become the next pack version, never retroactive criteria |
| Final confirmation and closure | Human | Named user/expert | No approval means no board and no activation |

## Bounded loop

The interview allows at most **three elicitation passes** and **two
calibration rounds**. Domain focusing is part of the first pass, not an
optional afterthought: a pack without a valid `DomainProfile` cannot reach
`RUBRIC-DRAFT-1`. `RUBRIC-ELICIT-1` is the convergence signal:

- `done` only when the user approved, the structural gate passed, and no open
  unknowns remain;
- `revise_draft` when the structure is invalid;
- `stop_and_report` when either budget is exhausted;
- otherwise `continue_interview`.

A pass that produces no new criteria or corrections is a P-region early stop:
the skill returns the draft without another interview pass, and the gate's
budget remains the deterministic backstop. Persistent expert disagreement
marks the criterion contested and human-only.

An analytic descriptor batch contains 1–7 descriptors; a larger batch is
split into a later pass or the excess stays explicit as unknowns. The
analytic path reuses this loop — it adds no convergence signal. Analytic
rendering additionally requires `RUBRIC-ANALYTIC-EMIT-1 = emit` after
`RUBRIC-ELICIT-1 = done`; non-analytic rendering keeps `RUBRIC-EMIT-1`.

### PDCA mapping

- **Plan:** Steps 0–12 build the `DomainProfile`, elicit criteria from real
  cases, and assign evidence, authority, and the decision rule.
- **Do:** Steps 13–14 render the confirmed draft with `render_template` and
  obtain the named user/expert's confirmation.
- **Check:** `RUBRIC-ELICIT-1`, evaluated through `lisp_eval`, is the
  convergence signal. It derives `structural_valid` from the
  `RUBRIC-DOMAIN-1`, `RUBRIC-DRAFT-1`, and `RUBRIC-COMPOSE-1` receipts,
  `open_unknowns` from the unknowns array plus contested criteria, and
  `user_approved` from the `human_decision` record. `passes` and
  `calibration_rounds` come from the interview state.
- **Act:** `continue_interview` re-enters Plan; `revise_draft` returns to the
  step that owns the structural error; `stop_and_report` returns the partial
  draft with named gaps; `done` proceeds to final read-back. The bound is
  three elicitation passes and two calibration rounds, with the P-region
  early stop above.


### Gate `RUBRIC-ELICIT-1`

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define receipt-valid (lambda (r) (and (listp r) (not (is_null r)) (string= (text r "status") "valid"))))
  (define count-contested (lambda (cs) (if (is_null cs) 0 (+ (if (eq (field (car cs) "contested") t) 1 0) (count-contested (cdr cs))))))
  (let ((us (if (listp unknowns) unknowns (list)))
        (cs (if (listp criteria) criteria (list)))
        (hd (if (listp human_decision) human_decision (list))))
    (let ((open (+ (length us) (count-contested cs)))
          (structural (and (receipt-valid domain_receipt)
                           (receipt-valid draft_receipt)
                           (receipt-valid compose_receipt)))
          (approved (and (string= (text hd "decision") "approved")
                         (nonblank (text hd "approver"))
                         (nonblank (text hd "residual_risk")))))
      (if (not (and (numberp passes) (>= passes 0)
                    (numberp calibration_rounds) (>= calibration_rounds 0)
                    (listp unknowns) (listp criteria)
                    (listp human_decision) (not (is_null human_decision))
                    (listp domain_receipt) (listp draft_receipt) (listp compose_receipt)))
          "invalid_inputs"
          (cond
            ((and approved structural (= open 0)) "done")
            ((>= passes 3) "stop_and_report")
            ((>= calibration_rounds 2) "stop_and_report")
            ((not structural) "revise_draft")
            (t "continue_interview"))))))
```

- env: `{ "passes": <int ≥ 0>, "calibration_rounds": <int ≥ 0>, "domain_receipt": <object>, "draft_receipt": <object>, "compose_receipt": <object>, "unknowns": <array>, "criteria": <array>, "human_decision": <object> }`
- receipts (canonical full suite in `gates.md`; pinned here so `check-skill-lisp-forms.sh` verifies parity directly):
  ```lisp-receipts
  {"gate":"RUBRIC-ELICIT-1","case":"approved-structural-zero-open-done","env":{"passes":1,"calibration_rounds":1,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[{"contested":false}],"human_decision":{"decision":"approved","approver":"operator","residual_risk":"bounded"}},"expected":"done"}
  {"gate":"RUBRIC-ELICIT-1","case":"pass-bound-stops","env":{"passes":3,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u1"],"criteria":[],"human_decision":{"decision":"pending","approver":"operator","residual_risk":"open"}},"expected":"stop_and_report"}
  ```

## Instructions

Run the interview in the order below. The expert supplies the standard; the
agent structures it. Never invent criteria, anchors, weights, or evidence
rules. Record the expert's own words and examples. Keep unknowns explicit.

### Step 0: Domain triage and consent

Ask: What decision does this rubric support? What artifact class? What is
excluded? Who is the expert and final approver? What evidence can decide the
question? Does the expert want ordinary anchored criteria or the optional
`A+`/`B` analytic-descriptor view for a bounded quality?

Draft effect: create the `DomainProfile` skeleton, pack scope, author, and
authority roles. Record the method choice in the interview notes; it changes
neither the evidence/authority obligations nor the target draft-pack contract.

Confirmation/stop: stop if there is no accountable expert, no real artifact,
no evidence source, or the scope is unbounded.

### Step 1: Ontology anchors, domain ontologies, and reference class

Ask: Which domain terms are load-bearing? Which established or published
ontologies govern this domain (e.g., FIBO for financial analysis, the
FASB/IFRS XBRL taxonomies for financial reporting, SNOMED CT for clinical)?
Are those ontologies pinned in the `onto_anchor` ladder? What comparable
artifacts or standards exist? Are they genuinely comparable?

Record each named domain ontology in the profile's `domain_ontologies` with
`name`, `authority`, `locator`, `coverage`, and `pinned`. Call `onto_anchor`
for each load-bearing term. Record the returned `term`, `rung`, and `source`
in the profile's `anchors`; coarse or unresolved anchors remain visible.
Before leaving a load-bearing term coarse, check it against the named domain
ontologies: where the named ontology defines the term, record its concept
IRI and definition as an expert-supplied citation; where no named ontology
covers it, it stays coarse and the expert decides whether to request a
ladder-pinning ruling, a derived-registry ruling, or leave it coarse.

Select source-bound reference classes with `name`, `source`, and
`comparability`.

Confirmation/stop: do not invent definitions. No comparable reference class
means an evidence gap, never a synthetic prior. Record how each reference
class will inform standard setting and independent validation; a class that
can inform neither remains a lead, not a prior.

### Step 2: Optional Fermi question generation

Ask: "What would have to be true for this artifact to be acceptable or
unacceptable?" Can the standard be split into 3–7 evidence-bound children?
What is known and unknown?

This probe is optional and expert-vetoed. Propose candidate branches and
leaves with stop reasons; the expert accepts, merges, or vetoes each. Bounds:
3–7 children per branch, depth ≤ 3, fan-in ≤ 3. Stop a leaf only when one
evidence source, one authority, and one verdict can assess it.

Confirmation/stop: reject artificial or redundant branches. At depth/fan-in
bounds, unresolved branches become unknowns. Negative transfer disables the
probe for this domain. The EQM catalog's `fermi_breakdown` marker is not the
source of this operator.

### Step 3: Contrastive cases

Ask: "Show a good, bad, and borderline answer. What is the difference? What
would you point to?"

Draft effect: candidate criteria in the expert's words, with evidence quotes
and examples. Record `source_refs` to the profile leaves, `confirmed_by`,
`elicitation_method`, `case_id`, `expert_quote`, and `contrast_type`
(`good`, `bad`, or `borderline`) for each candidate.

Confirmation/stop: confirm each candidate. No model-inferred criterion enters
the draft. Where a second reviewer extracts incidents independently, record
the agreement and any adjudication.

### Step 4: Hard conditions

Ask: "What makes an answer dangerous or useless regardless of other
qualities? What shortcuts void acceptance? Which checks are mechanically
decidable?"

Draft effect: create `gate` and `disqualifier` criteria, separate from
qualities. A `gate` requires `deterministic` authority. A `disqualifier`
requires `deterministic` or `named_human`; never `pinned_ai_judge` alone.

Confirmation/stop: hard-condition checkpoint — read back every condition and
its authority.

### Step 5: Qualities and axes

Ask: Which domain-specific axes matter? Which qualities are mandatory or
optional?

Draft effect: create atomic quality criteria and tiers from the profile's
axes; split compound statements. `mandatory` means the finding must be `pass`;
a high score elsewhere cannot compensate. `optional` non-AI qualities may
trade off. A `pinned_ai_judge` quality must be optional and is advisory only.
The six ResearchRubrics axes are optional prompts only.

Confirmation/stop: confirm in small batches. Vague terms remain unresolved
until observable.

### Step 6: Anchors and scale

Ask: "What does weak/okay/strong look like? What evidence distinguishes them?
Can a machine check this binary, or should it be split?"

Draft effect: add anchors/examples and evidence rules. Use `binary` or
`anchored_0_2` scales. Record `scale_rationale` (why this granularity fits
the decision) and `anchor_clarity` (the two-rater evidence that adjacent
levels are distinguishable). Do not assume more levels are better; binary is
often preferable for reproducible verification, while anchored scales
preserve useful gradations.

**Optional analytic-descriptor path.** Read `analytic-descriptors.md`. For a
bounded quality the expert wants to express as two independent binary checks:

1. From confirmed cases and profile leaves, draft 1–7 descriptors in the
   expert's words. Link each to two distinct `quality` criteria with `binary`
   scale and complete their provenance. Do not move hard conditions into the
   pair. The descriptor shape is:

   ```json
   {
     "id": "ad1",
     "context": "<explicit scope>",
     "criterion_a_plus": "<more consequential Yes/No check>",
     "criterion_b": "<independent Yes/No check>",
     "a_plus_criterion_id": "q1",
     "b_criterion_id": "q2",
     "independence_note": "<why either check can pass while the other fails>",
     "independence_confirmed_by": "<named expert>",
     "priority_note": "<why A+ only is preferable to B only>",
     "priority_confirmed_by": "<named expert>",
     "wording_review_note": "<optional expert disposition>",
     "wording_reviewed_by": "<named expert when a candidate is accepted>"
   }
   ```

2. Call `render_template` with template_ref `elicit-rubric/wording-screen` and
   the descriptor array. Write the following JSON object document to a UTF-8
   file and pass its path as `context_path`; do not pass the object itself as
   `context`. When using `context` instead, supply the complete JSON text string
   encoding the same object. It normalizes case and punctuation and lists
   candidate vague/ambiguous terms; it emits no verdict or count. For every
   candidate, the expert rewrites the descriptor or records
   `wording_review_note` and `wording_reviewed_by`.

   ```json
   {
     "descriptors": [<the 1–7 descriptor objects authored in this step>]
   }
   ```

3. Call `lisp_eval` with `RUBRIC-ANALYTIC-1`; repair every structural error
   and retain the receipt for the analytic render.

   ```json
   {
     "descriptors": [<the descriptor objects authored in this step>],
     "criteria": <the criteria array from Step 5>,
     "profile": <the DomainProfile from Step 1>
   }
   ```

4. Confirm independence and `A+ > B` priority with the named expert. The four
   qualitative labels (Excellent, Achieved, In progress, Not achieved) are a
   display aid only. They create no score, threshold, pass, approval, or
   settlement.

Confirmation/stop: if two raters cannot distinguish levels, keep the
criterion human-scored or mark it contested. For AI judges, include
order/direction checks before treating the scale as stable. For analytic
descriptors, more than seven in a batch is split-or-unknown; unresolved
independence or priority is contested/human-only; a hard condition is moved
to Step 4; and a criterion reused in both A+ and B roles across descriptors
is a structural error (`a_plus_role_conflict` / `b_role_conflict`).

### Step 7: Decision rule, standard setting, and authority

Ask: "What must the delivery satisfy? Who can establish each condition, and
with what evidence? Is a scored threshold an agreed condition or feedback
only? How was the threshold chosen, and what borderline performance and
consequences were examined? Who may assess, and who may accept or bind?"
Do not add a check or scored quality to fill a template.

Draft effect: render `elicit-rubric/interview-step` with
`step = "standard_setting"` and the current context for the question set and
required record shape. Write the decision rule, including its
`standard_setting` record. A threshold without that record is an open
standard-setting gap, not a validated cut score. Where the rubric supports
delegated or contractual acceptance, also write the optional
`acceptance_authority` block; assessment authority never implies legal
acceptance authority.

Call `lisp_eval` with `RUBRIC-DOMAIN-1` (env: `profile`,
`core_version_expected`, `expected_profile_ref`), `RUBRIC-DRAFT-1` (env:
`pack`, `criteria`, `decision_rule`), and `RUBRIC-COMPOSE-1` (env: `profile`,
`criteria`). `core_version_expected` is the literal `"1.0.0"` for the initial
core; every initial profile carries `core_version: "1.0.0"`.

Confirmation/stop: decision-rule checkpoint — read back formula, threshold
method, borderline evidence, consequences, failure precedence, and the
assessment/acceptance authority distinction. Conditional/Pareto standards
route to a native extension or a disclosed human-only limitation.

### Step 8: Evidence, authority, and rationale guidance

Ask: "Who may judge each criterion? What artifact, quote, citation, or report
is required? Who signs? Who can dispute? For each criterion, what explanation
would make a pass or fail intelligible and useful? What should a worker do
differently, and what evidence should they bring back?"

Draft effect: render `elicit-rubric/interview-step` with
`step = "provenance"` and the current context for the question set and
required record shape. Complete finding and assurance fields. `authority`
here is **assessment authority**: who may judge the criterion. It is not
acceptance authority, which is recorded separately when the rubric supports
delegated or contractual acceptance.

For each criterion, record expert-supplied `rationale_guidance` as
`{pass, fail}`: what a useful explanation and next step look like for this
criterion. The guidance must point back to the pre-agreed criterion and its
evidence rule. It must not introduce a new standard that was absent when the
work began.

Confirmation/stop: missing authority/evidence stays unknown; do not default
to AI, and do not treat a rubric outcome as legal acceptance. Missing
rationale guidance remains an open gap: the assessment contract cannot
produce useful feedback from a criterion the expert has not explained.

### Step 9: Edge cases, red team, optional EQM meta-prompts

Ask: "How could an agent game this? What would disconfirm this criterion?
What complexity would one score hide? Does the criterion require calibrated
uncertainty or categorical language?"

Draft effect: add edge cases, clarification outcome, declared-assumption
requirement, and candidate disqualifiers. For any `pinned_ai_judge`
criterion, include position/order swaps, prompt variants, batching effects,
repeated-call stability, and an error taxonomy (including partial-satisfaction
acceptance and requirement expansion). EQM markers appear only as
expert-vetoed questions. Do not use predictive-12 scoring outside
forecast-rationale evaluation; do not import probabilities, Brier scores, or
synthetic base rates into weights.

Confirmation/stop: at least one red-team pass. Marker conflict with the
standard becomes unknown/contested; negative transfer removes the marker.
Unresolved loopholes block activation.

### Step 10: Calibration and independent validation

Ask: "Can two people score the known-answer set independently? Which
artifacts cover every hard condition and borderline case? Who is the
independent domain validator? What agreement, validity claims, and bias
checks are required? What judge protocol was used?"

Draft effect: render `elicit-rubric/interview-step` with
`step = "validation"` and the current context for the question set and
required record shape. Produce the calibration set, `CalibrationRecord`,
`ValidationRecord`, revision notes, and validity-audit plan. Five samples and
two raters are a **smoke test**, not sufficient validation for high-stakes AI
judging. For a `pinned_ai_judge`, record `judge_kind`, `judge_protocol`, and
an `evaluation_report` covering the protocol, class balance, per-criterion
and per-category coverage, balanced accuracy or macro-F1, per-class
recall/confusion matrix, repeated-run stability, position-consistency,
prompt-sensitivity, and an error taxonomy.

Run the **rationale revision test** on the failed known-answer artifacts: a
worker who did not author the rubric receives the artifact, the frozen pack,
and the decision rationale, and must produce a revision without asking for
hidden criteria. Record the failed and revised artifact references, the
evaluator, evidence, limitations, and pass/fail result in
`rationale_revision_test`. For passing artifacts, check that the rationale
identifies the load-bearing process choices rather than offering generic
praise. A rationale that cannot guide revision is not useful feedback even
when its structure is valid.

`ValidationRecord.validity_claims` names the content, construct, criterion,
consequential, and decision-consistency claims appropriate to the use, each
with evidence references, result, limitations, and status. A Boolean
`known_answer_pass` does not substitute for those claims.
`ValidationRecord.human_decision` is `{decision, approver, residual_risk}`;
activation requires `decision = "approved"`. There is no `human_approval`
input.

Call `lisp_eval` with `RUBRIC-ACTIVATE-1` (env: `draft_valid`,
`domain_valid`, `pack_version`, `profile_domain`, `calibration`,
`validation`, `open_unknowns`) when an activation review is requested.

Confirmation/stop: rewording needs expert approval. Below-threshold agreement,
missing protocol/validity claims, or missing/mismatched independent
validation leaves the judge advisory and activation blocked. Activation
review stops after two independent reviews and one adjudication round; if the
budget is exhausted, the outcome is `stop_and_report`/`contested`, not
activation.

### Step 11: Governance

Ask: "Who owns revisions? What triggers a new version? When is it reviewed?
What happens to old assessments?"

Draft effect: add version chain, review trigger, dispute and successor rules.
Record `revalidation_triggers`: model/provider change, prompt or decoding
change, batching/voting change, artifact-class shift, new hard condition,
adverse incident, and elapsed review period. A judge-protocol change
invalidates calibration even when the rubric version is unchanged.

Keep the two feedback loops separate. The **performer loop** consumes the
decision rationale to revise failed work and to repeat the load-bearing
choices behind passing work. The **author loop** consumes outcomes, disputes,
and discovered loopholes to create the next pack version. A new insight from
an assessment is a pack-revision candidate, never a retroactive criterion for
the assessment that surfaced it.

Confirmation/stop: no silent in-place activation of a changed standard or a
changed judge protocol, and no retroactive failure rationale.

### Step 12: Final read-back

Ask: "Is this the standard you will stand behind? Does its rationale
contract tell a worker how to revise a failure and how to learn from a pass?
What remains unknown or contested? What would change your mind?"

Draft effect: produce the final draft, open-questions list, rationale
contract, and approval status.

Confirmation/stop: final checkpoint — approve draft, request changes, or
stop. The skill never activates it.

### Step 13: Render the draft

For a non-analytic run, call `lisp_eval` with `RUBRIC-EMIT-1` (env:
`domain_receipt`, `draft_receipt`, `compose_receipt`). For an analytic run,
call `RUBRIC-ANALYTIC-EMIT-1` after `RUBRIC-ELICIT-1 = done`, with this
complete environment:

```json
{
  "domain_receipt": <receipt from RUBRIC-DOMAIN-1>,
  "draft_receipt": <receipt from RUBRIC-DRAFT-1>,
  "compose_receipt": <receipt from RUBRIC-COMPOSE-1>,
  "analytic_receipt": <receipt from RUBRIC-ANALYTIC-1>,
  "descriptors": <the same descriptor array that will be passed to the draft render>
}
```

Only when the selected gate returns `emit = true`, call `render_template` with
template_ref `elicit-rubric/draft` and the complete copyable context below.
The analytic gate recomputes `descriptor_signature` from `descriptors` and
blocks a receipt from an earlier or different array
(`analytic_receipt_descriptor_mismatch`).
The render is deterministic; it does not call a model and does not create a
board. Receipts are passed by value from the gates that produced them, never
retyped. An analytic run passes the descriptor array in
`analytic_descriptors`; a non-analytic run passes an empty array. Do not emit a
malformed draft.

### Step 14: Final confirmation and closure

The named user/expert approves the draft for the next step, requests changes,
or stops. No approval means no board and no activation. The skill stops at
`draft` or `approved_for_draft_board`; it never sets `active`.

### Step 15: Apply a validated pack (separate from drafting)

This step is the handoff contract for a separately approved evaluation
process. It does not activate a judge and is not part of draft construction.

1. Run `RUBRIC-FINDINGS-1` and `RUBRIC-DECISION-1` over the validated pack
   and the work product. The decision receipt supplies the status and
   blocking state.
2. Assemble the `DecisionRationale` from the expert-authored
   `rationale_guidance`, the findings' evidence, and the decision receipt.
   Do not invent criteria, explanations, or evidence.
3. Call `lisp_eval` with `RUBRIC-RATIONALE-1` (env: `criteria`, `findings`,
   `decision_receipt`, `rationale`, `subject_digest`, `pack_version`). A
   missing or invalid rationale means there is no complete verdict.
4. Only when it returns `status = valid`, call `render_template` with
   template_ref `elicit-rubric/rationale` and the copyable context below.
   The render is deterministic and does not call a model.
5. For a human-mediated or human-managed run, render
   `elicit-rubric/execution` with the `Worksheet` produced by
   `hkask_rubric::Worksheet::from_assessment`. The worksheet shows proposed
   findings for confirmation in human-mediated mode and hides every agent
   verdict in human-managed mode. It never changes the underlying findings.
   For an analytic run, also pass the descriptor array as
   `analytic_descriptors`; the worksheet shows the A+/B metadata beside each
   linked criterion, never an aggregate or automatic verdict.
6. Human closure remains required. The performer loop uses the revision and
   future-work guidance; the author loop turns disputes and loopholes into
   the next pack version, never retroactive criteria.

## Deterministic gates

Read `gate-docs.md` for the environment contracts and decision precedence,
and `gates.md` for the forms and receipts. The gates are deterministic
checks over evidence; they do not prove domain validity, semantic fit, or
legal acceptance authority.

## Data contracts

Read `data-contracts.md` for the full record shapes. The load-bearing
contracts are `DomainProfile`, `Criterion`, `AnalyticDescriptor` (authoring-
only), `DecisionRule`, `Finding`, `DecisionRationale`, `CriterionRationale`,
`CalibrationRecord`, and `ValidationRecord`; `RubricPack` binds them to a
versioned scope and author.

## Draft-board construction

Read `board-spec.md`. A board is a draft review surface only, never an
assessment or an enforcement substrate, and it requires separate explicit
approval.

## Outputs

1. Structured rubric draft (Markdown plus typed JSON), including the
   `DomainProfile`, `ValidationRecord`, per-criterion `rationale_guidance`,
   and the decision-rationale contract.
2. Draft-board specification; a board only if separately approved.
3. Gate forms and their receipts, including `RUBRIC-DOMAIN-1` and
   `RUBRIC-RATIONALE-1`.
4. Calibration/meta-evaluation plan, independent-validation record with
   validity claims and the rationale revision test, and measured results, if
   any.
5. Optional-probe register: which Fermi/EQM prompts were used, accepted,
   rejected, or removed for negative transfer.
6. Open questions, unknowns, disagreements, standard-setting record, and
   revision/dispute policy.
7. A design/implementation report: criteria count, scale rationale, creation
   source, elicitation methods, training, feedback, frequency of use,
   technology, validation outcomes, limitations, and revision history.
8. Status `draft` or `approved_for_draft_board` — never `active`.
9. When a validated pack is applied: the `DecisionRationale`, its gate
   receipt, and the rendered rationale report. A missing or invalid
   rationale is not a complete verdict.
10. For an analytic run: the optional descriptor array, the
    `RUBRIC-ANALYTIC-1` receipt, expert wording dispositions, and the
    `RUBRIC-ANALYTIC-EMIT-1` receipt. These are part of the draft evidence,
    not a second pack, score, or approval.

## Stop conditions

- **Success:** domain profile valid; scope bounded; criteria atomic and typed;
  hard conditions, evidence, authority, and decision rule confirmed;
  calibration and independent-validation plans accepted; user approves the
  draft.
- **Budget exhausted:** three elicitation passes or two calibration rounds;
  return the incomplete draft with named gaps.
- **Diminishing returns (P-region stop):** a pass produces no new criteria or
  corrections; return the draft rather than spending another pass.
- **Persistent disagreement:** mark the criterion contested and human-only.
- **Scope expansion:** split into separate packs.
- **Domain mismatch:** the profile names the wrong artifact class, ontology,
  or reference class; return to the expert. No gate can certify the mismatch
  away.
- **Negative transfer:** Fermi branches are artificial or an EQM prompt
  conflicts with the standard; remove the probe and record the result.
- **Unsupported semantics:** conditional, sequential, or disjunctive
  acceptance cannot be represented without an opaque omnibus predicate;
  require a native extension or human-only assessment.
- **Standard-setting gap:** a non-null threshold lacks its method,
  borderline evidence, panel, consequences, or decision-consistency record;
  return the draft with the gap named rather than presenting the threshold as
  validated.
- **Validation gap:** validity claims are missing or contested, the rationale
  revision test has not passed, or a `pinned_ai_judge` lacks its
  protocol/meta-evaluation report; the judge remains advisory and activation
  is blocked.
- **Rationale gap:** a decision lacks its evidence-linked rationale, or the
  rationale introduces a criterion absent from the frozen pack; the verdict is
  incomplete and settlement is blocked.
- **User termination or missing expert:** return the partial draft and
  unknowns.
- **Never:** activate automated judging without calibration and independent
  domain validation, treat silence as approval, or settle on a verdict without
  its rationale.

## Registry Templates

The renderers are `kask/registry/templates/elicit-rubric/draft.j2`,
`interview-step.j2`, `rationale.j2`, `execution.j2`, and
`wording-screen.j2`. They own presentation of the standard-setting record,
criterion provenance, validity claims, calibration protocol, reporting
section, draft-only board specification, validated assessment rationale, and
analytic-descriptor elicitation/review; `SKILL.md` does not duplicate that
rendering logic.

| Template | Purpose |
|----------|---------|
| `draft.j2` | Render the confirmed DomainProfile, rubric pack, criteria, decision rule, evidence/authority matrix, decision-rationale contract, independent-validation status, optional-probe register, unknowns, gate receipts, calibration status/plan, and draft-only board specification as a reviewable Markdown artifact. Deterministic; no model call and no board creation. |
| `interview-step.j2` | Render the current elicitation step's questions, required output fields, and stop conditions for standard setting, provenance, and validation. Deterministic; no model call. |
| `rationale.j2` | Render a validated `DecisionRationale` as the assessment-rationale report: decision status, blocking reasons, per-criterion explanations and guidance, future-work guidance, confidence basis, residual unknowns, assumptions, advisory flags, and human closure. Deterministic; no model call and no verdict computation. |
| `execution.j2` | Render a stage-aware execution worksheet from `hkask_rubric::Worksheet`: automated findings and deferrals, human-mediated proposals for confirmation, or a blank human-managed worksheet. Deterministic; no model call and no verdict computation. |
| `wording-screen.j2` | Normalize case and punctuation in analytic descriptors and surface candidate vague/ambiguous terms and normalized A+/B identity collisions for expert review. Deterministic; no model call and no verdict. |


For every copyable context in this section, write the JSON object document to a UTF-8 file and pass its path as `context_path`, or pass the complete JSON text string encoding the same object as `context`.

Copyable context document for `elicit-rubric/draft`:

```json
{
  "pack": {"id": "<pack id>", "version": "<version>", "scope": "<scope>", "author": "<named expert>", "domain_profile_ref": "<domain id>@<profile version>", "acceptance_authority": null, "status": "draft"},
  "domain_profile": {},
  "validation_record": null,
  "optional_probes": {"fermi_questions": false, "eqm_meta_prompts": [], "probe_register": []},
  "criteria": [],
  "decision_rule": {"threshold": null, "standard_setting": null, "human_closure_required": true},
  "unknowns": [],
  "calibration": null,
  "gate_receipts": {"domain": {}, "draft": {}, "compose": {}, "findings": null, "decision": null, "rationale": null, "emit": null, "activation": null, "analytic": null},
  "analytic_descriptors": []
}
```

For an analytic run, `analytic_descriptors` is the descriptor array from
Step 6 (the full descriptor shape is given there); for a non-analytic run it
is empty.

Copyable `render_template` context for `elicit-rubric/interview-step`:

```json
{
  "step": "standard_setting|provenance|validation|analytic_descriptors",
  "domain_profile": {},
  "criteria": [],
  "decision_rule": {"threshold": null, "standard_setting": null, "human_closure_required": true},
  "unknowns": [],
  "descriptors": []
}
```

`descriptors` is the optional analytic batch from Step 6; it is empty for the
other steps. Copyable `render_template` context for
`elicit-rubric/wording-screen`:

```json
{
  "descriptors": [<the 1–7 descriptor objects from Step 6>]
}
```

Copyable `render_template` context for `elicit-rubric/rationale`:

```json
{
  "pack": {"id": "<pack id>", "version": "<version>"},
  "subject_uri": "<subject uri>",
  "subject_digest": "<subject digest>",
  "decision_receipt": {"status": "<decision status>", "blocks_selection": false},
  "rationale": {}
}
```

Copyable `render_template` context for `elicit-rubric/execution`:

```json
{
  "pack": {"id": "<pack id>", "version": "<version>"},
  "subject_uri": "<subject uri>",
  "subject_digest": "<subject digest>",
  "worksheet": {"stage": "human_mediated", "reviewer": "<reviewer>", "instructions": "<stage instructions>", "rows": []},
  "analytic_descriptors": []
}
```

For an analytic run, `analytic_descriptors` is the same descriptor array from
Step 6; for a non-analytic run it is empty.

`optional_probes` has the shape:

```json
{
  "fermi_questions": false,
  "eqm_meta_prompts": ["<marker id used as a question>"],
  "probe_register": [
    {"probe": "<fermi_questions|eqm_meta_prompts>", "outcome": "accepted|rejected|removed", "reason": "<expert decision or negative-transfer evidence>"}
  ]
}
```

`contested` criteria carry their reason in `contested_reason`; the template
renders them with the unknowns rather than hiding them.

## Regression case

Run `bash kask/scripts/check-elicit-rubric-gates.sh`. The wrapper splits the
companion `gates.md` into one temporary `SKILL.md` per gate and runs the
production receipt walker over all of them, including the analytic
`descriptor_signature`, role-conflict, and stale-receipt cases; it removes the
temporary corpus on exit. Run `cargo test -p agent --lib corpus_` for template
rendering and contract coverage, and `cargo test -p agent_skills --lib` for
the shipped-skill invariants. The analytic wording screen is also exercised
through `render_template` on clean, case-variant, punctuation-variant, and
normalized-identical descriptor pairs.

## Constraints

- The core is a domain-neutral container; domain content comes from
  `DomainProfile` and the named expert.
- ResearchRubrics axes are optional prompts, not a universal taxonomy.
- Fermi decomposition and EQM markers are optional, expert-vetoed question
  generators. Do not use predictive-12 scoring outside forecast-rationale
  evaluation, do not import probabilities/Brier scores into weights, and do
  not invent synthetic priors.
- Conditional, sequential, and disjunctive standards require a native
  extension or a disclosed human-only limitation; do not hide them in an
  opaque omnibus gate.
- Structural gates do not prove domain validity. Independent known-answer
  validation and the human decision remain necessary.
- No board creation and no activation without separate explicit approval.
- Do not invent criteria, anchors, weights, evidence rules, or rationale
  guidance from the model's own knowledge.
- When criteria derive from a task request (a benchmark or eval set), run
  `experimental-design`'s `RUBRIC-LEAK-1` answerability screen before
  sealing: a criterion naming an identifier absent from the request is
  implementation-form and must be disclosed as such (`named_human`
  authority) or rewritten in the request's terms. Expert-authored criteria
  are not exempt from disclosure — an undisclosed implementation-form
  criterion measures the rubric author's choices, not the stated
  requirement.
- Do not rewrite expert criteria into longer model-written prose.
- Do not present ResearchRubrics axes, EQM markers, Fermi branches, or any
  other framework as a universal domain taxonomy.
- Do not use EQM scores as criteria or call `market_score_rationale` for
  non-forecast artifacts.
- Do not import probabilities, Brier scores, or synthetic base rates into
  rubric weights.
- Do not create or activate a board, rubric, or judge without explicit
  approval.
- Do not treat a board's workflow status as a satisfaction verdict.
- Do not treat agreement among experts, validators, or judges as proof of
  validity.
- Do not claim native support for conditional, sequential, or disjunctive
  standards that require semantics the core does not have.
- Do not perform unattended closure, settlement, or payment.
- Do not replace the experiment machinery for comparative experiments.
- `core_version_expected` is the literal `"1.0.0"`; initial profiles carry
  `core_version: "1.0.0"`.
- Pack requires `domain_profile_ref`.
- Criterion supports `contested` and `contested_reason`.
- `optional_probes` has `fermi_questions`, `eqm_meta_prompts`, and
  `probe_register`.
- `Criterion` requires `source_refs`, `confirmed_by`, `scale_rationale`,
  `rationale_guidance`, and the elicitation provenance fields;
  `RUBRIC-COMPOSE-1` checks leaf coverage and confirmation consistency.
- `AnalyticDescriptor` is an authoring-only view over two binary quality
  criteria. It has 1–7 descriptors per batch, globally unique descriptor ids,
  and expert-confirmed independence and priority. It never creates a second
  pack, score, threshold, pass, approval, or convergence loop.
- `RUBRIC-ANALYTIC-1` checks analytic descriptor structure and links;
  `RUBRIC-ANALYTIC-EMIT-1` gates the analytic render. Non-analytic runs keep
  `RUBRIC-EMIT-1`; `RUBRIC-ELICIT-1` remains the only convergence signal.
- `wording-screen.j2` normalizes case and punctuation and lists candidate
  vague/ambiguous terms. It emits no verdict or count and proves neither
  clarity nor vagueness; the expert resolves every candidate.
- `DecisionRule.standard_setting` is required when `threshold` is non-null.
  A threshold without it is an open standard-setting gap.
- `Criterion.authority` is assessment authority. `RubricPack.acceptance_authority`
  is separate and optional; a rubric outcome is never legal acceptance by
  itself.
- `CalibrationRecord.judge_kind` is required. A `pinned_ai_judge` also
  requires `judge_protocol` and `evaluation_report`; five samples are a smoke
  test, not high-stakes validation.
- `ValidationRecord.validity_claims` is required and non-empty. A Boolean
  `known_answer_pass` does not substitute for validity claims.
- `ValidationRecord.rationale_revision_test` must be `passed` for activation.
- `ValidationRecord.human_decision` is `{decision, approver, residual_risk}`;
  activation requires `decision "approved"`. There is no `human_approval`
  input.
- A verdict is incomplete without an evidence-linked rationale for both pass
  and fail. A missing or invalid rationale blocks settlement.
- A rationale must cite the frozen pack's criteria and evidence. It must not
  introduce a criterion that was absent when the work began; new insights
  belong to the next pack version.
- A pass rationale states the confidence basis and residual unknowns. A fail
  rationale states the ordered blocking reasons, the evidence, the required
  change, and the dispute path.
- The performer loop consumes rationale; the author loop consumes outcomes,
  disputes, and loopholes. Never let one silently rewrite the other's record.
- `RUBRIC-DOMAIN-1` takes `profile`, `core_version_expected`, and
  `expected_profile_ref`.
- `RUBRIC-COMPOSE-1` takes `profile` and `criteria`; `RUBRIC-EMIT-1` takes
  the three structural receipts and gates rendering.
- `RUBRIC-RATIONALE-1` takes `criteria`, `findings`, `decision_receipt`,
  `rationale`, `subject_digest`, and `pack_version`.
- `RUBRIC-ACTIVATE-1` takes `draft_valid`, `domain_valid`, `pack_version`,
  `profile_domain`, `calibration`, `validation`, and `open_unknowns`.
- A decision is not a complete verdict until `RUBRIC-RATIONALE-1` is valid.
  Rationale text must be evidence-linked and expert-grounded; no
  model-invented explanation or retroactive criterion.
- `rationale.j2` composes only the validated `DecisionRationale`; it does
  not compute a verdict or call a model.
