# elicit-rubric data contracts

Companion to `SKILL.md`. The deterministic gates in `gates.md` enforce the structural subset; the template/JSON-Schema layer owns lexical and nested-shape obligations.

**Runtime home.** The runtime subset of these contracts — criterion authority,
findings coverage, graduated execution, decision precedence, and rationale
validation — is implemented in the pure `hkask-rubric` crate
(`kask/crates/hkask-rubric/`). WoN, goals, and experiments adapt their
protocol-specific records to `hkask_rubric::RubricAssessment`; this skill
remains the human authoring/elicitation surface and the structural gate
oracle. The two must not drift: a change to the runtime contract updates the
gates and their receipts in the same change.

## Runtime mapping: authoring contract vs runtime subset

The skill owns the full authoring and governance contract. `hkask-rubric` owns
the protocol-neutral runtime subset. They are related, but they are not the
same record shape.

| Authoring/envelope concept | Runtime counterpart |
|---|---|
| `RubricPack` | No direct runtime type. The pack remains the versioned authoring/governance container; a caller supplies its criteria and execution plan to `RubricAssessment`. |
| `Criterion` | `hkask_rubric::Criterion` keeps `id`, `class`, `statement`, `authority`, `weight`, `tier`, `scale`, `evidence_rule`, and optional `verifiability_risks` (`kask/crates/hkask-rubric/src/types.rs:79-95`). Anchors, examples, source refs, expert quotes, and elicitation metadata remain authoring-side obligations. |
| `AnalyticDescriptor` | No runtime type. Authoring-only view linking two binary quality criteria; it supplies no runtime score, verdict, or acceptance semantics. |
| `Finding` | `hkask_rubric::Finding` uses `evidence_refs`, `note`, `produced_by`, `confirmed_by`, optional `rating`, and optional `judgment_delta` (`kask/crates/hkask-rubric/src/types.rs:179-195`). `evidence_count`, `subject_digest`, and `pack_version` are envelope/gate bindings, not runtime fields. |
| `DecisionRule` | `compute_decision` derives a `DecisionReceipt` from criteria, findings, and the optional threshold; `human_closure_required` is always true (`kask/crates/hkask-rubric/src/validate.rs:427-467`). |
| `Assessment` | `hkask_rubric::RubricAssessment` is `{criteria, execution, findings, decision, rationale, limitations}` (`kask/crates/hkask-rubric/src/types.rs:261-269`). Protocol envelopes add their own ids, subject digests, versions, and outcomes. |
| `Worksheet` / `WorksheetRow` | `hkask_rubric::Worksheet` and `WorksheetRow` are the stage-aware projection (`kask/crates/hkask-rubric/src/types.rs:271-290`). |
| `DecisionRationale` | `hkask_rubric::DecisionRationale` is the protocol-neutral rationale (`kask/crates/hkask-rubric/src/types.rs:238-259`). Envelope-only ids, digests, status, and author fields stay in the outer protocol record. |

## Reference-model anchors for the analytical patterns

These anchors justify the shape of the method; they do not validate a
particular rubric or assessment. `references.md` carries the fuller
boundaries and bibliography.

| Pattern | Anchor | Runtime expression |
|---|---|---|
| Non-compensatory gates, disqualifiers, and weighted quality | OECD & European Union (2008), *Handbook on Constructing Composite Indicators*; the local `RUBRIC-VERDICT-1` lineage (`references.md:15`) | `compute_decision` precedence (`kask/crates/hkask-rubric/src/validate.rs:427-467`) |
| Non-substitutable deterministic / pinned-AI / named-human authority | Local fish papers' A4 authority separation; *Magnifica Humanitas* §102–107 on accountability | `Authority` and criterion validation (`kask/crates/hkask-rubric/src/types.rs:12-20`; `kask/crates/hkask-rubric/src/validate.rs:32-137`) |
| Graduated execution with human closure | *Magnifica Humanitas* §148–156 on augmenting rather than de-skilling work; the co-research charter's collaboration test | `ExecutionStage`, `validate_execution`, and `Worksheet` (`kask/crates/hkask-rubric/src/types.rs:96-114`; `kask/crates/hkask-rubric/src/validate.rs:147-318`) |
| Standard setting as policy, not mechanical truth | Ricker (2006); Peterson et al. (2011), summarized at `references.md:21` | `DecisionRule.threshold` requires the standard-setting record described below |
| Rubric anatomy and validity | Brookhart (2013, 2018); Stevens & Levi (2013); AERA/APA/NCME *Standards* (2014) | Criteria, evidence rules, findings, and the bounded interpretation of a decision |
| Expert disagreement and dispute | Arora et al., *HealthBench* (2025), as analyzed in `~/Documents/zk-data/fish-papers/07-notes-on-architectural-grounding.md:174-194,288-294` | `dispute_path`, residual unknowns, declared assumptions, and named authorship in the rationale (`kask/crates/hkask-rubric/src/types.rs:238-259`) |
| Conditions of satisfaction | Winograd & Flores (1986/1987), as carried by the local fish papers and `references.md:51-53` | Frozen criteria precede findings; a rationale cannot add a criterion after the work is seen |

## Data contracts

### `RubricPack`

| Field | Type | Rule |
|---|---|---|
| `id` | string | Nonblank; lexical pattern `^[a-z_][a-z0-9_]*$` is a template/JSON-Schema obligation. |
| `version` | string | Nonblank; changes create a successor, never a silent edit. |
| `scope` | string | One bounded artifact class and decision context. |
| `author` | string | Named accountable expert. |
| `domain_profile_ref` | string | Required `<domain_id>@<profile_version>` reference to the profile that supplies domain content. |
| `acceptance_authority` | object, optional | `{legal_context, jurisdiction, principal, agent, attribution_basis, acceptance_act, dispute_path}` for delegated or contractual acceptance. `jurisdiction` may be `not_applicable`; a rubric outcome is evidence for, never equivalent to, legal acceptance. |
| `status` | string | `draft`, `approved_for_draft_board`, or `active`. The skill never emits `active`. |

### `Criterion`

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
| `elicitation_method` | string | `contrastive_case`, `critical_incident`, `repertory_grid`, `delphi`, `cognitive_task_analysis`, `hard_condition`, `analytic_descriptor`, or `other`. |
| `case_id` | string | The eliciting case or artifact; nonblank when the criterion came from a concrete case. |
| `expert_quote` | string | The expert's own words supporting the criterion; nonblank for elicited criteria. |
| `contrast_type` | string | `good`, `bad`, `borderline`, or `not_applicable`. |
| `tier` | string | Quality only: `mandatory` requires a pass independently of the score; `optional` has no independent pass requirement. Advisory AI qualities must be `optional`. |
| `contested` | boolean, optional | `true` when expert disagreement or a probe conflict remains unresolved. |
| `contested_reason` | string, optional | Required and nonblank when `contested` is `true`; records the disagreement and the human-only/adjudication path. |
| `verifiability_risks` | array, optional | Unique subset of `long_feedback_loop`, `generalization_risk`, `open_world_judgment`, `confounded_outcome`. A criterion with `open_world_judgment` or `confounded_outcome` cannot use `deterministic` authority alone (`RUBRIC-DRAFT-1` and `hkask_rubric::validate_criteria`). |

**Hard-to-verify routing (WoN v1 compatible).** When `verifiability_risks` carries `open_world_judgment` or `generalization_risk`, require an attestable 3-field **Decision Trace** (`decision`, `rejected_alternative`, `falsifier_checked`) inside the companion WoN `Methodology` (`checkability: attestable`) — zero change to `won-v1` wire schemas. Criteria carrying `confounded_outcome` stay out of WoN settlement conditions and route to a delayed calibration hook instead.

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

### `AnalyticDescriptor` (authoring-only)

An analytic descriptor pairs two independently checkable binary quality
criteria in one explicit context. It is a presentation/elicitation record,
not a runtime `hkask_rubric` type and not an alternative decision rule. There
are 1–7 descriptors per batch.

| Field | Type | Rule |
|---|---|---|
| `id` | string | Nonblank and unique across all analytic descriptors in the pack. |
| `context` | string | Nonblank scope with an expert-confirmed explicit quantifier. |
| `criterion_a_plus` | string | Nonblank `A+` proposition in the expert's words; must differ from `B`. |
| `criterion_b` | string | Nonblank independent `B` proposition in the expert's words. |
| `a_plus_criterion_id` | string | Existing `quality` criterion with `scale: binary`; distinct from `b_criterion_id`. |
| `b_criterion_id` | string | Existing `quality` criterion with `scale: binary`. |
| `independence_note` | string | Nonblank evidence that each check can pass while the other fails. |
| `independence_confirmed_by` | string | Must equal `profile.recomposition.confirmed_by`. |
| `priority_note` | string | Nonblank reason an `A+`-only result is preferable to a `B`-only result. |
| `priority_confirmed_by` | string | Must equal `profile.recomposition.confirmed_by`. |
| `wording_review_note` | string, optional | Expert disposition of a lexical-screen candidate. |
| `wording_reviewed_by` | string, optional | Expert who accepted a candidate wording; not a machine override. |

The four qualitative labels — Excellent, Achieved, In progress, Not achieved —
are derived only for display from the two linked criteria. They carry no
number, total, cut score, or acceptance authority. Every linked criterion
keeps its own provenance, authority, evidence rule, tier, finding, and
rationale guidance; hard conditions and disqualifiers stay outside the pair.
A criterion may be reused across descriptors only in the same A+/B role:
`RUBRIC-ANALYTIC-1` rejects `a_plus_role_conflict` and `b_role_conflict`.
This keeps the four-level display from asserting contradictory priority.
`RUBRIC-ANALYTIC-1` enforces the structural subset and emits a deterministic
`descriptor_signature` over the render-affecting descriptor fields.
`RUBRIC-ANALYTIC-EMIT-1` requires the same descriptor array as the draft
render, recomputes the signature, and blocks a stale or mismatched receipt
(`analytic_receipt_descriptor_mismatch`). The signature is a structural
equality key, not a cryptographic digest or a security boundary.
`wording-screen.j2` normalizes case and punctuation for candidate lexical
findings; the expert, not the finite term list, decides whether a candidate is
genuinely vague. It also flags A+/B strings that are identical after
normalization as a candidate structural duplicate. `RUBRIC-ANALYTIC-1` still
uses exact `string=` for the byte-identical structural error: punctuation or
wording can change meaning, so normalized identity is expert-reviewed rather
than silently collapsed.

**Analytic enforcement boundary.** `RUBRIC-ANALYTIC-1` enforces descriptor
structure and the linked criteria's `id`, `class`, and `scale`. The base gates
add `statement`, `authority`, `weight`, `tier`, `anchors`, and `evidence_rule`
(`RUBRIC-DRAFT-1`) plus `source_refs` and `confirmed_by` (`RUBRIC-COMPOSE-1`).
The following remain process/template obligations, not Lisp-enforced: the
`analytic_descriptor` value of `elicitation_method`, `case_id`, `expert_quote`,
`contrast_type`, `scale_rationale`, `anchor_clarity`, and
`rationale_guidance`. A caller that omits those fields can still reach an
analytic emit; the final read-back and independent validation are the
safeguard. Do not describe them as gate-enforced.

### `DecisionRule`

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

### `Finding`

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
| `judgment_delta` | object, optional | `{prior_verdict, prior_note, assistance, delta_reason}` preserving the agent's proposal when a named human edits, redirects, or overrides it in `human_mediated` review. Requires `confirmed_by`, nonblank `delta_reason`, `assistance` in `{clarified_spec, redirected_path, overrode_verdict, rescued_artifact}` (never `none`), and `prior_verdict != verdict` when `assistance == overrode_verdict`. |

**Curator learning-loop convention (anti-overfitting).** Confirmed `judgment_delta` records may be distilled into Curator memory via `memory_insert` under `entity: "rubric:<pack-id>"` with `candidate_terms: ["capability:adversarial", "capability:temporal_tracking"]`. A single delta is an episodic observation only; promotion to a `disqualifier` in the next pack version requires ≥2 recurring deltas on the same failure pattern or explicit expert ratification in `gemba-walk`.

Runtime note: `hkask_rubric::Finding` carries `evidence_refs` and `note`
rather than `evidence_count`; `subject_digest` and `pack_version` are
envelope/gate bindings. `produced_by`, `confirmed_by`, and optional
`judgment_delta` carry the execution provenance
(`kask/crates/hkask-rubric/src/types.rs:179-195`).

### `Worksheet` and `WorksheetRow`

`hkask_rubric::Worksheet::from_assessment` projects a validated
`RubricAssessment` into the stage-aware execution surface:

| Field | Type | Rule |
|---|---|---|
| `stage` | string | The assessment's execution stage. |
| `reviewer` | string or null | Required for human-mediated and human-managed runs. |
| `instructions` | string | Stage-specific instructions; deterministic. |
| `rows` | array | One `WorksheetRow` per criterion, in frozen order. |

Each `WorksheetRow` carries `criterion`, `assignment`, `finding`, and `prompt`:

- `automated_agentic_verification`: deterministic and advisory-AI findings are
  shown; named-human criteria have `finding: null` and a deferral prompt.
- `human_mediated`: proposed findings are shown for confirmation, editing, or
  rejection.
- `human_managed`: every `finding` is null; the human records the finding,
  evidence, and rationale. The worksheet never changes the underlying
  assessment.

### `Assessment` and `CalibrationRecord`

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

#### Optional `delayed_hook` (Delayed-Outcome Rubric Calibration)

When a pack carries any criterion with `long_feedback_loop`,
`generalization_risk`, or `confounded_outcome`, `calibration.delayed_hook`
records how delayed real-world outcomes calibrate the rubric without inventing
a new store or conflating settlement with delayed truth:

| Field | Type | Rule |
|---|---|---|
| `horizon_days` | integer | Positive review lag (e.g., `30` or `90`). |
| `discriminating_observation` | string | Observable downstream failure showing a passed deliverable did not hold up. |
| `confounders` | array | External factors separated from decision quality so luck does not penalize settlement or corrupt rubric scoring. |
| `min_sample_size` | integer | Default `5` (minimum sample before claiming rubric miscalibration; honors `forecast_calibration`). |
| `scenario_project_id` | string, optional | Existing `hkask-mcp-scenarios` project id carrying the signpost (`scenario_project_update` indicators) or prospective forecast (`scenario_declare` / `scenario_score`). |

## `DecisionRationale`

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

Runtime note: `hkask_rubric::DecisionRationale` is the protocol-neutral
subset (`kask/crates/hkask-rubric/src/types.rs:238-259`). The
`assessment_id`, `subject_digest`, `pack_version`, `decision_status`,
`blocks_selection`, and `rationale_author` fields above belong to the
authoring/envelope contract; WoN, goals, and experiments supply their own
binding fields around the shared runtime record.

## `CriterionRationale`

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

### `DomainProfile`

| Field | Type | Rule |
|---|---|---|
| `domain_id` | string | Nonblank stable identifier. |
| `profile_version` | string | Nonblank; changes create a successor. |
| `core_version` | string | Must equal the core contract version expected by the gate. Construction constant: `core_version_expected` is the literal `"1.0.0"`; every initial profile carries `core_version: "1.0.0"`. A future core contract change requires a new literal and successor profiles. |
| `artifact_class` | string | The concrete deliverable class, not "any artifact". |
| `decision` | string | The acceptance decision the rubric supports. |
| `scope` | string | Bounded context and exclusions. |
| `anchors` | array | Non-empty `{term, rung, source}` records from `onto_anchor`; coarse or unresolved anchors remain visible. |
| `domain_ontologies` | array | `{name, authority, locator, coverage, pinned}` records naming the established/published ontologies the expert identifies for the domain; empty only when the expert confirms none apply. A load-bearing term left coarse in `anchors` while a named domain ontology defines it must cite that ontology's concept IRI and definition, or record why it does not. |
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
load-bearing terms; (2b) expert identification of established domain
ontologies, recorded in `domain_ontologies`, with coarse terms checked
against them before remaining coarse; (3) source-bound reference-class
selection; (4) optional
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

### `ValidationRecord`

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

