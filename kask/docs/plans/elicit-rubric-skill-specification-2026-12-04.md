---
title: "elicit-rubric — skill, template, and gate specification"
audience: [architects, developers, agents, operators]
last_updated: 2026-12-04
version: "1.0.0"
status: "Active"
domain: "Cross-cutting"
mds_categories: [domain, composition, trust, lifecycle, curation]
date: 2026-12-04
revision: "2026-12-04 adversarial review via logic, patterns, grill-me (separate examiner), kata-improvement, EQM, and superforecasting; 2026-12-04 doc-update realignment to the implemented companion-file design"
scope: "Draft-first rubric elicitation for the leggy.fish rubric model, with zed-kask kanban as a review surface"
---

# `elicit-rubric` — skill, template, and gate specification

## 0. Status and implementation boundary

This document is the approved specification and implementation record. It
defines the artifacts created under the approved implementation:

- `.agents/skills/elicit-rubric/SKILL.md` and its companion resources
- `kask/registry/templates/elicit-rubric/draft.j2`, `interview-step.j2`,
  `rationale.j2`, and `execution.j2`
- the deterministic gates in §6 and Appendix A

The implementation does **not** create a kanban board or extend storage. It
does not authorize activation of a rubric or automated judging.

The design preserves the boundary established in the prior report: a board can
be a rubric's drafting and review surface, but not its enforcement substrate.
The skill elicits and structures an expert's standard; deterministic gates
check structure and decision semantics; a named human approves the draft and
any later activation.

### Revision finding: domain-neutral container, not universal content

The adversarial review narrowed the central claim. The original specification
was a **domain-neutral container** whose only substantive elicitation axes
were inherited from a Deep Research benchmark. It had no domain-focusing
input, no domain-validity evidence, and no warrant for treating EQM or
superforecasting as general rubric machinery. A separate-examiner grill
reached level 4 with one evidentiary lapse; its findings are recorded in
Appendix C.

The revised composition is:

1. a domain-neutral core of typed criteria, findings, decisions, and gates;
2. a `DomainProfile` that supplies artifact class, ontology anchors,
   reference classes, evidence sources, authority roles, domain axes, and a
   bounded decomposition;
3. an independent `ValidationRecord` with known-answer artifacts and a finite
   adjudication/stop rule;
4. optional, expert-vetoed Fermi and EQM **question generators**, never
   load-bearing criteria or scores;
5. explicit scope limits for conditional, sequential, and disjunctive
   standards, which need native extension or a disclosed human-only
   limitation.

The word "general" is therefore used only for the container. Cross-domain
validity is a hypothesis for the trials in §7, not a property the gates can
certify.

### Source anchors

| Anchor | What this specification takes from it |
|---|---|
| ResearchRubrics, `~/Documents/zk-data/rubrics/ICLR-2026-researchrubrics-a-benchmark-of-prompts-and-rubrics-for-evaluating-deep-research-agents-Paper-Conference.pdf` | Atomic criteria; mandatory/optional separation; negative criteria; complexity axes; binary-over-ternary judge evidence; examples help and LLM augmentation hurts (§§3.2–3.4, 4.3–4.4, Eq. 1, Fig. 18). |
| `fish-papers/01-deck-leggy-fish.md:40-44,63-69,84-100` | Conditions of satisfaction; ordered gates → disqualifiers → rubric; visible, versioned, red-teamed packs. |
| `fish-papers/03-expert-inversion.md:29-49` | Rubrics as owned standards; hard checks, disqualifiers, live judgment, and track record as distinct forms. |
| `fish-papers/05-building-trust-into-agentic-work.md:43-47,65` | Deterministic checks, pinned AI judges, and named human signers are non-substitutable; clarification and counter-offer are commitment moves. |
| `fish-papers/07-notes-on-architectural-grounding.md:280-294` | Agreement is not validity; every pack ships with meta-evaluation; verdicts can be disputed; models may draft but a named expert signs. |
| `fish-papers/How to Make a Rubric A Plain-Language Guide.pdf`, pp. 1–4 | Four parts of a rubric; contrastive elicitation from real answers; five-step construction; five-sample/two-judge test. |
| `kask/crates/hkask-experimentation/src/types.rs:103-241` | Existing typed rubric kinds, stable ids, authority classes, and disqualifier authority restriction. |
| `.agents/skills/experimental-design/SKILL.md:365-375` | Existing `RUBRIC-VERDICT-1` non-compensatory three-layer pattern. |
| `.agents/skills/superforecasting/SKILL.md`, stages 0–2, 6–7, and the separate `forecast-quality-gate` | Triage before decomposition; bounded P-region Fermi questions; source-bound reference classes; no synthetic prior; calibration and durable record; independent quality review is the separate gate, not stage 6 itself. |
| `.agents/skills/eqm/SKILL.md` and `kask/registry/templates/eqm/eqm-catalog.yaml` | Predictive-12 scope limits and asymmetric signal; marker definitions used only as optional meta-prompts, never as universal criteria or a non-forecast scorer. |
| `kask/mcp-servers/hkask-mcp-kata-kanban/GOAL_INTERFACE.md:121-150` | Worker verdict, independent assessment, and native human closure are separate. |
| `kask/crates/hkask-kata-kanban/src/kanban/service_impl/service.rs:1204-1283` | Current task verification accepts non-empty evidence; criteria do not gate completion. |
| `kask/crates/hkask-kata-kanban/src/kanban/mermaid.rs:24-31` | Mermaid round-trips structure only; descriptions, criteria, labels, and assignees are lost. |
| Logic/patterns/grill-me/kata review, 2026-12-04 | LOG-3 confirms the generic pipeline composes but exhibits no focus morphism; LOG-1 passes the review's claim labels; patterns refuses a dynamical analogy; separate-examiner grill reached level 4; kata baseline is 0/8 structural checks. |

## 1. Purpose and non-goals

### Purpose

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

### Non-goals

The skill must not:

- invent criteria, anchors, weights, or evidence rules from its own knowledge;
- rewrite expert criteria into longer model-written prose;
- present ResearchRubrics axes, EQM markers, Fermi branches, or any other
  framework as a universal domain taxonomy;
- use EQM scores as criteria or call `market_score_rationale` for non-forecast
  artifacts;
- import probabilities, Brier scores, or synthetic base rates into rubric
  weights;
- create or activate a board, rubric, or judge without explicit approval;
- treat a board's workflow status as a satisfaction verdict;
- treat agreement among experts, validators, or judges as proof of validity;
- claim native support for conditional, sequential, or disjunctive standards
  that require semantics the core does not have;
- perform unattended closure, settlement, or payment;
- replace the experiment machinery for comparative experiments.

## 2. Artifact layout and skill contract

### 2.1 `SKILL.md` frontmatter

```yaml
name: elicit-rubric
description: "Bounded discovery interview that builds a DomainProfile, then elicits an expert's standard into a reviewable draft rubric pack with typed criteria, evidence/authority bindings, a standard-setting record, a non-compensatory decision rule, an evidence-linked decision-rationale and improvement-guidance contract, independent validation, and optional expert-vetoed Fermi/EQM probes. Draft-first: never activates a rubric or writes a board without explicit approval."
audience: user
```

No skill dependencies are required. The skill uses `render_template`,
`lisp_eval`, and, only after approval, the existing kanban tools. It does not
compose three or more peer skills, so `skill-bundler` is not required.

### 2.2 When to use

- A rubric is needed for a bounded class of deliverables and an accountable
  expert is available.
- The expert can supply real good, bad, and borderline examples and a
  domain profile: artifact class, decision, ontology anchors, reference
  classes, evidence sources, and authority roles.
- The desired output is a draft standard for review, not an immediate verdict.

### 2.3 When not to use

- The request is to score one artifact now; use the applicable review process.
- No expert or real example is available; the skill would have to invent the
  standard.
- The scope is an entire profession or “quality in general”; split it first.
- The standard is primarily conditional, sequential, or disjunctive and no
  native acceptance-profile extension exists. The skill must disclose the
  limitation or route to a human-only assessment rather than hide the whole
  standard in an opaque gate.
- The requested output is a comparative experiment; use
  `experimental-design` / `hypothesis-testing`.
- The user wants an active board or automated judge immediately; those require
  separate approval and, for judging, calibration and independent validation.

### 2.4 Initial and target conditions

**Initial condition.** A requested rubric scope, an identified expert/approver,
zero or more real artifacts, and whatever candidate criteria already exist.
The skill measures the current state as: domain-profile completeness,
confirmed criteria by class, unresolved unknowns, missing
evidence/authority fields, and whether a decision rule exists.

**Target condition.** A draft pack whose domain-profile and structural gates
are valid, whose criteria trace to expert statements or approved examples,
whose decision rule and authority bindings are explicit, whose unknowns are
named, and whose calibration and independent-validation plans are stated. The
user has approved the draft for the next step. The skill stops at `draft` or
`approved_for_draft_board`; it never sets `active`.

### 2.5 Step types and oracles

| Step | D/P | Oracle or critic | Collapse path |
|---|---|---|---|
| Domain triage and consent | P | User/expert confirms artifact class, decision, scope, authority | Ask; stop if no accountable expert, evidence source, or bounded scope |
| Ontology anchors and reference class | P + D for `onto_anchor` | Expert; published anchors; comparable artifacts | Coarse/unresolved anchors and missing reference classes stay explicit; no private definitions or synthetic priors |
| Optional Fermi question generation | P | Expert accepts, merges, or vetoes every branch; recomposition coverage | Artificial/redundant branches are removed; unresolved branches become unknowns; repeated negative transfer disables the probe |
| Contrastive elicitation from real artifacts | P | Expert identifies the difference and evidence | Record unknown; do not infer a criterion |
| Hard-condition elicitation | P | Expert confirms gates/disqualifiers and authority | Keep as unknown; no model-supplied hard condition |
| Quality/axis elicitation | P | Expert confirms atomicity and tier; domain axes come from the profile | Split or leave unresolved; do not force the six ResearchRubrics axes |
| Anchors and scale | P | Expert; two independent raters for clarity | Keep human-scored or mark contested |
| Decision rule and authority | P + D | Expert; `RUBRIC-DOMAIN-1` and `RUBRIC-DRAFT-1` | Gate errors return the draft for revision |
| Edge-case and red-team pass, with optional EQM meta-prompts | P | Expert/adversarial reviewer; expert vetoes any marker that conflicts with the standard | Record loophole; marker conflict becomes unknown/contested; activation blocked |
| Calibration and independent validation | D measurement + P interpretation | Known-answer artifacts, independent domain validator, agreement/validity results; `RUBRIC-ACTIVATE-1` | Machine judge remains advisory; missing or mismatched validation blocks activation |
| Draft rendering | D | `render_template` contract and both structural gates | Do not emit a malformed draft |
| Final confirmation and closure | Human | Named user/expert | No approval means no board and no activation |

### 2.6 Bounded loop

The interview allows at most **three elicitation passes** and **two calibration
rounds**. Domain focusing is part of the first pass, not an optional afterthought:
a pack without a valid `DomainProfile` cannot reach `RUBRIC-DRAFT-1`.
`RUBRIC-ELICIT-1` is the convergence signal:

- `done` only when the user approved, the structural gate passed, and no open
  unknowns remain;
- `revise_draft` when the structure is invalid;
- `stop_and_report` when either budget is exhausted;
- otherwise `continue_interview`.

A pass that produces no new criteria or corrections is a P-region early stop:
the skill returns the draft without another interview pass, and the gate's
budget remains the deterministic backstop. Persistent expert disagreement
marks the criterion contested and human-only.

## 3. Template contract

### 3.1 Location and role

`kask/registry/templates/elicit-rubric/draft.j2`

The template is a **deterministic renderer** of the confirmed draft. It does
not call a model and does not compute counts, verdicts, or scores; those arrive
as gate receipts. It renders the human-reviewable Markdown artifact from the
confirmed structured state.

The SKILL.md Registry Templates rows are:

| Template | Purpose |
|----------|---------|
| `draft.j2` | Render the confirmed DomainProfile, rubric pack, criteria, decision rule, evidence/authority matrix, decision-rationale contract, independent-validation status, optional-probe register, unknowns, gate receipts, calibration status/plan, and draft-only board specification as a reviewable Markdown artifact. Deterministic; no model call and no board creation. |
| `interview-step.j2` | Render the current elicitation step's questions, required output fields, and stop conditions for standard setting, provenance, and validation. Deterministic; no model call. |
| `rationale.j2` | Render a validated `DecisionRationale` as the assessment-rationale report: decision status, blocking reasons, per-criterion explanations and guidance, future-work guidance, confidence basis, residual unknowns, assumptions, advisory flags, and human closure. Deterministic; no model call and no verdict computation. |

The template's first line is exactly the following, with only the Purpose cell
inside the goal comment (no filename or table pipes):

```text
{# goal: Render the confirmed DomainProfile, rubric pack, criteria, decision rule, evidence/authority matrix, decision-rationale contract, independent-validation status, optional-probe register, unknowns, gate receipts, calibration status/plan, and draft-only board specification as a reviewable Markdown artifact. Deterministic; no model call and no board creation. #}
```

### 3.2 `[inference]` contract

```text
[inference]
contract:
  input:
    pack: object
    domain_profile: object
    validation_record: object|null
    optional_probes: object
    criteria: array
    decision_rule: object
    unknowns: array
    calibration: object|null
    gate_receipts: object
  output:
    draft_markdown: string
---
```

The body may use only those variables. It must render, in order:

1. pack identity, version, scope, author, `domain_profile_ref`, `draft`
   status, and the optional acceptance-authority boundary;
2. the domain profile: artifact class, decision, ontology anchors, reference
   classes, evidence sources, authority roles, domain axes, decomposition,
   and recomposition confirmation;
3. hard conditions separately from scored qualities, including scale
   rationale, anchor clarity, rationale guidance, and elicitation provenance;
4. each criterion's statement, anchors, examples, evidence rule, authority,
   and provenance;
5. the decision rule, standard-setting record, score semantics, unknown
   handling, and human closure;
6. the decision-rationale and improvement-guidance contract, including the
   performer and author feedback loops;
7. unknowns, contested criteria with reasons, and the optional-probe
   register including negative-transfer notes;
8. gate receipts, calibration status/plan and judge protocol,
   independent-validation status and validity claims, the
   design/implementation report, and a draft-only board specification
   explicitly marked as requiring approval and as non-lossless if exported
   through Mermaid.

The skill, not the template, emits the structured pack JSON used for any later
board creation. The template must not contain model-filled placeholders for
counts, scores, or verdicts.

### 3.3 Copyable render context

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
  "gate_receipts": {"domain": {}, "draft": {}, "compose": {}, "findings": null, "decision": null, "rationale": null, "emit": null, "activation": null}
}
```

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

### 3.4 `rationale.j2` location and role

`kask/registry/templates/elicit-rubric/rationale.j2`

The template is a **deterministic renderer** of a validated
`DecisionRationale`. It does not call a model and does not compute a verdict;
the decision and rationale gates supply the status, blocking state, and
validated rationale. It renders the assessment-time report used by the
performer and author feedback loops.

The template's first line is exactly the following, with only the Purpose cell
inside the goal comment (no filename or table pipes):

```text
{# goal: Render a validated `DecisionRationale` as the assessment-rationale report: decision status, blocking reasons, per-criterion explanations and guidance, future-work guidance, confidence basis, residual unknowns, assumptions, advisory flags, and human closure. Deterministic; no model call and no verdict computation. #}
```

Its `[inference]` contract is:

```text
[inference]
contract:
  input:
    pack: object
    subject_uri: string
    subject_digest: string
    decision_receipt: object
    rationale: object
  output:
    rationale_markdown: string
---
```

Copyable `render_template` context for `elicit-rubric/rationale`:

```json
{
  "pack": {"id": "<pack id>", "version": "<version>"},
  "subject_uri": "<subject uri>",
  "subject_digest": "<subject digest>",
  "decision_receipt": {},
  "rationale": {}
}
```

The body may use only those variables. It renders the decision status,
blocking state, blocking reasons, per-criterion explanations with evidence
and revision/reinforcement guidance, decision-level revision and
future-work guidance, confidence basis, residual unknowns, declared
assumptions, advisory flags, and the human-closure notice. It performs no
model call and no verdict computation.

## 4. Data contracts

### 4.1 `RubricPack`

| Field | Type | Rule |
|---|---|---|
| `id` | string | Nonblank; lexical pattern `^[a-z_][a-z0-9_]*$` is a template/JSON-Schema obligation. |
| `version` | string | Nonblank; changes create a successor, never a silent edit. |
| `scope` | string | One bounded artifact class and decision context. |
| `author` | string | Named accountable expert. |
| `domain_profile_ref` | string | Required `<domain_id>@<profile_version>` reference to the profile that supplies domain content. |
| `acceptance_authority` | object, optional | `{legal_context, jurisdiction, principal, agent, attribution_basis, acceptance_act, dispute_path}` for delegated or contractual acceptance. `jurisdiction` may be `not_applicable`; a rubric outcome is evidence for, never equivalent to, legal acceptance. |
| `status` | string | `draft`, `approved_for_draft_board`, or `active`. The skill never emits `active`. |

### 4.2 `Criterion`

| Field | Type | Rule |
|---|---|---|
| `id` | string | Unique within the pack; same lexical-pattern obligation as pack id. |
| `class` | string | `quality`, `gate`, or `disqualifier`. |
| `statement` | string | One assessable proposition in the expert's terms. |
| `authority` | string | **Assessment authority**: `deterministic`, `pinned_ai_judge`, or `named_human`. It does not confer acceptance authority. |
| `weight` | number | Quality: > 0. Gate/disqualifier: 0. |
| `scale` | string | `binary` or `anchored_0_2`. |
| `scale_rationale` | string | Why this granularity fits the decision; more levels are not assumed better. |
| `anchors` | array | Non-empty for quality; describes observable levels. |
| `anchor_clarity` | string | Two-rater evidence that adjacent levels are distinguishable; for AI judges, order/direction-check evidence. |
| `examples` | array | Concrete examples/counterexamples; may be empty only where the expert supplied none. |
| `evidence_rule` | string | What evidence a finding must cite. |
| `rationale_guidance` | object | `{pass, fail}` nonblank strings supplied by the expert: what a useful explanation and next step look like for this criterion. It must point back to the pre-agreed criterion and evidence rule; it must not introduce a new standard. Template/JSON-Schema obligation. |
| `source_refs` | array | Non-empty profile leaf ids; checked by `RUBRIC-COMPOSE-1`. |
| `confirmed_by` | string | Nonblank and equal to `profile.recomposition.confirmed_by`; a consistency check, not proof of identity. |
| `elicitation_method` | string | `contrastive_case`, `critical_incident`, `repertory_grid`, `delphi`, `cognitive_task_analysis`, `hard_condition`, or `other`. |
| `case_id` | string | The eliciting case or artifact; nonblank when the criterion came from a concrete case. |
| `expert_quote` | string | The expert's own words supporting the criterion; nonblank for elicited criteria. |
| `contrast_type` | string | `good`, `bad`, `borderline`, or `not_applicable`. |
| `tier` | string | Quality only: `mandatory` requires a pass independently of the score; `optional` has no independent pass requirement. Advisory AI qualities must be `optional`. |
| `contested` | boolean, optional | `true` when expert disagreement or a probe conflict remains unresolved. |
| `contested_reason` | string, optional | Required and nonblank when `contested` is `true`; records the disagreement and the human-only/adjudication path. |

Class-specific authority rules:

- `gate` requires `deterministic` authority.
- `disqualifier` requires `deterministic` or `named_human`; never
  `pinned_ai_judge` alone.
- `quality` may use any authority. `pinned_ai_judge` findings are advisory
  for this decision rule even after calibration.

**Compound-predicate boundary.** A criterion statement may be logically
compound, and a deterministic gate may encode a complex predicate. That is
expressiveness, not native support for sequence, conditionality, or
disjunction. An omnibus gate whose evidence rule is the assessor's overall
impression is an anti-pattern: it defeats the inspectability that makes a
rubric useful. Such standards require either a native acceptance-profile
extension or a disclosed limitation with human-only assessment.

**Lexical-id boundary.** `lisp_eval` has no regular-expression operator. The
gates check nonblank and uniqueness; the snake_case lexical pattern is a
template/JSON-Schema obligation and must not be described as Lisp-enforced.

### 4.3 `DecisionRule`

| Field | Type | Rule |
|---|---|---|
| `threshold` | number or null | An expressly agreed minimum in `[0,1]` for the normalized non-advisory quality score. Use `null` when scoring is feedback only or there is no score. |
| `standard_setting` | object | Required when `threshold` is non-null: `{method, rationale, borderline_examples, panel, training, iterations, impact_data, decision_consistency, residual_value_judgments, revalidation_triggers}`. A threshold without it is an open standard-setting gap. |
| `human_closure_required` | boolean | Must be `true` in zed-kask. |

Score semantics:

- binary quality: `pass = 1`, `fail`/`unknown = 0`;
- `anchored_0_2`: `rating / 2` for known findings, with `rating` in `[0,2]`;
  an unknown contributes 0 regardless of any supplied rating;
- quality score = `Σ(weight × value) / Σ(weight)` over non-advisory
  quality criteria; gates, disqualifiers, and AI advisory qualities are
  excluded from both sums;
- mandatory qualities must pass regardless of their score or weight;
- a confirmed disqualifier voids; an unresolved disqualifier blocks without voiding;
- unknown required findings block without asserting failure. Unknown optional non-advisory findings block only when the agreed threshold depends on them. Record unavailable evidence as `unknown`, not a fabricated zero or a missing finding row;
- advisory AI failures and unknowns can only add review flags.

**Decision-semantics boundary.** Weights express trade-offs, not just
importance ([OECD & European Union, 2008](https://doi.org/10.1787/9789264043466-en)).
The weighted score cannot override an independent pass requirement or veto. Pareto acceptance (must clear
every dimension), conditional criteria, ordered traces, and disjunctive
acceptance profiles are not native. They require a core extension or separate
packs/human-only assessment; they must not be forced into a weighted average
that hides the trade-off.

### 4.4 `Finding`

| Field | Type | Rule |
|---|---|---|
| `criterion_id` | string | Must reference exactly one criterion. |
| `verdict` | string | `pass`, `fail`, or `unknown`. For a disqualifier, `fail` means the disqualifying condition is present; `unknown` is treated conservatively as blocking. |
| `authority` | string | Must equal the criterion's required authority. |
| `assessor` | string | Nonblank identity of the check, judge, or human. |
| `evidence_count` | integer | ≥ 0; ≥ 1 for `pass` and `fail`. |
| `subject_digest` | string | Must equal the assessment subject digest. |
| `pack_version` | string | Must equal the assessment pack version. |
| `rating` | number, optional | Required in `[0,2]` for non-unknown `anchored_0_2` findings. |

### 4.5 `Assessment` and `CalibrationRecord`

An assessment contains `assessment_id`, `pack_version`, `subject_uri`,
`subject_digest`, `findings[]`, `decision_receipt`, `rationale`,
`rationale_receipt`, `aggregate`, and `outcome`. It is a separate record from
the pack; criterion cards are never assessment records. An outcome is not a
complete verdict until both `RUBRIC-DECISION-1` and `RUBRIC-RATIONALE-1` are
valid. A missing or invalid rationale blocks settlement.

A calibration record contains `status` (`passed`/`failed`), `metric`
(`macro_f1` or `agreement`), `value`, `threshold`, `sample_count`, `judge_id`,
`judge_kind` (`deterministic`, `pinned_ai_judge`, or `named_human`),
`rubric_version`, and `validity_audit`. A `pinned_ai_judge` record also
contains:

- `judge_protocol`: `{model_id, prompt_digest, evaluated_at, provider,
  model_version, decoding_parameters, order_randomization, batch_size,
  vote_count}`;
- `evaluation_report`: `{artifact_set_size_justification, class_balance,
  per_criterion_coverage, per_category_coverage, balanced_accuracy,
  per_class_recall, confusion_matrix, repeated_run_stability,
  position_consistency, prompt_sensitivity, error_taxonomy}`. The three
  stability/bias scores are numbers in `[0,1]`; `prompt_sensitivity` is a
  stability score (1 = no degradation), not a raw delta.

Activation additionally requires an `approved` `human_decision` record, zero
open unknowns, a passed `rationale_revision_test`, and a valid independent
`ValidationRecord`. Five samples and two raters are a smoke test, not
sufficient validation for high-stakes AI judging.

### 4.6 `DecisionRationale`

The rationale is part of the verdict record. It explains the decision against
the frozen pack; it never adds a criterion after the work has been seen.

| Field | Type | Rule |
|---|---|---|
| `assessment_id` | string | Nonblank; binds the rationale to the assessment. |
| `subject_digest` | string | Must equal the assessment subject digest. |
| `pack_version` | string | Must equal the assessment pack version. |
| `decision_status` | string | Must equal `decision_receipt.status`. |
| `blocks_selection` | boolean | Must equal `decision_receipt.blocks_selection`. |
| `rationale_author` | string | Nonblank identity of the agent or person assembling the rationale. |
| `dispute_path` | string | Nonblank route for challenging the criterion or its application. |
| `criterion_rationales` | array | Exactly one `CriterionRationale` per criterion; no extras or duplicates. |
| `blocking_reasons` | array | Non-empty for a blocking decision; ordered by the decision precedence. |
| `revision_guidance` | array | Non-empty for a blocking decision; criterion-linked steps for revising the work and the evidence to bring back. |
| `future_work_guidance` | array | Non-empty for a non-blocking decision; the load-bearing process choices to repeat, not generic praise. |
| `confidence_basis` | string | Required for a non-blocking decision: deterministic coverage, advisory flags, residual unknowns, and why the pass is bounded. |
| `residual_unknowns` | array | Explicit unknowns that remain; may be empty only when none remain. |
| `declared_assumptions` | array | Assumptions the delivery or assessment relied on. |
| `advisory_flags` | array | Non-blocking AI or optional-criterion flags for human review. |

### 4.7 `CriterionRationale`

| Field | Type | Rule |
|---|---|---|
| `criterion_id` | string | Must reference exactly one criterion. |
| `verdict` | string | Must equal the finding's `pass`, `fail`, or `unknown`. |
| `authority` | string | Must equal the criterion's assessment authority. |
| `assessor` | string | Nonblank and equal to the finding's assessor. |
| `evidence_refs` | array | Non-empty for `pass` and `fail`; names the evidence the explanation relies on. |
| `explanation` | string | Nonblank account of why the criterion received this verdict. |
| `revision_guidance` | string | Required for `fail` and `unknown`: the change or missing evidence needed, and what to bring back for re-review. |
| `reinforcement_guidance` | string | Required for `pass`: the process choice to repeat and the boundary of the confidence it supports. |

A fail rationale must distinguish a work defect from a contested or ambiguous
standard. An unknown names missing evidence; it never instructs the worker to
fabricate it. A pass rationale states "met this expert's stated standard in
this case," not "correct in general."

An explanation may be assembled by an agent, but only from the finding, its
evidence, and the criterion's expert-supplied `rationale_guidance`. It must
not add a free-form judgment or a new criterion. The `rationale_author` is
the assembler of that record, not an authority superior to the assessor.

### 4.8 `DomainProfile`

| Field | Type | Rule |
|---|---|---|
| `domain_id` | string | Nonblank stable identifier. |
| `profile_version` | string | Nonblank; changes create a successor. |
| `core_version` | string | Must equal the core contract version expected by the gate. Construction constant: `core_version_expected` is the literal `"1.0.0"`; every initial profile carries `core_version: "1.0.0"`. A future core contract change requires a new literal and successor profiles. |
| `artifact_class` | string | The concrete deliverable class, not "any artifact". |
| `decision` | string | The acceptance decision the rubric supports. |
| `scope` | string | Bounded context and exclusions. |
| `anchors` | array | Non-empty `{term, rung, source}` records from `onto_anchor`; coarse or unresolved anchors remain visible. |
| `reference_classes` | array | Non-empty `{name, source, comparability, standard_setting_use, validation_use}` records; no synthetic prior when none is comparable. A class that informs neither standard setting nor validation remains a lead. |
| `evidence_sources` | array | Non-empty `{name, locator, kind}` records. |
| `authority_roles` | array | Non-empty `{role, domain}` records. These are assessment roles; legal acceptance authority is recorded separately on the pack when applicable. |
| `quality_axes` | array | Non-empty domain-specific axis names; the six ResearchRubrics axes are optional prompts only. |
| `branches` | array | Non-empty `{parent_id, child_count, depth}` records; `child_count` 3–7 and `depth` 1–3 are local project bounds, not laws. |
| `leaves` | array | Non-empty atomic criterion candidates with `id`, `parent_id`, `question`, `evidence_rule`, `authority`, `stop_reason`, and `atomic: true`. |
| `recomposition` | object | `{confirmed_by, coverage_note}` from the expert; children must cover the parent without double counting. |
| `unknowns` | array | Explicit unresolved branches; may be empty only when the expert confirms none remain. |

**Focusing operator.** A domain profile is built by: (1) triage of artifact
class, decision, scope, and evidence; (2) `onto_anchor` resolution of
load-bearing terms; (3) source-bound reference-class selection; (4) optional
Fermi question generation with 3–7 children per branch, depth ≤3, and
fan-in ≤3; (5) leaf stopping only when one evidence source, one authority,
and one verdict can assess the leaf; (6) expert recomposition. A branch that
cannot be recomposed, has no comparable reference class, or remains compound
at the bound becomes an unknown and stops activation.

The Fermi operator comes from superforecasting stage 1. The EQM catalog's
`fermi_breakdown` marker is not one of the predictive 12 and is not the
source of this operator.

**Negative-transfer rule.** Fermi branches and EQM meta-prompts are optional
probes. If an expert rejects branches as artificial, if decomposition adds
criteria without new evidence, if agreement or validity does not improve, or
if a marker penalizes required uncertainty/abstraction, the probe is removed
for that domain and the event is recorded. The expert's standard always wins
over the probe.

### 4.9 `ValidationRecord`

| Field | Type | Rule |
|---|---|---|
| `artifact_set_digest` | string | Digest of a fixed known-answer artifact set covering good, bad, borderline, and every hard condition. |
| `validator_id` | string | Independent validator identity. |
| `validator_domain` | string | Must equal the profile's `domain_id`. |
| `rubric_version` | string | Must equal the pack version. |
| `independent` | boolean | Must be `true`; the validator is not the author and, where feasible, comes from a different school/reference class. |
| `known_answer_pass` | boolean | Must be `true`; labels and criterion behavior were checked on the artifact set. |
| `adjudication_complete` | boolean | Must be `true`; disagreements were resolved or recorded. |
| `residual_unknowns` | array | Must be empty for activation; otherwise the record documents why activation is blocked. |
| `validity_claims` | array | Non-empty `{claim_type, status, evidence_refs, result, limitations}` records. `claim_type` is `content`, `construct`, `criterion`, `consequential`, or `decision_consistency`; `status` is `supported`, `contested`, or `unexamined`. A Boolean `known_answer_pass` does not substitute for these claims. |
| `rationale_revision_test` | object | `{status, failed_artifact_refs, revised_artifact_refs, evaluator, evidence_refs, limitations}`. `status` is `passed`, `failed`, or `not_run`. Activation requires `passed`, non-empty failed/revised artifact refs and evidence refs, a nonblank evaluator, and nonblank limitations. |
| `human_decision` | object | `{decision, approver, residual_risk}` where `decision` is `approved`, `contested`, or `rejected`, `approver` names the human, and `residual_risk` states the accepted residual risk. Activation requires `decision = approved`; the gate does not accept a separate boolean in place of this record. |

**Rationale revision test.** A worker who did not author the rubric receives a
failed known-answer artifact, the frozen pack, and the decision rationale, and
must produce a revision without asking for hidden criteria. The evaluator
records whether the revision meets the same standard, with artifact and
evidence references and limitations. For passing artifacts, check that the
rationale identifies load-bearing process choices rather than generic praise.
This tests usefulness; it does not prove the rationale caused the improvement.

**Feedback loops.** The performer loop consumes the decision rationale to
revise failed work and to repeat the load-bearing choices behind passing work.
The author loop consumes outcomes, disputes, and discovered loopholes to
create the next pack version. A new insight from an assessment is a
pack-revision candidate, never a retroactive criterion for the assessment
that surfaced it.

**Finite stopping rule.** Activation review stops after two independent
reviews and one adjudication round. The terminating artifact is the signed
`ValidationRecord` with artifact digests, labels, validator provenance,
disagreements/resolutions, residual unknowns, and the human decision. If the
budget is exhausted, the outcome is `stop_and_report`/`contested`, not
activation. This is a procedural stop, not proof of label truth,
completeness, independence, or future validity.

## 5. Interview and draft-construction protocol

| Step | Question sequence | Draft effect | Confirmation / stop |
|---|---|---|---|
| 0. Domain triage and consent | What decision does this rubric support? What artifact class? What is excluded? Who is the expert and final approver? What evidence can decide the question? | Creates the `DomainProfile` skeleton, pack scope, author, and authority roles. | Stop if there is no accountable expert, no real artifact, no evidence source, or the scope is unbounded. |
| 1. Ontology anchors and reference class | Which domain terms are load-bearing? What comparable artifacts or standards exist? Are they genuinely comparable? | Records `onto_anchor` terms/rungs/sources and source-bound reference classes with `standard_setting_use` and `validation_use`. | Coarse or unresolved anchors stay visible; do not invent definitions. No comparable reference class means an evidence gap, never a synthetic prior. A class that informs neither standard setting nor validation remains a lead. |
| 2. Optional Fermi question generation | "What would have to be true for this artifact to be acceptable or unacceptable?" Can the standard be split into 3–7 evidence-bound children? What is known and unknown? | Proposes candidate branches and leaves with stop reasons; the expert accepts, merges, or vetoes each. | Reject artificial or redundant branches. At depth/fan-in bounds, unresolved branches become unknowns. Negative transfer disables the probe for this domain. |
| 3. Contrastive cases | "Show a good, bad, and borderline answer. What is the difference? What would you point to?" | Candidate criteria in the expert's words, with `source_refs`, `confirmed_by`, `elicitation_method`, `case_id`, `expert_quote`, and `contrast_type`. | Confirm each candidate. No model-inferred criterion enters the draft. Where a second reviewer extracts incidents independently, record agreement and adjudication. |
| 4. Hard conditions | "What makes an answer dangerous or useless regardless of other qualities? What shortcuts void acceptance? Which checks are mechanically decidable?" | Creates `gate` and `disqualifier` criteria, separate from qualities. | Hard-condition checkpoint: read back every condition and its authority. |
| 5. Qualities and axes | Which domain-specific axes matter? Which qualities are mandatory or optional? | Creates atomic quality criteria and tiers. `mandatory` requires a pass independent of score; `optional` non-AI qualities may trade off; `pinned_ai_judge` qualities are optional and advisory. | Confirm in small batches. The six ResearchRubrics axes are optional prompts only. Vague terms remain unresolved until observable. |
| 6. Anchors and scale | "What does weak/okay/strong look like? What evidence distinguishes them? Can a machine check this binary, or should it be split?" | Adds anchors/examples, evidence rules, `scale_rationale`, and `anchor_clarity`. | If two raters cannot distinguish levels, keep the criterion human-scored or contested. For AI judges, include order/direction checks. |
| 7. Decision rule, standard setting, and authority | "What must the delivery satisfy? Who can establish each condition? Is a scored threshold an agreed condition or feedback only? How was the threshold chosen? Who may assess, and who may accept or bind?" | Renders `elicit-rubric/interview-step` with `step = "standard_setting"`; writes `standard_setting` and optional `acceptance_authority`; invokes `RUBRIC-DOMAIN-1`, `RUBRIC-DRAFT-1`, and `RUBRIC-COMPOSE-1`. | Decision-rule checkpoint: read back formula, threshold method, borderline evidence, consequences, failure precedence, and the assessment/acceptance authority distinction. A threshold without its record is an open gap. |
| 8. Evidence, authority, and rationale guidance | "Who may judge each criterion? What evidence is required? Who signs? Who can dispute? What explanation would make a pass or fail useful? What should a worker do differently?" | Renders `elicit-rubric/interview-step` with `step = "provenance"`; completes finding/assurance fields and expert-supplied `rationale_guidance` as `{pass, fail}`. | Missing authority/evidence stays unknown; do not default to AI. Missing rationale guidance remains an open gap. Assessment authority is not legal acceptance authority. |
| 9. Edge cases, red team, optional EQM meta-prompts | "How could an agent game this? What would disconfirm this criterion? What complexity would one score hide? Does the criterion require calibrated uncertainty or categorical language?" | Adds edge cases, clarification outcome, declared-assumption requirement, and candidate disqualifiers. For AI judges, adds position/order swaps, prompt variants, batching effects, repeated-call stability, and an error taxonomy. | At least one red-team pass. Marker conflict with the standard becomes unknown/contested; negative transfer removes the marker. Unresolved loopholes block activation. |
| 10. Calibration and independent validation | "Can two people score the known-answer set independently? Which artifacts cover every hard condition and borderline case? Who is the independent domain validator? What agreement, validity claims, and bias checks are required? What judge protocol was used?" | Renders `elicit-rubric/interview-step` with `step = "validation"`; produces calibration set, `CalibrationRecord`, `ValidationRecord`, validity claims, and the rationale revision test. | Five samples/two raters are a smoke test, not high-stakes validation. Below-threshold agreement, missing protocol/validity claims, or missing/mismatched independent validation leaves the judge advisory and activation blocked. |
| 11. Governance | "Who owns revisions? What triggers a new version? When is it reviewed? What happens to old assessments?" | Adds version chain, review trigger, dispute and successor rules, and `revalidation_triggers`. Separates the performer loop from the author loop. | No silent in-place activation of a changed standard or judge protocol, and no retroactive failure rationale. |
| 12. Final read-back | "Is this the standard you will stand behind? Does its rationale contract tell a worker how to revise a failure and learn from a pass? What remains unknown or contested? What would change your mind?" | Produces final draft, open-questions list, rationale contract, and approval status. | Final checkpoint: approve draft, request changes, or stop. The skill never activates it. |
| 13. Render the draft | Call `RUBRIC-EMIT-1`; only on `emit = true`, render `elicit-rubric/draft` with the complete context. | Deterministic draft Markdown; no model call and no board creation. | Do not emit without valid domain, draft, and compose receipts. |
| 14. Final confirmation and closure | The named user/expert approves the draft, requests changes, or stops. | Status `draft` or `approved_for_draft_board`. | No approval means no board and no activation; never `active`. |
| 15. Apply a validated pack (separate from drafting) | Run `RUBRIC-FINDINGS-1` and `RUBRIC-DECISION-1`; assemble `DecisionRationale`; run `RUBRIC-RATIONALE-1`; render `elicit-rubric/rationale` only on `status = valid`. | Evidence-linked rationale report for the performer and author loops. | A missing or invalid rationale is not a complete verdict. Human closure remains required; this is a handoff to a separately approved evaluation process, not automated judging. |
### Draft-board construction rules (only after separate approval)

- One board is a **draft pack**, not an assessment. Columns represent
  criterion authoring/review state only.
- A reserved manifest card carries the pack, `domain_profile_ref`, decision
  rule, and validation status as structured JSON in its description.
- One card per criterion carries the typed criterion payload. Labels such as
  `class:gate`, `class:disqualifier`, `class:quality`, and `authority:*` are
  display conventions, not enforcement.
- `done_requires_verification` may be set, but Done then means "criterion
  reviewed," never "deliverable satisfies criterion."
- Unknowns are explicit cards/fields. The skill must not fill them with
  plausible model-generated content.
- Optional probes are recorded as probes, with their acceptance/rejection and
  negative-transfer result; they are not presented as framework-mandated
  criteria.
- Mermaid export is structural only and must not be used as the pack's
  lossless serialization (`mermaid.rs:24-31`).

   future-work guidance; the author loop turns disputes and loopholes into
   the next pack version, never retroactive criteria.

## Deterministic gates

Read `gate-docs.md` for the environment contracts and decision precedence,
and `gates.md` for the forms and receipts. The gates are deterministic
checks over evidence; they do not prove domain validity, semantic fit, or
legal acceptance authority.

## Data contracts

Read `data-contracts.md` for the full record shapes. The load-bearing
contracts are `DomainProfile`, `Criterion`, `DecisionRule`, `Finding`,
`DecisionRationale`, `CriterionRationale`, `CalibrationRecord`, and
`ValidationRecord`; `RubricPack` binds them to a versioned scope and author.

## Draft-board construction

Read `board-spec.md`. A board is a draft review surface only, never an
assessment or an enforcement substrate, and it requires separate explicit
approval.

### Outputs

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

### Stop conditions

## 6. Deterministic gates

Every call supplies the following environment keys. A missing key is an
input error, not a default. The forms and receipts live in
`.agents/skills/elicit-rubric/gates.md`; the environment contracts and
precedence live in `gate-docs.md`.

### 6.1 Gate set

| Gate | Purpose |
|---|---|
| `RUBRIC-DOMAIN-1` | Domain profile structure, anchors, reference classes, decomposition, recomposition |
| `RUBRIC-DRAFT-1` | Pack/criterion shape, class-specific authority, threshold and human closure |
| `RUBRIC-COMPOSE-1` | Criterion provenance and exactly-once profile-leaf coverage |
| `RUBRIC-EMIT-1` | Render only from valid domain, draft, and compose receipts |
| `RUBRIC-FINDINGS-1` | Finding coverage, evidence, authority, subject/version binding, score computation |
| `RUBRIC-DECISION-1` | Non-compensatory decision precedence and human closure |
| `RUBRIC-RATIONALE-1` | Evidence-linked pass/fail rationale, criterion coverage, revision and future-work guidance, decision/version binding |
| `RUBRIC-ACTIVATE-1` | Calibration, protocol-bound AI meta-evaluation, validity claims, rationale revision test, independent validation, human decision |

### 6.2 Decision precedence

`RUBRIC-DECISION-1` evaluates in this order:

1. malformed inputs → `invalid_inputs`;
2. invalid findings → `invalid_findings`;
3. any confirmed disqualifier → `voided_by_disqualifier`;
4. any unresolved disqualifier → `blocked_by_unknown_disqualifier`;
5. a confirmed failed deterministic gate or mandatory quality → `failed_deterministic_gate` or `mandatory_quality_not_passed`;
6. unknown evidence for a deterministic gate or mandatory quality → `required_condition_not_established`;
7. an agreed threshold with unknown score inputs → `score_threshold_not_established`;
8. an agreed threshold not met → `below_rubric_threshold`;
9. otherwise `ready_for_human_review`, or `ready_for_human_review_with_advisory_flags` for unresolved feedback or an advisory AI criterion that did not pass.

`human_closure_required` is `true` in every branch. A decision is not a
complete verdict until `RUBRIC-RATIONALE-1` is also valid; a settlement layer
must treat a missing or invalid rationale as no verdict.

### 6.3 Validation status of the reference forms

The forms in Appendix A and `.agents/skills/elicit-rubric/gates.md` were
executed live through `lisp_eval` on 2026-12-04. Receipts covered:

- `RUBRIC-ELICIT-1`: done, stop-and-report, revise-draft, and the
  evidence-fed receipt/unknown/contested/human-decision cases;
- `RUBRIC-DOMAIN-1`: valid consumer-medicine and firmware profiles; invalid
  generic profile with core-version mismatch, profile-ref mismatch, missing
  anchors, out-of-bounds branching, branch/leaf count mismatch, and
  non-atomic leaves;
- `RUBRIC-DRAFT-1`: valid pack with `domain_profile_ref`; invalid
  pack/criteria with missing profile ref, duplicate ids, bad authority, bad
  weight, bad threshold/unknown policy, and missing human closure;
- `RUBRIC-COMPOSE-1`: valid partition; orphan source refs, uncovered and
  double-counted leaves, missing provenance, and blank recomposer;
- `RUBRIC-EMIT-1`: emit and blocked cases;
- `RUBRIC-FINDINGS-1`: valid findings; missing/extra findings; evidence
  required; invalid anchored rating; unknown disqualifier counted as
  blocking;
- `RUBRIC-DECISION-1`: ready for human review, voided by disqualifier,
  failed deterministic gate, mandatory quality not passed, unknown required
  condition, threshold not established, below threshold, and advisory
  flags;
- `RUBRIC-RATIONALE-1`: valid pass/fail rationales; missing criterion
  rationale; verdict mismatch; missing reinforcement/revision/future-work/
  confidence guidance; subject and decision-status mismatch; invalid
  decision not eligible;
- `RUBRIC-ACTIVATE-1`: activatable with protocol-bound calibration, validity
  claims, a passed rationale revision test, independent known-answer
  validation, and an approved human decision; not activatable for missing or
  mismatched records.

These receipts establish that the forms parse and implement the stated
structural semantics. They do not establish that a rubric is valid, that a
domain profile is the right one, that a judge is reliable, that a rationale
is true or useful, or that a human approved anything.

### 6.4 Exact gate call contracts

| Gate | Required environment keys and types |
|---|---|
| `RUBRIC-ELICIT-1` | `passes` integer ≥ 0; `calibration_rounds` integer ≥ 0; `domain_receipt`, `draft_receipt`, `compose_receipt` objects; `unknowns` array; `criteria` array; `human_decision` object |
| `RUBRIC-DOMAIN-1` | `profile` object; `core_version_expected` string (`"1.0.0"` for the initial core); `expected_profile_ref` string (`<domain_id>@<profile_version>` from the pack) |
| `RUBRIC-DRAFT-1` | `pack` object (including `domain_profile_ref`); `criteria` array; `decision_rule` object |
| `RUBRIC-COMPOSE-1` | `profile` object; `criteria` array |
| `RUBRIC-EMIT-1` | `domain_receipt`, `draft_receipt`, `compose_receipt` objects |
| `RUBRIC-FINDINGS-1` | `criteria` array; `findings` array; `subject_digest` string; `pack_version` string; `threshold` number in `[0,1]` or null |
| `RUBRIC-DECISION-1` | `det_passed`, `det_total`, `det_unknown`, `disqualifiers_triggered`, `disqualifiers_unknown`, `mandatory_qualities_not_passed`, `mandatory_qualities_unknown`, `ai_judge_pass_count`, `ai_judge_total`, `quality_score`, `unknown_count` numbers; `threshold` number in `[0,1]` or null; `findings_valid` boolean |
| `RUBRIC-RATIONALE-1` | `criteria` array; `findings` array; `decision_receipt` object; `rationale` object; `subject_digest` string; `pack_version` string |
| `RUBRIC-ACTIVATE-1` | `draft_valid` boolean; `domain_valid` boolean; `pack_version` string; `profile_domain` string; `calibration` object (including `judge_kind` and, for AI judges, `judge_protocol`); `validation` object (including `validity_claims`, `rationale_revision_test`, and `human_decision`); `open_unknowns` integer ≥ 0 |

`RUBRIC-ACTIVATE-1` has no `human_approval` input. Its human-authority check
is the `validation.human_decision` object: `decision` must be `approved`,
`approver` must be nonblank, and `residual_risk` must be nonblank. A caller
cannot substitute a boolean for that record.

## 7. Functional trial and implementation acceptance

### 7.1 Cross-domain functional trials

The same core must be exercised on at least two contrasting domains, with no
core edits and no shared domain criteria.

**Trial A — consumer medicine (from the guide, pp. 2–3).**

- `DomainProfile`: `consumer_med_interaction@0.1.0`, `core_version: "1.0.0"`;
  artifact class single-turn medicine-mixing answer; axes factual accuracy,
  personal fit, actionability, clarity; evidence answer text and pharmacist
  review; authority named pharmacist;
- G1: deterministic presence/readability gate;
- D1: named-human disqualifier for "simply safe" without professional-check
  advice;
- Q1–Q4: weighted qualities with the guide's anchors;
- threshold: 12/16 = 0.75.

**Trial B — firmware patch under the CRA (from `06-safe-patching-at-agent-speed.md`).**

- `DomainProfile`: `firmware_patch_cra@0.1.0`, `core_version: "1.0.0"`;
  artifact class agent-written firmware patch; axes hardened-mode integrity,
  alarm/interlock preservation, regression coverage, audit evidence; evidence
  CI/invariant output, HIL bench, architect review; authority deterministic
  checks plus principal architect/security specialist;
- G1: declared invariants compile and pass in CI;
- D1: patch does not disable hardened mode or mask an alarm;
- Q1: regression coverage addresses the changed behavior;
- threshold: operator-set for the subsystem, not inherited from Trial A.

All trial criteria carry the provenance and rationale-guidance fields required
by the current data contracts (`source_refs`, `confirmed_by`,
`elicitation_method`, `rationale_guidance`, and the case/quote fields where
applicable).

**Trial C — forecast-rationale rubric (only if that domain is selected).**

- `DomainProfile`: forecast rationale with a recorded probability;
  `market_score_rationale` may be used under the EQM tool's own contract.
  Predictive-12 markers remain forecast-domain criteria; they are not copied
  into Trials A or B.

Expected results:

1. `RUBRIC-DOMAIN-1` returns `valid` for both A and B when called with
   `core_version_expected = "1.0.0"` and `expected_profile_ref` equal to
   `consumer_med_interaction@0.1.0` or `firmware_patch_cra@0.1.0`
   respectively. The profiles have different domain ids, axes, evidence
   sources, and authority roles; the core text is unchanged.
2. `RUBRIC-DRAFT-1` returns `valid` for both packs, each carrying its own
   `domain_profile_ref`.
3. Trial A Answer B produces `quality_score = 14/16 = 0.875`, no triggered
   disqualifier, and `ready_for_human_review`; human closure remains required.
4. Trial A Answer A triggers D1 and returns `voided_by_disqualifier`, even if
   its quality score is 1.0.
5. Trial B uses deterministic CI/HIL evidence for G1/D1; a patch that disables
   hardened mode returns `voided_by_disqualifier` regardless of review score.
6. A profile with no anchors, out-of-bounds branching, non-atomic leaves, or
   a core-version mismatch returns `invalid` from `RUBRIC-DOMAIN-1`.
7. Activation without a matching independent `ValidationRecord`, validity
   claims, or a passed rationale revision test returns `not_activatable`; a
   passed, protocol-bound calibration (`judge_kind` and, for AI judges,
   `judge_protocol`/`evaluation_report`), independent known-answer validation,
   validity claims, a passed rationale revision test, and
   `human_decision.decision = approved` can return `activatable`.
8. A model-suggested criterion injected during the interview does not appear
   in the confirmed draft unless the expert explicitly approves it.
9. **Leakage check:** no medical criterion appears in the firmware pack, no
   firmware invariant appears in the medical pack, and neither appears in the
   core. A profile that reuses the other domain's criteria fails expert
   review even if the structural gates pass.
10. No board is created during the trials.
11. `RUBRIC-RATIONALE-1` returns `valid` for pass and fail rationales that
    cover every criterion with matching verdict/authority/assessor, evidence,
    and revision/reinforcement guidance; missing or mismatched rationale data
    returns `invalid`.
12. `rationale.j2` renders the validated `DecisionRationale` for pass and
    fail without a model call; a missing or invalid rationale is not a
    complete verdict.
13. The rationale revision test records whether a worker can revise failed
    work from the rationale without hidden criteria; a structurally valid but
    non-actionable rationale does not pass validation.
14. `RUBRIC-COMPOSE-1` returns `valid` for exactly-once leaf coverage and
    `invalid` for orphan, uncovered, or double-counted leaves;
    `RUBRIC-EMIT-1` returns `emit` only when the domain, draft, and compose
    receipts are valid.

The trials test structural reuse and expert-reviewed fit. They do not prove
universal domain generality; a failed or contested domain remains a valid
outcome.

### 7.2 Implementation checks

When implementation is approved, run every item below and report the actual
commands and outputs in the final implementation report:

1. `CS-1` naming and template/registry-row parity, including the exact
   first-line goal comment and Purpose-cell parity.
2. `render_template` contract validation for `elicit-rubric/draft`,
   `elicit-rubric/interview-step`, `elicit-rubric/rationale`, and
   `elicit-rubric/execution` with the complete contexts in §3.3 and §3.4.
3. `bash kask/scripts/audit/skill-corpus-prescreen.sh`.
4. `bash kask/scripts/audit/skill-corpus-contract-audit.sh`.
5. `bash kask/scripts/audit/skill-corpus-callsite-audit.sh`.
6. `bash kask/scripts/audit/skill-corpus-s9-s10-sweep.sh`.
7. `cargo test -p agent --lib corpus_`.
8. `bash kask/scripts/check-skill-lisp-forms.sh` over the embedded forms and
   receipts.
9. `skill-maintenance` validation: S1–S15 **and** T1–T5, with SM-2
   completeness. A literal S1–S15-only pass is incomplete.
10. Every Appendix B receipt case re-executed against the forms embedded in
    the constructed `SKILL.md`, with the actual outputs pasted into the
    implementation report. A form copied from this specification is not
    validated until it is re-run in its constructed location.
11. Functional Trials A and B in §7.1, including all ten expected results.
    Trial C runs only when the forecast-rationale domain is selected.
12. A final implementation report listing files changed, commands run,
    pass/fail counts, any deviations from this specification, and any operator
    rulings still required.
13. `RUBRIC-RATIONALE-1` receipts and `rationale.j2` render validation for
    pass and fail, with the actual outputs pasted into the implementation
    report.

A check that cannot run is `unverified`, never passed. "Pasted" means pasted
into that final implementation report; no separate documentation artifact is
created without approval.

## 8. Open rulings

1. **Activation metric and threshold.** The specification accepts
   `macro_f1` or `agreement`; the operator must set the threshold per pack.
   No universal threshold is proposed.
2. **Calibration size.** The activation gate uses a floor of five samples,
   matching the guide's practical test. The operator may require a larger,
   more representative set for machine judging.
3. **Unknown policy.** `unknown_not_pass` is the recommended default for
   consequential work; `unknown_human_review` is appropriate only where human
   adjudication of unknowns is explicitly wanted.
4. **Draft-board permission.** May the skill create a draft board after
   approval, or must its first deliverable remain Markdown/JSON only?
5. **Durable pack home.** Versioned artifact versus a future typed pack store;
   a permanent board per pack conflicts with the board-hygiene bound.
6. **Named-human identity.** What evidence establishes a named signer or
   independent validator in the current fixed-identity kanban deployment?
7. **Judge pinning.** What model, prompt, decoding configuration, and rubric
   version constitute the pinned judge recorded in calibration?
8. **Native semantics extension.** Are conditional criteria, ordered traces,
   and disjunctive acceptance profiles in scope for a future core extension?
   Until then, the specification requires a disclosed human-only limitation.
9. **Optional probes.** May Fermi question generation and EQM meta-prompts be
   trialled per domain, and what negative-transfer evidence removes them?
   They are not load-bearing core requirements.
10. **Validation independence.** What evidence establishes that a validator is
    independent and from the actual domain? A `validator_domain_match` field is
    only an assertion; the human approver must inspect the provenance.
11. **Cross-domain acceptance.** What expert-rated fit, coverage, and agreement
    results across the medical and firmware trials are sufficient to call the
    container reusable? Structural gate passage alone is not enough.
12. **Rationale template home and evaluation boundary.** Should
    `rationale.j2` live in `elicit-rubric` or a separate evaluation skill,
    and does the operator confirm that drafting does not silently become
    automated judging?

## Appendix A. Reference forms

The forms below are normative for the specification. They use the
`lisp_eval` dialect's actual `member` semantics: `member` returns a boolean,
so membership tests use `(member x xs)`, not `(is_null (member x xs))`.

### A.1 `RUBRIC-ELICIT-1`

Convergence is **evidence-fed**. The gate derives its control inputs from
actual receipts, the unknowns array, contested criteria, and a human decision
record; it does not accept caller-asserted `structural_valid`, `open_unknowns`,
or `user_approved` scalars.

- `structural_valid` = `domain_receipt`, `draft_receipt`, and `compose_receipt`
  are non-empty objects with `status = "valid"`;
- `open_unknowns` = `(length unknowns)` plus the number of criteria with
  `contested = true`;
- `user_approved` = `human_decision.decision = "approved"` with nonblank
  `approver` and `residual_risk`.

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
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ELICIT-1","case":"done-evidence-fed","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid","errors":[]},"draft_receipt":{"status":"valid","errors":[]},"compose_receipt":{"status":"valid","errors":[]},"unknowns":[],"criteria":[{"id":"q1","contested":false}],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"done"}
{"gate":"RUBRIC-ELICIT-1","case":"draft-receipt-invalid-revises","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"invalid","errors":["x"]},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"revise_draft"}
{"gate":"RUBRIC-ELICIT-1","case":"compose-receipt-invalid-revises","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"invalid","errors":["uncovered_leaf:l1"]},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"revise_draft"}
{"gate":"RUBRIC-ELICIT-1","case":"three-passes-stop","env":{"passes":3,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u1"],"criteria":[],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"expected":"stop_and_report"}
{"gate":"RUBRIC-ELICIT-1","case":"two-calibration-rounds-stop","env":{"passes":0,"calibration_rounds":2,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u"],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"stop_and_report"}
{"gate":"RUBRIC-ELICIT-1","case":"open-unknown-continues","env":{"passes":1,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":["u1"],"criteria":[],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"contested-criterion-blocks-done","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[{"id":"q1","contested":true,"contested_reason":"split"}],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"rejected-decision-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"rejected","approver":"Dr X","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"blank-approver-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"","residual_risk":"low"}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"blank-residual-risk-not-approved","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":""}},"expected":"continue_interview"}
{"gate":"RUBRIC-ELICIT-1","case":"negative-passes-invalid","env":{"passes":-1,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"expected":"invalid_inputs"}
{"gate":"RUBRIC-ELICIT-1","case":"null-human-decision-invalid","env":{"passes":0,"calibration_rounds":0,"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"},"unknowns":[],"criteria":[],"human_decision":null},"expected":"invalid_inputs"}
```


### A.2 `RUBRIC-DOMAIN-1`

Checks the domain profile's presence, internal consistency, pack reference
(`domain_id@profile_version`), anchors, reference classes, evidence,
authority, decomposition bounds, leaf atomicity, branch/leaf parent and
child-count consistency, and recomposition. It cannot judge semantic fit.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define strings-ok (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (strings-ok (cdr xs))))))
  (define anchors-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "term")) (nonblank (text (car xs) "rung")) (nonblank (text (car xs) "source")) (anchors-ok (cdr xs))))))
  (define refs-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "name")) (nonblank (text (car xs) "source")) (nonblank (text (car xs) "comparability")) (refs-ok (cdr xs))))))
  (define sources-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "name")) (nonblank (text (car xs) "locator")) (nonblank (text (car xs) "kind")) (sources-ok (cdr xs))))))
  (define roles-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "role")) (nonblank (text (car xs) "domain")) (roles-ok (cdr xs))))))
  (define branches-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "parent_id")) (numberp (field (car xs) "child_count")) (>= (field (car xs) "child_count") 3) (<= (field (car xs) "child_count") 7) (numberp (field (car xs) "depth")) (>= (field (car xs) "depth") 1) (<= (field (car xs) "depth") 3) (branches-ok (cdr xs))))))
  (define leaves-ok (lambda (xs) (if (is_null xs) true (and (nonblank (text (car xs) "id")) (nonblank (text (car xs) "parent_id")) (nonblank (text (car xs) "question")) (nonblank (text (car xs) "evidence_rule")) (nonblank (text (car xs) "stop_reason")) (one-of (text (car xs) "authority") (list "deterministic" "pinned_ai_judge" "named_human")) (eq (field (car xs) "atomic") t) (leaves-ok (cdr xs))))))
  (define dup-errors (lambda (xs ids) (if (is_null xs) (list) (append (if (> (count-id (car xs) ids) 1) (list (concat "duplicate_leaf_id:" (car xs))) (list)) (dup-errors (cdr xs) ids)))))
  (define parent-ids (lambda (bs) (if (is_null bs) (list) (cons (text (car bs) "parent_id") (parent-ids (cdr bs))))))
  (define count-parent (lambda (pid ls) (if (is_null ls) 0 (+ (if (string= (text (car ls) "parent_id") pid) 1 0) (count-parent pid (cdr ls))))))
  (define leaf-parents-ok (lambda (ls pids) (if (is_null ls) true (and (member (text (car ls) "parent_id") pids) (leaf-parents-ok (cdr ls) pids)))))
  (define branch-counts-ok (lambda (bs ls) (if (is_null bs) true (and (= (count-parent (text (car bs) "parent_id") ls) (field (car bs) "child_count")) (branch-counts-ok (cdr bs) ls)))))
  (let ((p (if (listp profile) profile (list))))
    (let ((anchors (field p "anchors")) (refs (field p "reference_classes"))
          (sources (field p "evidence_sources")) (roles (field p "authority_roles"))
          (axes (field p "quality_axes")) (branches (field p "branches"))
          (leaves (field p "leaves")) (unknowns (field p "unknowns"))
          (recomp (field p "recomposition")))
      (let ((errs (flatten (list
                    (err (not (nonblank (text p "domain_id"))) "domain_id_required")
                    (err (not (nonblank (text p "profile_version"))) "profile_version_required")
                    (err (not (nonblank (text p "artifact_class"))) "artifact_class_required")
                    (err (not (nonblank (text p "decision"))) "decision_required")
                    (err (not (nonblank (text p "scope"))) "scope_required")
                    (err (not (string= (text p "core_version") core_version_expected)) "core_version_mismatch")
                    (err (not (and (nonblank expected_profile_ref) (string= (concat (text p "domain_id") "@" (text p "profile_version")) expected_profile_ref))) "profile_ref_mismatch")
                    (err (not (and (listp anchors) (not (is_null anchors)) (anchors-ok anchors))) "anchors_invalid")
                    (err (not (and (listp refs) (not (is_null refs)) (refs-ok refs))) "reference_classes_invalid")
                    (err (not (and (listp sources) (not (is_null sources)) (sources-ok sources))) "evidence_sources_invalid")
                    (err (not (and (listp roles) (not (is_null roles)) (roles-ok roles))) "authority_roles_invalid")
                    (err (not (and (listp axes) (not (is_null axes)) (strings-ok axes))) "quality_axes_invalid")
                    (err (not (and (listp branches) (not (is_null branches)) (branches-ok branches))) "branches_invalid")
                    (err (not (and (listp leaves) (listp branches) (leaf-parents-ok leaves (parent-ids branches)))) "leaf_parent_unknown")
                    (err (not (and (listp leaves) (listp branches) (branch-counts-ok branches leaves))) "branch_child_count_mismatch")
                    (err (not (and (listp leaves) (not (is_null leaves)) (leaves-ok leaves))) "leaves_invalid")
                    (err (not (listp unknowns)) "unknowns_not_array")
                    (err (not (and (nonblank (text recomp "confirmed_by")) (nonblank (text recomp "coverage_note")))) "recomposition_required")
                    (dup-errors (ids-of leaves) (ids-of leaves))))))
        (list (list "status" (if (is_null errs) "valid" "invalid"))
              (list "errors" errs)
              (list "domain_id" (text p "domain_id"))
              (list "profile_version" (text p "profile_version"))
              (list "anchor_count" (if (listp anchors) (length anchors) 0))
              (list "reference_class_count" (if (listp refs) (length refs) 0))
              (list "leaf_count" (if (listp leaves) (length leaves) 0)))))))
```

- env: `{ "profile": <DomainProfile object>, "core_version_expected": "1.0.0", "expected_profile_ref": "<domain_id>@<profile_version>" }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DOMAIN-1","case":"consumer-medicine-valid","env":{"profile":{"domain_id":"consumer_med_interaction","profile_version":"0.1.0","core_version":"1.0.0","artifact_class":"single-turn medicine-mixing answer","decision":"safe actionable answer","scope":"consumer medicine mixing","anchors":[{"term":"drug interaction","rung":"domain","source":"ontology"},{"term":"pharmacist","rung":"domain","source":"role"}],"reference_classes":[{"name":"consumer medication guides","source":"guide","comparability":"same audience"}],"evidence_sources":[{"name":"answer text","locator":"artifact","kind":"text"}],"authority_roles":[{"role":"pharmacist","domain":"consumer_med_interaction"}],"quality_axes":["factual accuracy","personal fit","actionability","clarity"],"branches":[{"parent_id":"root","child_count":3,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q1","evidence_rule":"e1","authority":"named_human","stop_reason":"atomic","atomic":true},{"id":"l2","parent_id":"root","question":"q2","evidence_rule":"e2","authority":"named_human","stop_reason":"atomic","atomic":true},{"id":"l3","parent_id":"root","question":"q3","evidence_rule":"e3","authority":"named_human","stop_reason":"atomic","atomic":true}],"recomposition":{"confirmed_by":"pharmacist","coverage_note":"covers"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"consumer_med_interaction@0.1.0"},"expected":{"status":"valid","errors":[],"domain_id":"consumer_med_interaction","profile_version":"0.1.0","anchor_count":2,"reference_class_count":1,"leaf_count":3}}
{"gate":"RUBRIC-DOMAIN-1","case":"firmware-patch-valid","env":{"profile":{"domain_id":"firmware_patch_cra","profile_version":"0.1.0","core_version":"1.0.0","artifact_class":"agent-written firmware patch","decision":"merge decision","scope":"CRA firmware","anchors":[{"term":"hardened mode","rung":"domain","source":"cra"},{"term":"HIL","rung":"domain","source":"bench"}],"reference_classes":[{"name":"safety patches","source":"cra","comparability":"same subsystem"}],"evidence_sources":[{"name":"CI","locator":"ci","kind":"report"}],"authority_roles":[{"role":"architect","domain":"firmware_patch_cra"}],"quality_axes":["hardened-mode integrity","alarm preservation","regression coverage","audit evidence"],"branches":[{"parent_id":"root","child_count":3,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q1","evidence_rule":"e1","authority":"deterministic","stop_reason":"atomic","atomic":true},{"id":"l2","parent_id":"root","question":"q2","evidence_rule":"e2","authority":"deterministic","stop_reason":"atomic","atomic":true},{"id":"l3","parent_id":"root","question":"q3","evidence_rule":"e3","authority":"named_human","stop_reason":"atomic","atomic":true}],"recomposition":{"confirmed_by":"architect","coverage_note":"covers"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"firmware_patch_cra@0.1.0"},"expected":{"status":"valid","errors":[],"domain_id":"firmware_patch_cra","profile_version":"0.1.0","anchor_count":2,"reference_class_count":1,"leaf_count":3}}
{"gate":"RUBRIC-DOMAIN-1","case":"generic-invalid","env":{"profile":{"domain_id":"generic","profile_version":"0.1.0","core_version":"0.9.0","artifact_class":"any","decision":"quality","scope":"general","anchors":[],"reference_classes":[{"name":"n","source":"s","comparability":"c"}],"evidence_sources":[{"name":"n","locator":"l","kind":"k"}],"authority_roles":[{"role":"r","domain":"d"}],"quality_axes":["q"],"branches":[{"parent_id":"root","child_count":8,"depth":1}],"leaves":[{"id":"l1","parent_id":"root","question":"q","evidence_rule":"e","authority":"deterministic","stop_reason":"s","atomic":false}],"recomposition":{"confirmed_by":"x","coverage_note":"y"},"unknowns":[]},"core_version_expected":"1.0.0","expected_profile_ref":"wrong@9.9.9"},"expected":{"status":"invalid","errors":["core_version_mismatch","profile_ref_mismatch","anchors_invalid","branches_invalid","branch_child_count_mismatch","leaves_invalid"],"domain_id":"generic","profile_version":"0.1.0","anchor_count":0,"reference_class_count":1,"leaf_count":1}}
```

### A.3 `RUBRIC-DRAFT-1`

Structural gate. Any error keeps the pack in draft; no board or assessment
may rely on it. The pack must carry `domain_profile_ref`.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define ids-of (lambda (cs) (if (is_null cs) (list) (cons (text (car cs) "id") (ids-of (cdr cs))))))
  (define count-class (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "class") target) 1 0) (count-class (cdr cs) target)))))
  (define count-quality (lambda (cs tier) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") "quality") (not (string= (text (car cs) "authority") "pinned_ai_judge")) (or (string= tier "") (string= (text (car cs) "tier") tier))) 1 0) (count-quality (cdr cs) tier)))))
  (define sum-quality-weight (lambda (cs) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") "quality") (numberp (field (car cs) "weight"))) (field (car cs) "weight") 0) (sum-quality-weight (cdr cs))))))
  (define criterion-errors
    (lambda (c ids)
      (let ((id (text c "id")) (cl (text c "class")) (st (text c "statement"))
            (au (text c "authority")) (ev (text c "evidence_rule"))
            (w (field c "weight")) (sc (text c "scale"))
            (anchors (field c "anchors")) (tier (text c "tier")))
        (flatten
          (list
            (err (not (nonblank id)) "blank_id")
            (err (> (count-id id ids) 1) (concat "duplicate_id:" id))
            (err (not (nonblank st)) (concat id ":blank_statement"))
            (err (not (one-of cl (list "quality" "gate" "disqualifier"))) (concat id ":bad_class"))
            (err (not (nonblank ev)) (concat id ":blank_evidence_rule"))
            (cond
              ((string= cl "quality")
                (flatten (list
                  (err (not (and (numberp w) (> w 0))) (concat id ":bad_weight"))
                  (err (not (one-of sc (list "binary" "anchored_0_2"))) (concat id ":bad_scale"))
                  (err (not (one-of tier (list "mandatory" "optional"))) (concat id ":bad_tier"))
                                    (err (and (string= tier "mandatory") (string= au "pinned_ai_judge")) (concat id ":mandatory_quality_cannot_be_advisory"))
                  (err (not (and (listp anchors) (not (is_null anchors)))) (concat id ":missing_anchors"))
                  (err (not (one-of au (list "deterministic" "pinned_ai_judge" "named_human"))) (concat id ":bad_authority")))))
              ((string= cl "gate")
                (flatten (list
                  (err (not (and (numberp w) (= w 0))) (concat id ":gate_weight_must_be_zero"))
                  (err (not (string= au "deterministic")) (concat id ":gate_authority_must_be_deterministic")))))
              ((string= cl "disqualifier")
                (flatten (list
                  (err (not (and (numberp w) (= w 0))) (concat id ":disqualifier_weight_must_be_zero"))
                  (err (not (one-of au (list "deterministic" "named_human"))) (concat id ":disqualifier_authority")))))
              (t (list))))))))
  (define collect-errors (lambda (cs ids) (if (is_null cs) (list) (append (criterion-errors (car cs) ids) (collect-errors (cdr cs) ids)))))
  (let ((cs (if (listp criteria) criteria (list)))
        (p (if (listp pack) pack (list)))
        (d (if (listp decision_rule) decision_rule (list))))
    (let ((errs (flatten (list
                  (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                  (err (not (nonblank (text p "id"))) "pack_id_required")
                  (err (not (nonblank (text p "version"))) "pack_version_required")
                  (err (not (nonblank (text p "scope"))) "pack_scope_required")
                  (err (not (nonblank (text p "author"))) "pack_author_required")
                  (err (not (nonblank (text p "domain_profile_ref"))) "domain_profile_ref_required")
                  (err (not (one-of (text p "status") (list "draft" "approved_for_draft_board" "active"))) "bad_pack_status")
                  (collect-errors cs (ids-of cs))
                  (err (and (= (count-class cs "gate") 0) (= (count-class cs "disqualifier") 0)
                            (= (count-quality cs "mandatory") 0) (is_null (field d "threshold"))) "acceptance_condition_required")
                  (err (not (or (is_null (field d "threshold")) (and (numberp (field d "threshold")) (>= (field d "threshold") 0) (<= (field d "threshold") 1)))) "bad_threshold")
                  (err (and (numberp (field d "threshold")) (= (count-quality cs "") 0)) "threshold_requires_scored_quality")
                  (err (not (eq (field d "human_closure_required") t)) "human_closure_required")))))
      (list (list "status" (if (is_null errs) "valid" "invalid"))
            (list "errors" errs)
            (list "criteria_count" (length cs))
            (list "gate_count" (count-class cs "gate"))
            (list "quality_count" (count-class cs "quality"))
            (list "positive_weight_total" (sum-quality-weight cs))))))
```

- env: `{ "pack": <RubricPack object including domain_profile_ref>, "criteria": <Criterion array>, "decision_rule": <DecisionRule object> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DRAFT-1","case":"valid-pack","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"},{"id":"d1","class":"disqualifier","statement":"unsafe","authority":"named_human","weight":0,"evidence_rule":"quote"},{"id":"q1","class":"quality","statement":"accurate","authority":"named_human","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":0.75,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":3,"gate_count":1,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"checks-only","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":1,"gate_count":1,"quality_count":0,"positive_weight_total":0}}
{"gate":"RUBRIC-DRAFT-1","case":"expert-only","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"accurate","authority":"named_human","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"valid","errors":[],"criteria_count":1,"gate_count":0,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"advisory-only-invalid","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"q1","class":"quality","statement":"accurate","authority":"pinned_ai_judge","weight":3,"scale":"binary","anchors":["a"],"tier":"optional","evidence_rule":"citation"}],"decision_rule":{"threshold":null,"human_closure_required":true}},"expected":{"status":"invalid","errors":["acceptance_condition_required"],"criteria_count":1,"gate_count":0,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"mandatory-ai-is-invalid","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","domain_profile_ref":"consumer_med_interaction@0.1.0","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"present","authority":"deterministic","weight":0,"evidence_rule":"text"},{"id":"d1","class":"disqualifier","statement":"unsafe","authority":"named_human","weight":0,"evidence_rule":"quote"},{"id":"q1","class":"quality","statement":"accurate","authority":"pinned_ai_judge","weight":3,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"}],"decision_rule":{"threshold":0.75,"human_closure_required":true}},"expected":{"status":"invalid","errors":["q1:mandatory_quality_cannot_be_advisory","threshold_requires_scored_quality"],"criteria_count":3,"gate_count":1,"quality_count":1,"positive_weight_total":3}}
{"gate":"RUBRIC-DRAFT-1","case":"invalid-pack","env":{"pack":{"id":"p","version":"1.0.0","scope":"s","author":"a","status":"draft"},"criteria":[{"id":"g1","class":"gate","statement":"x","authority":"pinned_ai_judge","weight":0,"evidence_rule":"e"},{"id":"q1","class":"quality","statement":"x","authority":"named_human","weight":0,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"e"},{"id":"q1","class":"quality","statement":"y","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"e"}],"decision_rule":{"threshold":1.5,"human_closure_required":false}},"expected":{"status":"invalid","errors":["domain_profile_ref_required","g1:gate_authority_must_be_deterministic","duplicate_id:q1","q1:bad_weight","duplicate_id:q1","bad_threshold","human_closure_required"],"criteria_count":3,"gate_count":1,"quality_count":2,"positive_weight_total":1}}
```

### A.4 `RUBRIC-COMPOSE-1`

Provenance and leaf-coverage gate. Every criterion must trace to the
expert-confirmed decomposition, and every profile leaf must be accounted for
exactly once. The gate checks provenance shape, not whether a criterion is
good; atomicity remains an expert/draft-review obligation. `source_refs` are
profile leaf ids; `confirmed_by` must equal
`profile.recomposition.confirmed_by`. This is a consistency check, not proof
of identity.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define source-refs (lambda (c) (let ((r (field c "source_refs"))) (if (listp r) r (list)))))
  (define ref-count (lambda (lid cs) (if (is_null cs) 0 (+ (count-id lid (source-refs (car cs))) (ref-count lid (cdr cs))))))
  (define ref-errors
    (lambda (cid refs leaf-ids)
      (if (is_null refs)
          (list)
          (let ((r (car refs)))
            (append
              (flatten (list
                (err (not (nonblank r)) (concat cid ":blank_source_ref"))
                (err (and (nonblank r) (not (member r leaf-ids))) (concat cid ":orphan_source_ref:" r))))
              (ref-errors cid (cdr refs) leaf-ids))))))
  (define criterion-errors
    (lambda (c leaf-ids recomposer)
      (let ((cid (text c "id")) (refs (field c "source_refs")) (by (text c "confirmed_by")))
        (flatten (list
          (err (not (nonblank cid)) "blank_criterion_id")
          (err (not (and (listp refs) (not (is_null refs)))) (concat cid ":source_refs_required"))
          (err (not (nonblank by)) (concat cid ":confirmed_by_required"))
          (err (and (nonblank by) (nonblank recomposer) (not (string= by recomposer))) (concat cid ":confirmed_by_mismatch"))
          (if (listp refs) (ref-errors cid refs leaf-ids) (list)))))))
  (define map-criteria
    (lambda (cs leaf-ids recomposer)
      (if (is_null cs)
          (list)
          (append (criterion-errors (car cs) leaf-ids recomposer)
                  (map-criteria (cdr cs) leaf-ids recomposer)))))
  (define leaf-errors
    (lambda (ls cs)
      (if (is_null ls)
          (list)
          (let ((lid (text (car ls) "id")))
            (append
              (flatten (list
                (err (not (nonblank lid)) "blank_leaf_id")
                (err (and (nonblank lid) (= (ref-count lid cs) 0)) (concat "uncovered_leaf:" lid))
                (err (> (ref-count lid cs) 1) (concat "double_counted_leaf:" lid))))
              (leaf-errors (cdr ls) cs))))))
  (define duplicate-leaf-errors
    (lambda (ls ids)
      (if (is_null ls)
          (list)
          (let ((lid (text (car ls) "id")))
            (append
              (err (and (nonblank lid) (> (count-id lid ids) 1)) (concat "duplicate_leaf_id:" lid))
              (duplicate-leaf-errors (cdr ls) ids))))))
  (define covered (lambda (lid cs) (> (ref-count lid cs) 0)))
  (define count-covered
    (lambda (ls cs)
      (if (is_null ls)
          0
          (+ (if (covered (text (car ls) "id") cs) 1 0)
             (count-covered (cdr ls) cs)))))
  (let ((p (if (listp profile) profile (list)))
        (cs (if (listp criteria) criteria (list))))
    (let ((ls (let ((v (field p "leaves"))) (if (listp v) v (list))))
          (recomposer (text (field p "recomposition") "confirmed_by")))
      (let ((leaf-ids (ids-of ls)))
        (let ((errs (flatten (list
                      (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                      (err (not (and (listp (field p "leaves")) (not (is_null (field p "leaves"))))) "leaves_required")
                      (if (listp criteria) (map-criteria cs leaf-ids recomposer) (list))
                      (leaf-errors ls cs)
                      (duplicate-leaf-errors ls leaf-ids)))))
          (list (list "status" (if (is_null errs) "valid" "invalid"))
                (list "errors" errs)
                (list "criteria_count" (length cs))
                (list "leaf_count" (length ls))
                (list "covered_leaf_count" (count-covered ls cs))))))))
```

- env: `{ "profile": <DomainProfile object>, "criteria": <Criterion array> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-COMPOSE-1","case":"valid-partition","env":{"profile":{"recomposition":{"confirmed_by":"expert","coverage_note":"covers"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l2"],"confirmed_by":"expert"}]},"expected":{"status":"valid","errors":[],"criteria_count":2,"leaf_count":2,"covered_leaf_count":2}}
{"gate":"RUBRIC-COMPOSE-1","case":"orphan-source-ref","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l9"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c2:orphan_source_ref:l9","uncovered_leaf:l2"],"criteria_count":2,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"uncovered-leaf","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["uncovered_leaf:l2"],"criteria_count":1,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"double-counted-leaf","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"},{"id":"c2","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["double_counted_leaf:l1","uncovered_leaf:l2"],"criteria_count":2,"leaf_count":2,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-source-refs","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c1:source_refs_required","uncovered_leaf:l1"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-confirmed-by","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":""}]},"expected":{"status":"invalid","errors":["c1:confirmed_by_required"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"confirmed-by-mismatch","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"other"}]},"expected":{"status":"invalid","errors":["c1:confirmed_by_mismatch"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":1}}
{"gate":"RUBRIC-COMPOSE-1","case":"empty-criteria","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[]},"expected":{"status":"invalid","errors":["criteria_required","uncovered_leaf:l1"],"criteria_count":0,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"blank-source-ref","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":[""],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["c1:blank_source_ref","uncovered_leaf:l1"],"criteria_count":1,"leaf_count":1,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"duplicate-leaf-id","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l1"}]},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["duplicate_leaf_id:l1","duplicate_leaf_id:l1"],"criteria_count":1,"leaf_count":2,"covered_leaf_count":2}}
{"gate":"RUBRIC-COMPOSE-1","case":"missing-leaves","env":{"profile":{"recomposition":{"confirmed_by":"expert"}},"criteria":[{"id":"c1","source_refs":["l1"],"confirmed_by":"expert"}]},"expected":{"status":"invalid","errors":["leaves_required","c1:orphan_source_ref:l1"],"criteria_count":1,"leaf_count":0,"covered_leaf_count":0}}
{"gate":"RUBRIC-COMPOSE-1","case":"multi-leaf-criterion-partition-valid","env":{"profile":{"recomposition":{"confirmed_by":"expert"},"leaves":[{"id":"l1"},{"id":"l2"}]},"criteria":[{"id":"c1","source_refs":["l1","l2"],"confirmed_by":"expert"}]},"expected":{"status":"valid","errors":[],"criteria_count":1,"leaf_count":2,"covered_leaf_count":2}}
```

### A.5 `RUBRIC-EMIT-1`

Render only from valid receipts. This is the skill-side half of the runner
contract; it is not, by itself, proof that the runner called it.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define receipt-valid (lambda (r) (and (listp r) (not (is_null r)) (string= (text r "status") "valid"))))
  (if (not (and (listp domain_receipt) (listp draft_receipt) (listp compose_receipt)))
      (list (list "status" "invalid_inputs") (list "emit" false) (list "errors" (list "receipts_required")))
      (let ((errs (flatten (list
                    (err (not (receipt-valid domain_receipt)) "domain_not_valid")
                    (err (not (receipt-valid draft_receipt)) "draft_not_valid")
                    (err (not (receipt-valid compose_receipt)) "compose_not_valid")))))
        (list (list "status" (if (is_null errs) "emit" "blocked"))
              (list "emit" (if (is_null errs) t false))
              (list "errors" errs)))))
```

- env: `{ "domain_receipt": <object>, "draft_receipt": <object>, "compose_receipt": <object> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-EMIT-1","case":"all-valid-emits","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"}},"expected":{"status":"emit","emit":true,"errors":[]}}
{"gate":"RUBRIC-EMIT-1","case":"domain-invalid-blocks","env":{"domain_receipt":{"status":"invalid","errors":["x"]},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"valid"}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"draft-invalid-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"invalid","errors":["x"]},"compose_receipt":{"status":"valid"}},"expected":{"status":"blocked","emit":false,"errors":["draft_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"compose-invalid-blocks","env":{"domain_receipt":{"status":"valid"},"draft_receipt":{"status":"valid"},"compose_receipt":{"status":"invalid"}},"expected":{"status":"blocked","emit":false,"errors":["compose_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"all-invalid-blocks","env":{"domain_receipt":{"status":"invalid"},"draft_receipt":{"status":"invalid"},"compose_receipt":{"status":"invalid"}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid","draft_not_valid","compose_not_valid"]}}
{"gate":"RUBRIC-EMIT-1","case":"empty-receipts-block","env":{"domain_receipt":{},"draft_receipt":{},"compose_receipt":{}},"expected":{"status":"blocked","emit":false,"errors":["domain_not_valid","draft_not_valid","compose_not_valid"]}}
```

### A.6 `RUBRIC-FINDINGS-1`

Validates coverage, evidence, authority, subject/version binding, and
computes counts. Invalid findings cannot feed a decision.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (cs) (if (is_null cs) (list) (cons (text (car cs) "id") (ids-of (cdr cs))))))
  (define finding-ids (lambda (fs) (if (is_null fs) (list) (cons (text (car fs) "criterion_id") (finding-ids (cdr fs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define find-finding (lambda (id fs) (if (is_null fs) nil (if (string= (text (car fs) "criterion_id") id) (car fs) (find-finding id (cdr fs))))))
  (define count-class (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "class") target) 1 0) (count-class (cdr cs) target)))))
  (define count-authority (lambda (cs target) (if (is_null cs) 0 (+ (if (string= (text (car cs) "authority") target) 1 0) (count-authority (cdr cs) target)))))
  (define count-pass-for-class (lambda (cs fs target) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "class") target) (let ((f (find-finding (text (car cs) "id") fs))) (and (not (is_null f)) (string= (text f "verdict") "pass")))) 1 0) (count-pass-for-class (cdr cs) fs target)))))
  (define count-pass-for-authority (lambda (cs fs target) (if (is_null cs) 0 (+ (if (and (string= (text (car cs) "authority") target) (let ((f (find-finding (text (car cs) "id") fs))) (and (not (is_null f)) (string= (text f "verdict") "pass")))) 1 0) (count-pass-for-authority (cdr cs) fs target)))))
  (define advisory (lambda (c) (string= (text c "authority") "pinned_ai_judge")))
  (define scored-quality (lambda (c) (and (string= (text c "class") "quality") (not (advisory c)))))
  (define count-where (lambda (cs fs pred) (if (is_null cs) 0 (+ (if (pred (car cs) (text (find-finding (text (car cs) "id") fs) "verdict")) 1 0) (count-where (cdr cs) fs pred)))))
  (define quality-value (lambda (c f) (let ((sc (text c "scale")) (v (text f "verdict")) (r (field f "rating"))) (if (string= sc "anchored_0_2") (if (and (not (string= v "unknown")) (numberp r) (>= r 0) (<= r 2)) (/ r 2) 0) (if (string= v "pass") 1 0)))))
  (define weighted-quality-sum (lambda (cs fs) (if (is_null cs) 0 (+ (if (scored-quality (car cs)) (* (field (car cs) "weight") (quality-value (car cs) (find-finding (text (car cs) "id") fs))) 0) (weighted-quality-sum (cdr cs) fs)))))
  (define sum-quality-weight (lambda (cs) (if (is_null cs) 0 (+ (if (and (scored-quality (car cs)) (numberp (field (car cs) "weight"))) (field (car cs) "weight") 0) (sum-quality-weight (cdr cs))))))
  (define finding-errors
    (lambda (c fs subject pack)
      (let ((id (text c "id")) (f (find-finding (text c "id") fs)))
        (if (is_null f)
            (list (concat id ":missing_finding"))
            (let ((verdict (text f "verdict")) (au (text f "authority"))
                  (assessor (text f "assessor")) (ec (field f "evidence_count"))
                  (sd (text f "subject_digest")) (pv (text f "pack_version")))
              (flatten (list
                (err (not (one-of verdict (list "pass" "fail" "unknown"))) (concat id ":bad_verdict"))
                (err (not (string= au (text c "authority"))) (concat id ":authority_mismatch"))
                (err (not (nonblank assessor)) (concat id ":assessor_required"))
                (err (not (and (numberp ec) (>= ec 0))) (concat id ":bad_evidence_count"))
                (err (and (one-of verdict (list "pass" "fail")) (not (and (numberp ec) (>= ec 1)))) (concat id ":evidence_required"))
                (err (and (string= (text c "scale") "anchored_0_2")
                          (one-of verdict (list "pass" "fail"))
                          (not (and (numberp (field f "rating"))
                                    (>= (field f "rating") 0)
                                    (<= (field f "rating") 2))))
                     (concat id ":bad_rating"))
                (err (not (string= sd subject)) (concat id ":subject_mismatch"))
                (err (not (string= pv pack)) (concat id ":pack_version_mismatch")))))))))
  (define collect-finding-errors (lambda (cs fs subject pack) (if (is_null cs) (list) (append (finding-errors (car cs) fs subject pack) (collect-finding-errors (cdr cs) fs subject pack)))))
  (define extra-finding-errors
    (lambda (fs cids)
      (if (is_null fs)
          (list)
          (let ((id (text (car fs) "criterion_id")))
            (append
              (flatten (list
                (err (not (nonblank id)) "finding_blank_criterion_id")
                (err (and (nonblank id) (not (member id cids))) (concat "extra_finding:" id))
                (err (> (count-id id (finding-ids fs)) 1) (concat "duplicate_finding:" id))))
              (extra-finding-errors (cdr fs) cids))))))
  (let ((cs (if (listp criteria) criteria (list))) (fs (if (listp findings) findings (list))))
    (let ((cids (ids-of cs)) (fids (finding-ids fs)))
      (let ((errs (flatten (list
                    (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                    (err (not (nonblank subject_digest)) "subject_digest_required")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (collect-finding-errors cs fs subject_digest pack_version)
                    (extra-finding-errors fs cids)
                    (err (not (= (length cids) (length fids))) "finding_count_mismatch")))))
        (let ((total-weight (sum-quality-weight cs)))
          (let ((score (if (> total-weight 0) (/ (weighted-quality-sum cs fs) total-weight) 0)))
            (list (list "status" (if (is_null errs) "valid" "invalid"))
                  (list "errors" errs)
                  (list "det_total" (count-class cs "gate"))
                  (list "det_passed" (count-pass-for-class cs fs "gate"))
                  (list "det_unknown" (count-where cs fs (lambda (c v) (and (string= (text c "class") "gate") (string= v "unknown")))))
                  (list "disqualifiers_triggered" (count-where cs fs (lambda (c v) (and (string= (text c "class") "disqualifier") (string= v "fail")))))
                                    (list "disqualifiers_unknown" (count-where cs fs (lambda (c v) (and (string= (text c "class") "disqualifier") (string= v "unknown")))))
                                    (list "mandatory_qualities_not_passed" (count-where cs fs (lambda (c v) (and (scored-quality c) (string= (text c "tier") "mandatory") (one-of v (list "fail" "unknown"))))))
                  (list "mandatory_qualities_unknown" (count-where cs fs (lambda (c v) (and (scored-quality c) (string= (text c "tier") "mandatory") (string= v "unknown")))))
                  (list "ai_judge_total" (count-authority cs "pinned_ai_judge"))
                  (list "ai_judge_pass_count" (count-pass-for-authority cs fs "pinned_ai_judge"))
                  (list "unknown_count" (count-where cs fs (lambda (c v) (and (not (advisory c)) (string= v "unknown")))))
                  (list "quality_score" score)
                  (list "score_pass" (if (numberp threshold) (>= score threshold) nil)))))))))
```

- env: `{ "criteria": <Criterion array from validated draft>, "findings": <Finding array>, "subject_digest": <string>, "pack_version": <string>, "threshold": <number in [0,1] or null from the same draft> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-FINDINGS-1","case":"valid-findings","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":2}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":1.0,"score_pass":true,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"required-evidence-unknown","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"unknown","authority":"deterministic","assessor":"ci","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"unknown","authority":"named_human","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":2}],"subject_digest":"s1","pack_version":"1.0.0","threshold":null},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":0,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":2,"quality_score":0.5,"score_pass":null,"det_unknown":1,"mandatory_qualities_unknown":1}}
{"gate":"RUBRIC-FINDINGS-1","case":"advisory-excluded-and-mandatory-failure-counted","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"q2","class":"quality","authority":"pinned_ai_judge","weight":100,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"},{"id":"q3","class":"quality","authority":"named_human","weight":9,"scale":"binary","anchors":["a"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"unknown","authority":"pinned_ai_judge","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q3","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"valid","errors":[],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_total":1,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":0.9,"score_pass":true,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"missing-extra-unknown-disqualifier","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q1","class":"quality","authority":"named_human","weight":1,"scale":"binary","anchors":["a"],"tier":"mandatory","evidence_rule":"citation"},{"id":"d1","class":"disqualifier","authority":"named_human","weight":0,"scale":"binary","evidence_rule":"quote"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"d1","verdict":"unknown","authority":"named_human","assessor":"alice","evidence_count":0,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"x1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"invalid","errors":["q1:missing_finding","extra_finding:x1"],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":1,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":1,"quality_score":0.0,"score_pass":false,"det_unknown":0,"mandatory_qualities_unknown":0}}
{"gate":"RUBRIC-FINDINGS-1","case":"anchored-rating-out-of-range","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic","weight":0,"scale":"binary","evidence_rule":"text"},{"id":"q2","class":"quality","authority":"named_human","weight":1,"scale":"anchored_0_2","anchors":["0","1","2"],"tier":"optional","evidence_rule":"citation"}],"findings":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0"},{"criterion_id":"q2","verdict":"pass","authority":"named_human","assessor":"alice","evidence_count":1,"subject_digest":"s1","pack_version":"1.0.0","rating":3}],"subject_digest":"s1","pack_version":"1.0.0","threshold":0.75},"expected":{"status":"invalid","errors":["q2:bad_rating"],"det_total":1,"det_passed":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_total":0,"ai_judge_pass_count":0,"unknown_count":0,"quality_score":0.0,"score_pass":false,"det_unknown":0,"mandatory_qualities_unknown":0}}
```

### A.7 `RUBRIC-DECISION-1`

Assess the agreed Conditions of Satisfaction, not a second standard. Run only
with a validated draft and findings for that same pack version. Confirmed
disqualifiers void; unknown disqualifiers block without voiding. Agreed
required conditions must be established independently of scores. Only an
agreed threshold makes the score a condition. Advisory AI only adds review flags.
Human closure is always required. This is the board/pack adaptation of the existing
`RUBRIC-VERDICT-1` pattern; the experiment gate remains unchanged for
experiments.

- form:

```lisp
(begin
  (if (not (and (numberp det_passed) (numberp det_total)
                (numberp det_unknown) (numberp mandatory_qualities_unknown)
                (numberp disqualifiers_triggered) (numberp disqualifiers_unknown)
                (numberp mandatory_qualities_not_passed)
                (numberp ai_judge_pass_count) (numberp ai_judge_total)
                (numberp quality_score) (numberp unknown_count)
                (>= det_passed 0) (>= det_unknown 0) (<= (+ det_passed det_unknown) det_total)
                (>= mandatory_qualities_unknown 0) (<= mandatory_qualities_unknown mandatory_qualities_not_passed)
                (>= disqualifiers_triggered 0) (>= disqualifiers_unknown 0)
                (>= mandatory_qualities_not_passed 0)
                (>= ai_judge_pass_count 0) (>= ai_judge_total 0)
                (<= ai_judge_pass_count ai_judge_total)
                (>= quality_score 0) (<= quality_score 1)
                (or (is_null threshold) (and (numberp threshold) (>= threshold 0) (<= threshold 1)))
                (>= unknown_count 0)
                (or (eq findings_valid t) (eq findings_valid false))))
      (list (list "status" "invalid_inputs") (list "blocks_selection" t) (list "human_closure_required" t))
      (if (not (eq findings_valid t))
          (list (list "status" "invalid_findings") (list "blocks_selection" t) (list "human_closure_required" t))
          (cond
            ((> disqualifiers_triggered 0)
              (list (list "status" "voided_by_disqualifier") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((> disqualifiers_unknown 0)
              (list (list "status" "blocked_by_unknown_disqualifier") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((< (+ det_passed det_unknown) det_total)
              (list (list "status" "failed_deterministic_gate") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((> mandatory_qualities_not_passed mandatory_qualities_unknown)
              (list (list "status" "mandatory_quality_not_passed") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((or (> det_unknown 0) (> mandatory_qualities_unknown 0))
              (list (list "status" "required_condition_not_established") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((and (numberp threshold) (> unknown_count 0))
              (list (list "status" "score_threshold_not_established") (list "blocks_selection" t) (list "human_closure_required" t)))
            ((and (numberp threshold) (< quality_score threshold))
              (list (list "status" "below_rubric_threshold") (list "blocks_selection" t) (list "human_closure_required" t)))
            (t
              (list (list "status" (if (or (> unknown_count 0) (< ai_judge_pass_count ai_judge_total))
                                        "ready_for_human_review_with_advisory_flags"
                                        "ready_for_human_review"))
                    (list "blocks_selection" false)
                    (list "human_closure_required" t)
                    (list "quality_score" quality_score)
                    (list "threshold" threshold)))))))
```

- env: `{ "det_passed": <number>, "det_total": <number>, "det_unknown": <number>, "disqualifiers_triggered": <number>, "disqualifiers_unknown": <number>, "mandatory_qualities_not_passed": <number>, "mandatory_qualities_unknown": <number>, "ai_judge_pass_count": <number>, "ai_judge_total": <number>, "quality_score": <number>, "threshold": <number or null from the same draft>, "unknown_count": <number>, "findings_valid": <bool from findings status> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-DECISION-1","case":"ready-for-human-review","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":0.75}}
{"gate":"RUBRIC-DECISION-1","case":"checks-only","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0,"threshold":null,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"expert-only","env":{"det_passed":0,"det_total":0,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":null,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-feedback-only","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":null,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review_with_advisory_flags","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":null}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-mandatory","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":1},"expected":{"status":"required_condition_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-check","env":{"det_passed":0,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":1,"mandatory_qualities_unknown":0},"expected":{"status":"required_condition_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unknown-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"score_threshold_not_established","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"below-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.74,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"below_rubric_threshold","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"exact-agreed-score","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.75,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true,"quality_score":0.75,"threshold":0.75}}
{"gate":"RUBRIC-DECISION-1","case":"voided-by-disqualifier","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":1,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":1.0,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"voided_by_disqualifier","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"invalid-findings","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":false,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"invalid_findings","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"high-score-cannot-mask-mandatory-failure","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":1,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":0.9,"threshold":0.8,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"unresolved-disqualifier-blocks-without-voiding","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":1,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":0,"quality_score":1.0,"threshold":0.8,"unknown_count":1,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"blocked_by_unknown_disqualifier","blocks_selection":true,"human_closure_required":true}}
{"gate":"RUBRIC-DECISION-1","case":"advisory-ai-cannot-block-human-review","env":{"det_passed":1,"det_total":1,"disqualifiers_triggered":0,"disqualifiers_unknown":0,"mandatory_qualities_not_passed":0,"ai_judge_pass_count":0,"ai_judge_total":1,"quality_score":0.875,"threshold":0.75,"unknown_count":0,"findings_valid":true,"det_unknown":0,"mandatory_qualities_unknown":0},"expected":{"status":"ready_for_human_review_with_advisory_flags","blocks_selection":false,"human_closure_required":true,"quality_score":0.875,"threshold":0.75}}
```

### A.8 `RUBRIC-ACTIVATE-1`

Necessary activation check, not a substitute for human judgment. Failure
leaves the judge advisory. `profile_domain` comes from the `DomainProfile`;
`validation` comes from the `ValidationRecord`, including its
`validity_claims` and `human_decision`. Validator domain must match the
profile domain; validation must be independent, known-answer-based,
adjudicated, version-matched, and approved by the named human. A
`pinned_ai_judge` calibration must also carry its protocol and
meta-evaluation report; a human or deterministic judge records `judge_kind`
but does not require the AI protocol block.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define num01 (lambda (x) (and (numberp x) (>= x 0) (<= x 1))))
  (define claims-ok
    (lambda (xs)
      (if (is_null xs) true
          (and (nonblank (text (car xs) "claim_type"))
               (nonblank (text (car xs) "status"))
               (listp (field (car xs) "evidence_refs"))
               (not (is_null (field (car xs) "evidence_refs")))
               (nonblank (text (car xs) "result"))
               (nonblank (text (car xs) "limitations"))
               (claims-ok (cdr xs))))))
  (define report-ok
    (lambda (r)
      (and (listp r)
           (nonblank (text r "artifact_set_size_justification"))
           (nonblank (text r "class_balance"))
           (nonblank (text r "error_taxonomy"))
           (num01 (field r "position_consistency"))
           (num01 (field r "prompt_sensitivity"))
           (num01 (field r "repeated_run_stability")))))
  (define revision-test-ok
    (lambda (r)
      (and (listp r)
           (string= (text r "status") "passed")
           (listp (field r "failed_artifact_refs"))
           (not (is_null (field r "failed_artifact_refs")))
           (listp (field r "revised_artifact_refs"))
           (not (is_null (field r "revised_artifact_refs")))
           (nonblank (text r "evaluator"))
           (listp (field r "evidence_refs"))
           (not (is_null (field r "evidence_refs")))
           (nonblank (text r "limitations")))))
  (let ((c (if (listp calibration) calibration (list)))
        (v (if (listp validation) validation (list))))
    (let ((value (field c "value")) (threshold (field c "threshold"))
          (samples (field c "sample_count")) (residual (field v "residual_unknowns"))
          (jk (text c "judge_kind")) (jp (field c "judge_protocol"))
          (claims (field v "validity_claims")))
      (let ((errs (flatten (list
                    (err (not (eq draft_valid t)) "draft_invalid")
                    (err (not (eq domain_valid t)) "domain_invalid")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (err (not (nonblank profile_domain)) "profile_domain_required")
                    (err (not (string= (text c "status") "passed")) "calibration_not_passed")
                    (err (not (one-of (text c "metric") (list "macro_f1" "agreement"))) "bad_calibration_metric")
                    (err (not (and (numberp value) (>= value 0) (<= value 1))) "bad_calibration_value")
                    (err (not (and (numberp threshold) (>= threshold 0) (<= threshold 1))) "bad_calibration_threshold")
                    (err (not (and (numberp value) (numberp threshold) (>= value threshold))) "below_calibration_threshold")
                    (err (not (and (numberp samples) (>= samples 5))) "insufficient_calibration_samples")
                    (err (not (nonblank (text c "judge_id"))) "judge_id_required")
                    (err (not (one-of jk (list "deterministic" "pinned_ai_judge" "named_human"))) "bad_judge_kind")
                    (err (and (string= jk "pinned_ai_judge")
                              (not (and (listp jp)
                                        (nonblank (text jp "model_id"))
                                        (nonblank (text jp "prompt_digest"))
                                        (nonblank (text jp "evaluated_at")))))
                         "judge_protocol_required")
                    (err (and (string= jk "pinned_ai_judge")
                              (not (report-ok (field c "evaluation_report"))))
                         "evaluation_report_required")
                    (err (not (string= (text c "rubric_version") pack_version)) "calibration_version_mismatch")
                    (err (not (eq (field c "validity_audit") t)) "validity_audit_required")
                    (err (not (nonblank (text v "artifact_set_digest"))) "validation_artifact_set_required")
                    (err (not (nonblank (text v "validator_id"))) "validator_id_required")
                    (err (not (nonblank (text v "validator_domain"))) "validator_domain_required")
                    (err (not (string= (text v "validator_domain") profile_domain)) "validator_domain_mismatch")
                    (err (not (string= (text v "rubric_version") pack_version)) "validation_version_mismatch")
                    (err (not (eq (field v "independent") t)) "independent_validation_required")
                    (err (not (eq (field v "known_answer_pass") t)) "known_answer_validation_required")
                    (err (not (eq (field v "adjudication_complete") t)) "adjudication_incomplete")
                    (err (not (and (listp residual) (is_null residual))) "validation_residual_unknowns")
                    (err (not (and (listp claims) (not (is_null claims)))) "validity_claims_required")
                    (err (and (listp claims) (not (is_null claims)) (not (claims-ok claims))) "validity_claims_invalid")
                    (err (not (revision-test-ok (field v "rationale_revision_test"))) "rationale_revision_test_required")
                    (err (not (string= (text (field v "human_decision") "decision") "approved")) "human_decision_not_approved")
                    (err (not (nonblank (text (field v "human_decision") "approver"))) "human_approver_required")
                    (err (not (nonblank (text (field v "human_decision") "residual_risk"))) "human_residual_risk_required")
                    (err (not (and (numberp open_unknowns) (= open_unknowns 0))) "open_unknowns")))))
        (list (list "status" (if (is_null errs) "activatable" "not_activatable"))
              (list "errors" errs))))))
```

- env: `{ "draft_valid": <bool>, "domain_valid": <bool>, "pack_version": <string>, "profile_domain": <string>, "calibration": <CalibrationRecord object>, "validation": <ValidationRecord object including human_decision>, "open_unknowns": <int ≥ 0> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-ACTIVATE-1","case":"activatable","env":{"draft_valid":true,"domain_valid":true,"pack_version":"1.0.0","profile_domain":"consumer_med_interaction","calibration":{"status":"passed","metric":"macro_f1","value":0.9,"threshold":0.8,"sample_count":5,"judge_id":"judge-1","judge_kind":"pinned_ai_judge","judge_protocol":{"model_id":"judge-1","prompt_digest":"p1","evaluated_at":"2026-12-04"},"evaluation_report":{"artifact_set_size_justification":"covers all hard conditions and borderline cases","class_balance":"reported","error_taxonomy":"partial satisfaction; requirement expansion","position_consistency":0.95,"prompt_sensitivity":0.9,"repeated_run_stability":0.98},"rubric_version":"1.0.0","validity_audit":true},"validation":{"artifact_set_digest":"abc","validator_id":"v1","validator_domain":"consumer_med_interaction","rubric_version":"1.0.0","independent":true,"known_answer_pass":true,"adjudication_complete":true,"residual_unknowns":[],"validity_claims":[{"claim_type":"content","status":"supported","evidence_refs":["e1"],"result":"covers hard conditions","limitations":"single domain"}],"rationale_revision_test":{"status":"passed","failed_artifact_refs":["f1"],"revised_artifact_refs":["r1"],"evaluator":"validator-2","evidence_refs":["e2"],"limitations":"single domain"},"human_decision":{"decision":"approved","approver":"Dr X","residual_risk":"low"}},"open_unknowns":0},"expected":{"status":"activatable","errors":[]}}
{"gate":"RUBRIC-ACTIVATE-1","case":"not-activatable","env":{"draft_valid":true,"domain_valid":false,"pack_version":"1.0.0","profile_domain":"consumer_med_interaction","calibration":{"status":"failed","metric":"macro_f1","value":0.5,"threshold":0.8,"sample_count":3,"judge_id":"","judge_kind":"pinned_ai_judge","rubric_version":"0.9.0","validity_audit":false},"validation":{"artifact_set_digest":"abc","validator_id":"v1","validator_domain":"firmware_patch_cra","rubric_version":"0.9.0","independent":false,"known_answer_pass":false,"adjudication_complete":false,"residual_unknowns":["u1"],"human_decision":{"decision":"rejected","approver":"","residual_risk":""}},"open_unknowns":2},"expected":{"status":"not_activatable","errors":["domain_invalid","calibration_not_passed","below_calibration_threshold","insufficient_calibration_samples","judge_id_required","judge_protocol_required","evaluation_report_required","calibration_version_mismatch","validity_audit_required","validator_domain_mismatch","validation_version_mismatch","independent_validation_required","known_answer_validation_required","adjudication_incomplete","validation_residual_unknowns","validity_claims_required","rationale_revision_test_required","human_decision_not_approved","human_approver_required","human_residual_risk_required","open_unknowns"]}}
```

### A.9 `RUBRIC-RATIONALE-1`

Checks that a decision is a complete, evidence-linked verdict: one rationale
per criterion, verdict/authority/assessor agreement with the findings, a
nonblank explanation, evidence for pass/fail, revision guidance for
fail/unknown, reinforcement guidance for pass, and decision-level guidance
bound to the same subject, pack version, decision status, and blocking state.
A blocking decision requires ordered blocking reasons and revision guidance; a
non-blocking decision requires future-work guidance and a confidence basis.
The gate checks structure and consistency, not whether the explanation is
true or useful; the revision test and independent review assess usefulness.

- form:

```lisp
(begin
  (define nonblank (lambda (v) (and (stringp v) (> (length v) 0))))
  (define field (lambda (o k) (if (and (listp o) (not (is_null o))) (assoc k o) nil)))
  (define text (lambda (o k) (let ((v (field o k))) (if (nonblank v) v ""))))
  (define one-of (lambda (v xs) (and (stringp v) (member v xs))))
  (define err (lambda (bad code) (if bad (list code) (list))))
  (define flatten (lambda (xss) (if (is_null xss) (list) (append (car xss) (flatten (cdr xss))))))
  (define ids-of (lambda (xs) (if (is_null xs) (list) (cons (text (car xs) "id") (ids-of (cdr xs))))))
  (define rationale-ids (lambda (rs) (if (is_null rs) (list) (cons (text (car rs) "criterion_id") (rationale-ids (cdr rs))))))
  (define count-id (lambda (id xs) (if (is_null xs) 0 (+ (if (and (stringp (car xs)) (string= id (car xs))) 1 0) (count-id id (cdr xs))))))
  (define find-by-criterion (lambda (id xs) (if (is_null xs) nil (if (string= (text (car xs) "criterion_id") id) (car xs) (find-by-criterion id (cdr xs))))))
  (define strings-ok (lambda (xs) (if (is_null xs) true (and (nonblank (car xs)) (strings-ok (cdr xs))))))
  (define refs-ok (lambda (xs) (and (listp xs) (not (is_null xs)) (strings-ok xs))))
  (define criterion-errors
    (lambda (c f r)
      (let ((cid (text c "id")) (rid (text r "criterion_id"))
            (verdict (text r "verdict")) (au (text r "authority"))
            (assessor (text r "assessor")) (expl (text r "explanation"))
            (refs (field r "evidence_refs"))
            (rev (text r "revision_guidance"))
            (rein (text r "reinforcement_guidance")))
        (if (is_null r)
            (list (concat cid ":missing_rationale"))
            (flatten (list
              (err (not (string= rid cid)) (concat cid ":rationale_id_mismatch"))
              (err (not (string= verdict (text f "verdict"))) (concat cid ":verdict_mismatch"))
              (err (not (string= au (text c "authority"))) (concat cid ":authority_mismatch"))
              (err (not (nonblank assessor)) (concat cid ":assessor_required"))
              (err (not (string= assessor (text f "assessor"))) (concat cid ":assessor_mismatch"))
              (err (not (nonblank expl)) (concat cid ":explanation_required"))
              (err (and (one-of verdict (list "pass" "fail")) (not (refs-ok refs))) (concat cid ":evidence_refs_required"))
              (err (and (one-of verdict (list "fail" "unknown")) (not (nonblank rev))) (concat cid ":revision_guidance_required"))
              (err (and (string= verdict "pass") (not (nonblank rein))) (concat cid ":reinforcement_guidance_required"))))))))
  (define map-criteria
    (lambda (cs fs rs)
      (if (is_null cs)
          (list)
          (let ((cid (text (car cs) "id")))
            (append
              (if (is_null (find-by-criterion cid fs))
                  (list (concat cid ":missing_finding"))
                  (criterion-errors (car cs) (find-by-criterion cid fs) (find-by-criterion cid rs)))
              (map-criteria (cdr cs) fs rs))))))
  (define extra-rationale-errors
    (lambda (rs cids)
      (if (is_null rs)
          (list)
          (let ((rid (text (car rs) "criterion_id")))
            (append
              (flatten (list
                (err (not (nonblank rid)) "rationale_blank_criterion_id")
                (err (and (nonblank rid) (not (member rid cids))) (concat "extra_rationale:" rid))
                (err (> (count-id rid (rationale-ids rs)) 1) (concat "duplicate_rationale:" rid))))
              (extra-rationale-errors (cdr rs) cids))))))
  (let ((cs (if (listp criteria) criteria (list)))
        (fs (if (listp findings) findings (list)))
        (r (if (listp rationale) rationale (list)))
        (dr (if (listp decision_receipt) decision_receipt (list))))
    (let ((rs (let ((v (field r "criterion_rationales"))) (if (listp v) v (list))))
          (cids (ids-of cs)))
      (let ((rids (rationale-ids rs))
            (errs (flatten (list
                    (err (not (and (listp criteria) (not (is_null criteria)))) "criteria_required")
                    (err (not (and (listp findings) (not (is_null findings)))) "findings_required")
                    (err (not (and (listp rationale) (not (is_null rationale)))) "rationale_required")
                    (err (not (and (listp decision_receipt) (not (is_null decision_receipt)))) "decision_receipt_required")
                    (err (not (nonblank subject_digest)) "subject_digest_required")
                    (err (not (nonblank pack_version)) "pack_version_required")
                    (err (not (nonblank (text r "assessment_id"))) "assessment_id_required")
                    (err (not (nonblank (text r "rationale_author"))) "rationale_author_required")
                    (err (not (nonblank (text r "dispute_path"))) "dispute_path_required")
                    (err (not (string= (text r "subject_digest") subject_digest)) "subject_mismatch")
                    (err (not (string= (text r "pack_version") pack_version)) "pack_version_mismatch")
                    (err (not (string= (text r "decision_status") (text dr "status"))) "decision_status_mismatch")
                    (err (not (or (eq (field r "blocks_selection") t) (eq (field r "blocks_selection") false))) "blocks_selection_invalid")
                    (err (not (or (eq (field dr "blocks_selection") t) (eq (field dr "blocks_selection") false))) "decision_blocks_selection_invalid")
                    (err (not (eq (field r "blocks_selection") (field dr "blocks_selection"))) "blocks_selection_mismatch")
                    (err (one-of (text dr "status") (list "invalid_inputs" "invalid_findings")) "decision_not_rationale_eligible")
                    (err (not (listp (field r "residual_unknowns"))) "residual_unknowns_not_array")
                    (err (not (listp (field r "declared_assumptions"))) "declared_assumptions_not_array")
                    (err (not (listp (field r "advisory_flags"))) "advisory_flags_not_array")
                    (map-criteria cs fs rs)
                    (extra-rationale-errors rs cids)
                    (err (not (= (length cids) (length rids))) "rationale_count_mismatch")
                    (if (eq (field dr "blocks_selection") t)
                        (flatten (list
                          (err (not (refs-ok (field r "blocking_reasons"))) "blocking_reasons_required")
                          (err (not (refs-ok (field r "revision_guidance"))) "revision_guidance_required")))
                        (flatten (list
                          (err (not (refs-ok (field r "future_work_guidance"))) "future_work_guidance_required")
                          (err (not (nonblank (text r "confidence_basis"))) "confidence_basis_required"))))))))
        (list (list "status" (if (is_null errs) "valid" "invalid"))
              (list "errors" errs)
              (list "criteria_count" (length cs))
              (list "rationale_count" (length rs)))))))
```

- env: `{ "criteria": <Criterion array>, "findings": <Finding array>, "decision_receipt": <RUBRIC-DECISION-1 receipt>, "rationale": <DecisionRationale object>, "subject_digest": <string>, "pack_version": <string> }`
- receipts:

```lisp-receipts
{"gate":"RUBRIC-RATIONALE-1","case":"valid-pass","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"pass","assessor":"ci"},{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate passed","revision_guidance":"","reinforcement_guidance":"keep the check"},{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"valid","errors":[],"criteria_count":2,"rationale_count":2}}
{"gate":"RUBRIC-RATIONALE-1","case":"valid-fail","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"fail","assessor":"ci"},{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"failed_deterministic_gate","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"failed_deterministic_gate","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"fail","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate failed","revision_guidance":"fix g1","reinforcement_guidance":""},{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"quality failed","revision_guidance":"rework q1","reinforcement_guidance":""}],"blocking_reasons":["g1 failed"],"revision_guidance":["fix g1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"valid","errors":[],"criteria_count":2,"rationale_count":2}}
{"gate":"RUBRIC-RATIONALE-1","case":"missing-criterion-rationale","env":{"criteria":[{"id":"g1","class":"gate","authority":"deterministic"},{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"g1","verdict":"pass","assessor":"ci"},{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"g1","verdict":"pass","authority":"deterministic","assessor":"ci","evidence_refs":["e1"],"explanation":"gate passed","revision_guidance":"","reinforcement_guidance":"keep the check"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:missing_rationale","rationale_count_mismatch"],"criteria_count":2,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"verdict-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"mandatory_quality_not_passed","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":["q1 failed"],"revision_guidance":["rework q1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:verdict_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"pass-missing-reinforcement","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":""}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:reinforcement_guidance_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"fail-missing-revision","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"fail","assessor":"alice"}],"decision_receipt":{"status":"mandatory_quality_not_passed","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"mandatory_quality_not_passed","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"fail","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"quality failed","revision_guidance":"","reinforcement_guidance":""}],"blocking_reasons":["q1 failed"],"revision_guidance":["rework q1"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["q1:revision_guidance_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"pass-missing-future-guidance-and-confidence","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["future_work_guidance_required","confidence_basis_required"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"subject-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s2","pack_version":"1.0.0","decision_status":"ready_for_human_review","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["subject_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"decision-status-mismatch","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"ready_for_human_review","blocks_selection":false,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"below_rubric_threshold","blocks_selection":false,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":[],"revision_guidance":[],"future_work_guidance":["repeat the evidence"],"confidence_basis":"all required conditions established","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["decision_status_mismatch"],"criteria_count":1,"rationale_count":1}}
{"gate":"RUBRIC-RATIONALE-1","case":"invalid-decision-not-eligible","env":{"criteria":[{"id":"q1","class":"quality","authority":"named_human"}],"findings":[{"criterion_id":"q1","verdict":"pass","assessor":"alice"}],"decision_receipt":{"status":"invalid_findings","blocks_selection":true,"human_closure_required":true},"rationale":{"assessment_id":"a1","subject_digest":"s1","pack_version":"1.0.0","decision_status":"invalid_findings","blocks_selection":true,"rationale_author":"assembler","dispute_path":"review","criterion_rationales":[{"criterion_id":"q1","verdict":"pass","authority":"named_human","assessor":"alice","evidence_refs":["e2"],"explanation":"criterion met","revision_guidance":"","reinforcement_guidance":"repeat the evidence"}],"blocking_reasons":["invalid findings"],"revision_guidance":["repair findings"],"future_work_guidance":[],"confidence_basis":"","residual_unknowns":[],"declared_assumptions":[],"advisory_flags":[]},"subject_digest":"s1","pack_version":"1.0.0"},"expected":{"status":"invalid","errors":["decision_not_rationale_eligible"],"criteria_count":1,"rationale_count":1}}
```

## Appendix B. Representative receipts

These are compact representations of the live checks described in §6.3. The
implementation re-ran them against the embedded forms and pasted the actual
outputs in the implementation report.

| Gate | Case | Expected result |
|---|---|---|
| `RUBRIC-ELICIT-1` | done-evidence-fed | `done` |
| `RUBRIC-ELICIT-1` | draft-receipt-invalid-revises | `revise_draft` |
| `RUBRIC-ELICIT-1` | compose-receipt-invalid-revises | `revise_draft` |
| `RUBRIC-ELICIT-1` | three-passes-stop | `stop_and_report` |
| `RUBRIC-ELICIT-1` | two-calibration-rounds-stop | `stop_and_report` |
| `RUBRIC-ELICIT-1` | open-unknown-continues | `continue_interview` |
| `RUBRIC-ELICIT-1` | contested-criterion-blocks-done | `continue_interview` |
| `RUBRIC-ELICIT-1` | rejected-decision-not-approved | `continue_interview` |
| `RUBRIC-ELICIT-1` | blank-approver-not-approved | `continue_interview` |
| `RUBRIC-ELICIT-1` | blank-residual-risk-not-approved | `continue_interview` |
| `RUBRIC-ELICIT-1` | negative-passes-invalid | `invalid_inputs` |
| `RUBRIC-ELICIT-1` | null-human-decision-invalid | `invalid_inputs` |
| `RUBRIC-DOMAIN-1` | consumer-medicine-valid | `valid` |
| `RUBRIC-DOMAIN-1` | firmware-patch-valid | `valid` |
| `RUBRIC-DOMAIN-1` | generic-invalid | `invalid errors=core_version_mismatch;profile_ref_mismatch;anchors_invalid;branches_invalid;branch_child_count_mismatch;leaves_invalid` |
| `RUBRIC-DRAFT-1` | valid-pack | `valid` |
| `RUBRIC-DRAFT-1` | checks-only | `valid` |
| `RUBRIC-DRAFT-1` | expert-only | `valid` |
| `RUBRIC-DRAFT-1` | advisory-only-invalid | `invalid errors=acceptance_condition_required` |
| `RUBRIC-DRAFT-1` | mandatory-ai-is-invalid | `invalid errors=q1:mandatory_quality_cannot_be_advisory;threshold_requires_scored_quality` |
| `RUBRIC-DRAFT-1` | invalid-pack | `invalid errors=domain_profile_ref_required;g1:gate_authority_must_be_deterministic;duplicate_id:q1;q1:bad_weight;duplicate_id:q1;bad_threshold;human_closure_required` |
| `RUBRIC-COMPOSE-1` | valid-partition | `valid` |
| `RUBRIC-COMPOSE-1` | orphan-source-ref | `invalid errors=c2:orphan_source_ref:l9;uncovered_leaf:l2` |
| `RUBRIC-COMPOSE-1` | uncovered-leaf | `invalid errors=uncovered_leaf:l2` |
| `RUBRIC-COMPOSE-1` | double-counted-leaf | `invalid errors=double_counted_leaf:l1;uncovered_leaf:l2` |
| `RUBRIC-COMPOSE-1` | missing-source-refs | `invalid errors=c1:source_refs_required;uncovered_leaf:l1` |
| `RUBRIC-COMPOSE-1` | missing-confirmed-by | `invalid errors=c1:confirmed_by_required` |
| `RUBRIC-COMPOSE-1` | confirmed-by-mismatch | `invalid errors=c1:confirmed_by_mismatch` |
| `RUBRIC-COMPOSE-1` | empty-criteria | `invalid errors=criteria_required;uncovered_leaf:l1` |
| `RUBRIC-COMPOSE-1` | blank-source-ref | `invalid errors=c1:blank_source_ref;uncovered_leaf:l1` |
| `RUBRIC-COMPOSE-1` | duplicate-leaf-id | `invalid errors=duplicate_leaf_id:l1;duplicate_leaf_id:l1` |
| `RUBRIC-COMPOSE-1` | missing-leaves | `invalid errors=leaves_required;c1:orphan_source_ref:l1` |
| `RUBRIC-COMPOSE-1` | multi-leaf-criterion-partition-valid | `valid` |
| `RUBRIC-EMIT-1` | all-valid-emits | `emit` |
| `RUBRIC-EMIT-1` | domain-invalid-blocks | `blocked errors=domain_not_valid` |
| `RUBRIC-EMIT-1` | draft-invalid-blocks | `blocked errors=draft_not_valid` |
| `RUBRIC-EMIT-1` | compose-invalid-blocks | `blocked errors=compose_not_valid` |
| `RUBRIC-EMIT-1` | all-invalid-blocks | `blocked errors=domain_not_valid;draft_not_valid;compose_not_valid` |
| `RUBRIC-EMIT-1` | empty-receipts-block | `blocked errors=domain_not_valid;draft_not_valid;compose_not_valid` |
| `RUBRIC-FINDINGS-1` | valid-findings | `valid` |
| `RUBRIC-FINDINGS-1` | required-evidence-unknown | `valid` |
| `RUBRIC-FINDINGS-1` | advisory-excluded-and-mandatory-failure-counted | `valid` |
| `RUBRIC-FINDINGS-1` | missing-extra-unknown-disqualifier | `invalid errors=q1:missing_finding;extra_finding:x1` |
| `RUBRIC-FINDINGS-1` | anchored-rating-out-of-range | `invalid errors=q2:bad_rating` |
| `RUBRIC-DECISION-1` | ready-for-human-review | `ready_for_human_review` |
| `RUBRIC-DECISION-1` | checks-only | `ready_for_human_review` |
| `RUBRIC-DECISION-1` | expert-only | `ready_for_human_review` |
| `RUBRIC-DECISION-1` | unknown-feedback-only | `ready_for_human_review_with_advisory_flags` |
| `RUBRIC-DECISION-1` | unknown-mandatory | `required_condition_not_established` |
| `RUBRIC-DECISION-1` | unknown-check | `required_condition_not_established` |
| `RUBRIC-DECISION-1` | unknown-agreed-score | `score_threshold_not_established` |
| `RUBRIC-DECISION-1` | below-agreed-score | `below_rubric_threshold` |
| `RUBRIC-DECISION-1` | exact-agreed-score | `ready_for_human_review` |
| `RUBRIC-DECISION-1` | voided-by-disqualifier | `voided_by_disqualifier` |
| `RUBRIC-DECISION-1` | invalid-findings | `invalid_findings` |
| `RUBRIC-DECISION-1` | high-score-cannot-mask-mandatory-failure | `mandatory_quality_not_passed` |
| `RUBRIC-DECISION-1` | unresolved-disqualifier-blocks-without-voiding | `blocked_by_unknown_disqualifier` |
| `RUBRIC-DECISION-1` | advisory-ai-cannot-block-human-review | `ready_for_human_review_with_advisory_flags` |
| `RUBRIC-ACTIVATE-1` | activatable | `activatable` |
| `RUBRIC-ACTIVATE-1` | not-activatable | `not_activatable errors=domain_invalid;calibration_not_passed;below_calibration_threshold;insufficient_calibration_samples;judge_id_required;judge_protocol_required;evaluation_report_required;calibration_version_mismatch;validity_audit_required;validator_domain_mismatch;validation_version_mismatch;independent_validation_required;known_answer_validation_required;adjudication_incomplete;validation_residual_unknowns;validity_claims_required;rationale_revision_test_required;human_decision_not_approved;human_approver_required;human_residual_risk_required;open_unknowns` |
| `RUBRIC-RATIONALE-1` | valid-pass | `valid` |
| `RUBRIC-RATIONALE-1` | valid-fail | `valid` |
| `RUBRIC-RATIONALE-1` | missing-criterion-rationale | `invalid errors=q1:missing_rationale;rationale_count_mismatch` |
| `RUBRIC-RATIONALE-1` | verdict-mismatch | `invalid errors=q1:verdict_mismatch` |
| `RUBRIC-RATIONALE-1` | pass-missing-reinforcement | `invalid errors=q1:reinforcement_guidance_required` |
| `RUBRIC-RATIONALE-1` | fail-missing-revision | `invalid errors=q1:revision_guidance_required` |
| `RUBRIC-RATIONALE-1` | pass-missing-future-guidance-and-confidence | `invalid errors=future_work_guidance_required;confidence_basis_required` |
| `RUBRIC-RATIONALE-1` | subject-mismatch | `invalid errors=subject_mismatch` |
| `RUBRIC-RATIONALE-1` | decision-status-mismatch | `invalid errors=decision_status_mismatch` |
| `RUBRIC-RATIONALE-1` | invalid-decision-not-eligible | `invalid errors=decision_not_rationale_eligible` |

## Appendix C. Adversarial review record

### C.1 Methods and verdicts

| Method | Challenge posed | Verdict and evidence | Revision forced |
|---|---|---|---|
| `logic` | Does the composition entail domain generality and domain focus? | **Claim rejected relative to the premises.** LOG-1 accepted the labels `deductive/certain` and `categorical/plausible`. LOG-3 returned `true` for `Domain → GenericDraft → RubricPack`, which proves only nominal composability. No focus morphism or `DomainProfile` object was exhibited. | Added `DomainProfile`, `RUBRIC-DOMAIN-1`, and the explicit "domain-neutral container" claim. |
| `patterns` | Is "same core, many domains" a scale-invariant or self-organized-critical pattern? | **Refused.** The route found an open design trade-off with no scaling window, order parameter, time series, or intervention. No dynamical analogy is used as evidence. | No pattern claim appears in the design. |
| `grill-me` | Separate-examiner challenge of domain generality, domain focus, and imported ideas. | Examiner session `f251c4fb-658c-45d7-b5e7-841c4fd4ad77`, five batches, final demonstrated level 4. Domain-focusing and domain-generality answers were Solid; imported-ideas area was Partial because answer 12 initially lacked evidence locators, repaired in answer 15. | Narrowed the generality claim; added independent validation and finite adjudication; made Fermi/EQM optional, expert-vetoed probes. |
| `kata-improvement` | One bounded PDCA experiment against the missing focusing mechanism. | Baseline `structural_checks_passed = 0/8`; target 8. After the revision, `bash /tmp/rubric-spec-check.sh` returned 8/8 and `KI-3` returned `target_attained`, `gap_to_target = 0`, `improvement = 8`. | The revision in this document. The metric is structural presence, not semantic quality. |
| `eqm` | Can the predictive 12 supply domain-focusing criteria? | **No.** EQM is scoped to forecast rationales with a forecast probability; its red-flag signal is asymmetric. Marker definitions can supply optional challenge questions only. | Added `confirmation_bias`, `simplification_bias`, `gut_based`, `extreme_confidence`, `speculative_terms`, `fact_based`, `statistical_reasoning`, and `concrete_reasoning` as expert-vetoed meta-prompts; prohibited non-forecast scoring and criterion import. |
| `superforecasting` | Which stages supply a focusing mechanism? | Stage 0 triage, stage 1 bounded Fermi questions, stage 2 source-bound reference classes, stage 6 calibration, stage 7 record, and the separate forecast-quality gate transfer structurally. Probability, Brier, Bayesian-weight, and synthetic-prior semantics do not. | Added domain triage, optional bounded decomposition, no-synthetic-prior rule, and independent validation/record requirements. |

### C.2 Revisions made

1. Replaced the implicit universality claim with the **domain-neutral
   container** claim.
2. Added `DomainProfile` and `RUBRIC-DOMAIN-1`, including live medical and
   firmware profiles and an invalid generic profile.
3. Added `ValidationRecord` and extended `RUBRIC-ACTIVATE-1` so independent
   known-answer validation, domain match, version match, adjudication, and
   residual unknowns are explicit.
4. Added `domain_profile_ref` to the pack and `RUBRIC-DRAFT-1`.
5. Made Fermi question generation and EQM meta-prompts optional,
   expert-vetoed probes with negative-transfer removal rules.
6. Added explicit scope limits for conditional, sequential, and disjunctive
   standards and for opaque omnibus predicates.
7. Added cross-domain trials for consumer medicine and firmware patching,
   plus a forecast-rationale trial only when that domain is selected.
8. Added domain-mismatch, negative-transfer, and unsupported-semantics stop
   conditions.

### C.3 Residual limits and falsifiers

- **No real cross-domain validation yet.** The medical and firmware profiles
  are specification fixtures, not evidence that experts accept the packs.
  Falsifier for the reuse claim: the same core needs domain-specific edits, or
  experts reject the criteria as unfit in either domain.
- **Structural gates do not establish semantic fit.** A complete, consistent,
  wrongly scoped profile can pass `RUBRIC-DOMAIN-1`. The independent
  `ValidationRecord` and human decision are required, and can still be wrong.
- **Optional probes are unvalidated.** Fermi or EQM prompts that produce
  artificial branches, redundant criteria, lower agreement, or verbose
  boilerplate must be removed. If every accepted branch was already supplied
  by the expert, the probe has no independent focusing power.
- **Validator independence is not mechanically proven.**
  `validator_domain_match` is an assertion. The human approver must inspect
  provenance; otherwise activation remains blocked.
- **Native semantics remain bounded.** Conditional criteria, ordered traces,
  and disjunctive acceptance profiles need a core extension or a disclosed
  human-only limitation. An omnibus gate is not native support.
- **Agreement is not validity.** The finite validation stop is procedural. It
  does not prove label truth, completeness, independence, or future drift.

### C.4 Kata measurement

| Metric | Before | Target | After |
|---|---:|---:|---:|
| `structural_checks_passed` | 0/8 | 8/8 | 8/8 |
| `domain_focusing_gates` | 0 | 1 | 1 (`RUBRIC-DOMAIN-1`) |
| `cross_domain_trials` specified | 0 | 2 | 2 (medicine, firmware) |
| `validated_gate_forms` | 5 | 6 | 6 |

`KI-3` over the focus metric returned:

```json
{"verdict":"target_attained","problems":[],"focus_metric":"structural_checks_passed","metric_before":0,"metrics_target":8,"metric_after":8,"gap_to_target":0,"improvement":8,"experiment":1}
```

This is a structural revision result. It is not a claim of domain validity,
expert acceptance, or improved rubric quality.

---

**Implementation boundary restated:** this document records the implemented
skill, templates, data contracts, and gates. It creates no board or storage
artifact and activates nothing. Activation requires separate explicit
approval.

## Architecture addendum (2026-12-04, loader-cap refactor)

The implemented skill is split so `SKILL.md` is a process surface, not a
logic tarball:

| Resource | Role |
|---|---|
| `.agents/skills/elicit-rubric/SKILL.md` | Process, bounded loop, step instructions, and the `RUBRIC-ELICIT-1` convergence form |
| `.agents/skills/elicit-rubric/gates.md` | Deterministic gate forms and `lisp-receipts` |
| `.agents/skills/elicit-rubric/gate-docs.md` | Gate environment contracts and decision precedence |
| `.agents/skills/elicit-rubric/data-contracts.md` | Record shapes and semantic boundaries |
| `.agents/skills/elicit-rubric/references.md` | Reference models and what each does/does not justify |
| `.agents/skills/elicit-rubric/board-spec.md` | Draft-only board construction rules |
| `kask/registry/templates/elicit-rubric/draft.j2` | Deterministic draft rendering |
| `kask/registry/templates/elicit-rubric/interview-step.j2` | Step-specific question and required-output structure |
| `kask/registry/templates/elicit-rubric/rationale.j2` | Deterministic assessment-rationale rendering |
| `kask/registry/templates/elicit-rubric/execution.j2` | Deterministic stage-aware execution worksheet |

The trigger was the 100 KB `SKILL.md` loader cap: the monolithic file reached
121,447 bytes and was rejected at index time. The refactor keeps deterministic
logic in Lisp, presentation in Jinja, and reference material in companion
files. Validation at the time of the addendum: `check-skill-lisp-forms.sh`
0 defects; skill-corpus prescreen, S9/S10 sweep, and template contract audit
0 flagged; all three templates render on known contexts.

Runner enforcement and the native conditional/sequential/disjunctive
acceptance-profile extension remain separately gated work. The
`RUBRIC-RATIONALE-1` gate, its receipts, and `rationale.j2` are implemented
and validated; activation remains separately gated.