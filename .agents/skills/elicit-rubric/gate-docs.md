# elicit-rubric gate environment and precedence

Companion to `SKILL.md`; read with `gates.md`.

The runtime counterpart of these gates is `hkask-rubric`
(`kask/crates/hkask-rubric/`). `RUBRIC-FINDINGS-1`, `RUBRIC-DECISION-1`, and
`RUBRIC-RATIONALE-1` remain the authoring-time structural oracle; the Rust
runtime applies the same authority, execution-stage, decision, and rationale
rules to WoN, goal, and experiment records.

## Deterministic gates

Every call supplies the following environment keys. A missing key is an
input error, not a default.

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
| `RUBRIC-ANALYTIC-1` | `descriptors` array; `criteria` array; `profile` object |
| `RUBRIC-ANALYTIC-EMIT-1` | `domain_receipt`, `draft_receipt`, `compose_receipt`, `analytic_receipt` objects; `descriptors` array (the exact array passed to the draft render) |

`RUBRIC-ANALYTIC-1` is the optional analytic-descriptor structural gate. It
requires 1–7 descriptors, globally unique descriptor ids, distinct links to
existing binary quality criteria, and expert independence/priority
confirmations. It produces no score, verdict, or acceptance signal. Analytic
runs use `RUBRIC-ANALYTIC-EMIT-1`; non-analytic runs keep `RUBRIC-EMIT-1`.
`RUBRIC-ANALYTIC-1` also emits a deterministic `descriptor_signature` over
the render-affecting descriptor fields. `RUBRIC-ANALYTIC-EMIT-1` recomputes
that signature from `descriptors` and blocks a stale or mismatched receipt
(`analytic_receipt_descriptor_mismatch`). The signature is a structural
equality key, not a cryptographic digest.

`RUBRIC-ACTIVATE-1` has no `human_approval` input. Its human-authority check
is the `validation.human_decision` object: `decision` must be `approved`,
`approver` must be nonblank, and `residual_risk` must be nonblank. A caller
cannot substitute a boolean for that record.

### Decision precedence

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


## Gate forms and receipts

The complete deterministic gate forms and their `lisp-receipts` live in
`gates.md` in this skill directory. Read that file before calling a gate.
The production checker scans `SKILL.md` files and templates; run
`bash kask/scripts/check-elicit-rubric-gates.sh` to execute this companion's
forms and receipts through the same walker. Keep each form and its receipts
together.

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
| `RUBRIC-ANALYTIC-1` | Optional analytic descriptor shape, binary-quality links, expert checks, role consistency, batch bound |
| `RUBRIC-ANALYTIC-EMIT-1` | Analytic-run render eligibility from the three base receipts plus a non-empty valid analytic receipt |

