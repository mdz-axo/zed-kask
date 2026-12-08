# Analytic descriptors — optional method leaf

Companion to `SKILL.md`, `gates.md`, and `data-contracts.md`. This method is
an **authoring view over the existing rubric contract**, not a second rubric
pack, decision rule, or convergence loop. It is used only after domain triage,
real contrastive cases, and expert confirmation are already in place.

## Purpose

An analytic descriptor helps an expert express one bounded quality as two
independently checkable Yes/No propositions in an explicit context:

- `criterion_a_plus` is the more consequential check (`A+`).
- `criterion_b` is the independent check (`B`).

The four qualitative review labels are derived as follows:

| `A+` | `B` | Review label |
|---|---|---|
| Met | Met | Excellent |
| Met | Not met | Achieved |
| Not met | Met | In progress |
| Not met | Not met | Not achieved |

These labels are a **presentation aid, not a score**. They do not create a
total, threshold, pass, approval, or settlement. Each linked criterion keeps
its own authority, evidence rule, finding, mandatory/optional tier, and
rationale. Hard conditions and disqualifiers stay outside this method; a
weighted quality score can never compensate for them.

## D/P routing

| Step | D/P | Oracle or critic | Collapse path |
|---|---|---|---|
| Draft descriptors from confirmed cases | P | Named expert; `RUBRIC-ANALYTIC-1` | Keep as an unknown; never invent a descriptor from the model's knowledge |
| Independence and A+ > B priority checks | P | Named expert confirms both | Mark contested/human-only; do not link the criteria as an analytic pair |
| Descriptor structure, links, and batch bound | D | `RUBRIC-ANALYTIC-1` via `lisp_eval` | Fix the named structural errors before rendering |
| Candidate vague/ambiguous wording screen | D feeding P | `render_template` `elicit-rubric/wording-screen`; expert decides | Rewrite, or record an explicit expert wording review; the finite term list is not a clarity proof |
| Analytic render eligibility | D | `RUBRIC-ANALYTIC-EMIT-1` via `lisp_eval` | Repair the invalid receipt or descriptor mismatch; do not render an analytic draft |
| Overall convergence | D | Existing `RUBRIC-ELICIT-1` and human closure | Re-enter the step owning the gap; never start a second loop |

## Bounds

- At most **7 descriptors per batch**. This is a local project bound, not a
  published law. More than 7 is a split-or-unknown condition, never silent
  truncation.
- The existing limits of three elicitation passes and two calibration rounds
  still apply. A pass that adds no criteria or corrections stops early.
- One descriptor links exactly two distinct `quality` criteria with `binary`
  scale. A descriptor is not a compound omnibus gate.

## Descriptor shape

```json
{
  "id": "ad1",
  "context": "In all endpoints of the API specification",
  "criterion_a_plus": "The HTTP status is documented",
  "criterion_b": "A recovery hint is included",
  "a_plus_criterion_id": "q1",
  "b_criterion_id": "q2",
  "independence_note": "An endpoint can document status without a recovery hint, and vice versa",
  "independence_confirmed_by": "alice",
  "priority_note": "Missing status is more consequential than a missing recovery hint",
  "priority_confirmed_by": "alice",
  "wording_review_note": "optional expert disposition of a lexical-screen candidate",
  "wording_reviewed_by": "alice"
}
```

`independence_confirmed_by` and `priority_confirmed_by` must equal the named
expert in `profile.recomposition.confirmed_by`. Both linked criteria must have
their own `source_refs`, `confirmed_by`, `elicitation_method`, `case_id`,
`expert_quote`, `scale_rationale`, `anchor_clarity`, `evidence_rule`, and
`rationale_guidance`. Set `elicitation_method` to `analytic_descriptor` on
those criteria.

## Procedure

1. Start from confirmed profile leaves and real good/bad/borderline cases.
   Draft at most seven descriptors in the expert's words.
2. For each descriptor, confirm that `B` can pass while `A+` fails and vice
   versa; then confirm that an `A+`-only result is genuinely preferable to a
   `B`-only result. If either judgment fails, rewrite, split, or mark
   contested. A criterion may be reused only in the same A+/B role across
   descriptors; the gate rejects role conflicts.
3. Link the two binary quality criteria and complete their provenance and
   authority fields. Do not put a hard condition into the analytic pair.
4. Call `render_template` with `elicit-rubric/wording-screen` and the descriptor
   array. The render normalizes case and punctuation and lists candidate vague
   or ambiguous terms plus A+/B strings that become identical after
   normalization. It emits no verdict or count. The expert rewrites each
   candidate or records `wording_review_note` and `wording_reviewed_by`.
5. Call `lisp_eval` with `RUBRIC-ANALYTIC-1` (env: `descriptors`, `criteria`,
   `profile`). Repair every structural error. The receipt's `descriptor_count`
   and `batch_limit` are computed by the gate, not asserted by the model. It
   also carries `descriptor_signature`, a deterministic structural equality
   key over the render-affecting descriptor fields (not a cryptographic
   digest).
6. Continue the existing decision-rule, standard-setting, red-team, validation,
   governance, and read-back steps. Weights, thresholds, and acceptance
   authority are not inherited from the four review labels.
7. For an analytic run, call `RUBRIC-ANALYTIC-EMIT-1` after the existing
   `RUBRIC-ELICIT-1` returns `done`. Pass `domain_receipt`, `draft_receipt`,
   `compose_receipt`, `analytic_receipt`, and the exact `descriptors` array
   that will go to the draft render. The gate recomputes the signature and
   blocks an earlier or different array
   (`analytic_receipt_descriptor_mismatch`). Only its `emit = true` receipt
   authorizes rendering. Non-analytic runs keep using `RUBRIC-EMIT-1`.

## Stop conditions

- No accountable expert, real case, or bounded scope: stop as in `SKILL.md`.
- More than seven descriptors in one batch: split into a later pass or leave
  the excess as explicit unknowns.
- Independence or priority is unresolved: mark the affected criterion
  contested/human-only; do not treat the pair as validated.
- A criterion is A+ in one descriptor and B in another: reconcile the roles
  or split the pack; `RUBRIC-ANALYTIC-1` rejects the conflict.
- A proposed `A+`/`B` check is actually a hard condition or disqualifier:
  move it to Step 4 of `SKILL.md` with its own non-compensatory authority.
  `RUBRIC-ANALYTIC-1` checks the criterion's class label, not its substance;
  the expert must confirm that no hard condition is hidden inside a
  `quality`/`binary` pair.
- A request for an automatic score, approval, board, or AI judge: stop and
  route through the existing separate approval/validation contracts.

## Provenance and limits

Source: Neil, Battaglia & De Vincenzi Zemborain, *Marco metodológico para
el diseño de rúbricas analíticas*, EDUTEC 80 (2022),
DOI `10.21556/edutec.2022.80.2425` — verified 2026-12-08 as open-access
with distribution permitted under attribution and no alteration (research
run `7528e17cd66a5a32`); not yet admitted to `zk-ref-open`, so no entity
ref is claimed. General open companion: Messier (2022), *Rubrics*, UIC
CATE, CC BY-NC 4.0. The integration is a clean-room re-expression; no
contributed HTML/JS or source templates were copied. The operator declared
complete rights to the contributed artifacts on 2026-12-08. See
`references.md`. This method has no independent efficacy evidence here.
