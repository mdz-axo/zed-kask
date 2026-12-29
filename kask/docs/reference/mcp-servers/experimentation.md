---
title: "Experimentation MCP Server Reference"
audience: [developers, architects, agents]
last_updated: 2026-12-29
version: "0.46.0"
status: "Active"
domain: "Composition"
mds_categories: [domain, composition, lifecycle, trust]
---

# Experimentation MCP Server Reference

**Crate:** `kask/mcp-servers/hkask-mcp-experimentation`
**Auto-start:** Yes by default with the full built-in set; `kask.mcp.load_default=false` disables the fleet and `kask.mcp.overrides.experimentation=false` disables this server (server id `experimentation`, `kask/crates/kask_bridge/src/mcp_servers/catalog.rs:348-380@BUILT_IN_MCP_SERVERS`).

The experimentation server is the **experiment registry** for the sharded
experimentation program (the repair plan §P8, extended by the
agentic-scientist-v3 integration, 2026-10-15): the durable record of declared
experiments, their variant lineages with roles, sealed eval contracts, fitness
records, final evaluations, and selection verdicts. It is a registry, not an
executor — fitness entries are recorded report references; the caller asserts
they name real harness runs (the registry stores the declaration, it does not
authenticate the reports).

## Five capabilities

The ten-tool surface is organized around the researcher's lifecycle, not
around storage tables:

1. **Frame the inquiry** — declare the hypothesis, contract, prediction, budget,
   and optional `continues_experiment_id` for a revised inquiry that follows an
   earlier experiment without copying its state.
2. **Qualify the test** — register variant roles and a discriminating baseline,
   then seal exactly one headroom attestation over the eval contract.
3. **Measure within the contract** — record baseline, admission, confirmation,
   and held-out measurements with caller-asserted report references and
   explicitly unverified declared assumptions; the store derives the stage.
4. **Review the search** — read one deterministic `review` block for contract
   state, budget remaining, variant stage coverage, evidence references, and
   resolution, without a ranked winner or adoption recommendation.
5. **Resolve honestly** — record the human-chaired selection or typed
   scientific outcome, with affirmative resolutions requiring a sealed,
   measured experiment and a named `algedonic_reference`.

**Tools:** 10 — `experiment_propose`, `variant_register`, `experiment_seal`, `fitness_record`, `final_evaluation_record`, `selection_record`, `lineage_read`, `population_query`, `experiment_dispatch`, `experiment_dispatch_receipt`.

`experiment_dispatch` records `status: "uncertain"` on a Timeout/Connection and does **not** auto-retry: the provider outcome may be unknown, and replaying the same `step_id` returns the stored receipt without re-dispatch. Re-dispatch with a new `step_id` when a fresh attempt is intended (`kask/mcp-servers/hkask-mcp-experimentation/src/server.rs:1033-1120`). Receipts carry `prompt_tokens`, `completion_tokens`, `total_tokens`, and `usage_reported`; when the provider reports no usage, the token fields stay null and `usage_reported` is false — never a fabricated zero (`server.rs:1085-1091`).

## Settings

`kask.experimentation.reliability` configures the advisory evaluator-reliability
readback. `no_headroom_baseline_pass_rate` is operator-ratified (2026-12-08);
`budget_runs_per_variant` remains a **provisional default**, not calibrated policy:

| Setting | Default | Meaning |
|---|---|---|
| `no_headroom_baseline_pass_rate` | `0.75` | Baseline pass rate at or above which `NoHeadroomRisk` is flagged. Ratified 2026-12-08 over the 17-seal census (0/17 flagged at 0.95, 1/17 at 0.8, 3/17 at 0.75). Must be in `[0,1)`; the seal already rejects `1.0`. |
| `budget_runs_per_variant` | `2` | Minimum `max_runs` per registered variant before `BudgetTooSmall` is flagged. Must be positive. |

The MCP child receives non-default values through
`HKASK_EXPERIMENTATION_RELIABILITY_NO_HEADROOM_BASELINE_PASS_RATE` and
`HKASK_EXPERIMENTATION_RELIABILITY_BUDGET_RUNS_PER_VARIANT` (allowlisted in
`kask/crates/kask_bridge/src/mcp_servers/catalog.rs`). Invalid values are typed
startup errors, never silently clamped. No statistical-significance or
iteration setting exists because the initial model is deterministic rules;
such a setting is added only with the procedure that consumes it.

## The protocol

1. **Declare** — `experiment_propose`: hypothesis, artifact layer (skill |
   prompt_template | tool_schema | regulation_scalar |
   scientific_hypothesis — the general lab notebook, operator
   ruling D2 2026-10-15; five layers, `types.rs` `LAYERS`), genotype refs, eval set, fitness function, noise
   band, **a typed rubric bundle** (P1: non-empty; at least one `metric`
   rubric and one `implementation` or `grounded_report` rubric; optional
   `disqualifier` rubrics naming hard-void Goodhart traps; stable
   snake_case ids; verification in the deterministic evaluator vocabulary —
   contains / not_contains / regex / report_ref; optional pinned `authority`
   in `deterministic | pinned_ai_judge | named_human`, where `kind:
   disqualifier` requires `deterministic` or `named_human` and refuses `None`
   or `pinned_ai_judge`), a pre-registered
   prediction with confidence in [0,1], and an energy budget carrying
   `max_runs`. Optional `design_spec` carries a typed, versioned scientific
   DesignSpec — a JSON object with a non-empty `spec_version` string
   (`types.rs` `validate_design_spec`) — for a `scientific_hypothesis`
   declaration: it is stored, exposed through lineage/population reads, and
   joins the seal fingerprint (a post-seal design edit yields a different
   fingerprint rather than silently reusing a stale design); omit it for a
   legacy artifact experiment. The reserved `eval_set` keys implement the
   verified-count contract (task `52a39301`, operator ruling 2026-12-08).
   The one canonical shape is an object with `eval_set_schema` =
   `eval-set-v1`, `eval_set_unit` (`task | case | rollout | branch | item |
   scenario | problem | other`), and a non-empty `eval_set_items` array. The
   registry counts the array; `eval_set_size` may be omitted, and when
   present it must be a positive integer equal to the counted length. A
   declaration carrying any reserved key but not this shape — including a
   declared size outside it — is `invalid_argument`, so an unverified size
   never enters the registry. A declaration with no reserved key is
   **unknown** — never zero and never inferred. The fields live inside the
   `eval_set` JSON, so the seal fingerprint already covers them. Optional
   `linked_goal_id` joins the
   experiment to a verification goal; its optional forecast is a separate declaration. Optional
   `experiment_key` converges retried calls. Optional
   `continues_experiment_id` names an earlier experiment that this revised
   inquiry follows: the parent must exist, a blank id is refused, and the
   parent keeps its own seal, variants, runs, budget, and resolution — a
   continuation copies none of them. Replay and continuation are different
   questions: an identical keyed retry converges, while a new declaration
   with a new id continues an earlier inquiry. A replay whose continuation
   changed (including a self-reference) is refused. Continuation is inquiry
   metadata, not measurement-contract content, so it does not enter the seal
   fingerprint. An optional id or key is omitted or meaningful: a blank
   string is refused. The declaration is immutable — no tool edits it.
2. **Vary** — `variant_register`: genotype configurations with an optional
   **role** (P4: baseline | challenger | ablation — exactly one baseline per
   experiment; an ablation names its parent variant) and optional parent
   lineage. The first variant moves the experiment to running. A retry under
   the same `variant_key` returns the variant the first call registered, also
   when that variant is the baseline or the experiment has resolved since.
3. **Seal** — `experiment_seal` (P2): freezes the declaration's (eval_set,
   rubrics, fitness_fn, noise_band, design_spec) under a SHA-256 fingerprint
   and records the headroom attestation — the baseline variant, its recorded
   fitness evidence, and **exactly one of** a measured pass rate
   (`baseline_pass_rate`, must be < 1.0; saturation is a typed no-headroom
   refusal that voids via `selection_record`, §5 Q6) **or** a tagged
   `scientific_headroom` criterion `{design_family, criterion, evidence}`
   for a design family with no meaningful binary baseline pass rate
   (single-arm calibration, observational estimation, equivalence; non-empty
   `design_family`/`criterion`, `types.rs`
   `validate_scientific_headroom`). Supplying both or neither is a typed
   refusal. Pre-seal, only the baseline records fitness; post-seal, every
   fitness record cites the seal. An identical retried seal converges; a
   different attempt is a typed refusal. The fingerprint covers the five
   fields exactly as declared, object key order included: the same eval set
   with its keys in another order seals to a different fingerprint.
   Continuation metadata and measurement stages are deliberately outside
   that fingerprint.
4. **Test** — `fitness_record`: fitness — caller-asserted report references plus
   run_count (summed against `budget.max_runs`, typed `budget_exhausted`
   refusal past the ceiling), per-objective scores, and optional non-blank
   `declared_assumptions` provenance. Immutable once written. A run ref a final
   evaluation already used is refused. Optional `kind` is `admission`
   (default) or `confirmation`; the store derives the measurement stage:
   pre-seal baseline fitness is `baseline`, post-seal admission/confirmation
   are `admission`/`confirmation`, and a confirmation without the seal is a
   `failed_precondition`. The caller cannot request `baseline` or `held_out`.
   `runs` and `declared_assumptions` remain separate evidence classes: the
   former are caller-asserted report references, the latter are explicitly
   unverified statements. Legacy rows derive `baseline` when `seal_id` is NULL
   and `admission` otherwise; the additive `stage` column is not backfilled.
5. **Final evaluation** — `final_evaluation_record` (P3): the leading
   variant re-scored on the selection set. Run refs must be disjoint from
   every prior fitness record and final evaluation for the experiment (the
   GEPA feedback/selection split made mechanical) and must not repeat
   within the call; a later fitness record may not reuse one. The server
   compares the ref strings only — it does not open the reports or establish
   that two refs name disjoint tasks; that is the caller's assertion.
   run_count joins the budget ceiling in the same write transaction as the
   insert. The read model labels every final evaluation `held_out`; that
   stage is derived, not caller-selectable. It means the final run refs are
   disjoint, **not** that the final tasks are independent of selection. Call
   a final evaluation task-disjoint confirmation only when the sealed
   `eval_set` separately declares the task identities and the final reports
   map to them; otherwise it is run- or seed-disjoint selection evidence.
6. **Select** — `selection_record`: **exactly one of** a legacy `verdict` —
   selected (naming the winning variant) or rejected (with at least one
   reason) — **or** a typed `scientific_outcome` for a scientific design:
   `rejected | corroborated | evidence_of_practical_equivalence |
   inconclusive | measurement_void | design_void`. A scientific outcome is
   stored as itself, never renamed selected/rejected, and an outcome word in
   the `verdict` field is refused. Supplying both or neither is a typed
   refusal. A named `selected_variant_id` must be a variant of the
   experiment under every resolution. Both outcome classes persist as
   fossils; the first selection resolves the experiment. Every affirmative
   resolution (`selected`, `corroborated`,
   `evidence_of_practical_equivalence`) requires a non-empty
   `algedonic_reference` naming the human review record — the registry
   records the review, it does not replace it. The store, not only the MCP
   adapter, enforces these preconditions: an affirmative resolution needs an
   active seal and at least one recorded fitness/final-evaluation run (on the
   selected variant when one is named). Non-affirmative and void outcomes may
   still resolve an unsealed experiment. On affirmative resolutions,
   every declared `kind: disqualifier` rubric must appear in
   `rubric_outcomes` with `triggered: false` and a
   non-empty `evidence_ref` (omission, missing `evidence_ref`, or `triggered:
   true` is refused as `failed_precondition`); if any declared disqualifier
   carries `authority: "named_human"`, a non-empty `algedonic_reference` naming
   the human review record is also required. `algedonic_reference` names the
   review record that chaired the selection. The server stores the resolution
   and computes no score from it.

Readback: `lineage_read` takes an experiment id or a variant id and returns
the full experiment declaration, its seal, fitness records, final evaluations
and selections; with an experiment id also all variants, with a variant id
that variant's ancestry chain. The experiment record carries the verified
`eval_set_size` / `eval_set_unit` (null when unknown) and
`continues_experiment_id`. Both id forms also
carry a read-only
`reliability` block — a bounded `[0,1]` index (not a probability), named
flags, and a field-citing rationale computed from typed registry state. It is
advisory: it never blocks declaration or sealing, and its thresholds are the
ratified/provisional `kask.experimentation.reliability` settings.

Both id forms also carry the deterministic, read-only `review` block:
`contract` (seal state, fingerprint, headroom), `budget` (`max_runs`,
`recorded_runs`, `remaining_runs`, plus `fitness_final_runs` and
`dispatch_runs`), `variants` (role, parent, stage counts, latest scores),
`evidence` (`evaluator_report_refs` separate from `declared_assumptions`), and
`resolution` (typed outcome and human review reference). `recorded_runs` is
the dispatch-inclusive enforcement total: fitness/final runs plus dispatch
runs, with `remaining_runs` measured against the same ceiling
(`kask/crates/hkask-experimentation/src/read_model.rs:21-64`). A variant read returns its parent experiment's review, matching
reliability semantics. The snapshot does not rank a winner, recommend
adoption, authenticate report references, or turn declared assumptions into
verified facts. Population summaries carry `continues_experiment_id` plus
optional operational health metadata (`expected_progress_interval_days`,
`block_reason`). `population_query` lists compact summaries
(`id`, `hypothesis`, `layer`, `status`, `created_at`, `max_runs`,
`prediction`, optional `linked_goal_id`, optional `continues_experiment_id`,
optional `expected_progress_interval_days`, optional `block_reason`) alongside
a top-level `blocked_queue_depth` map counting blocked running experiments by
reason, newest first (50 by default, at most 200) — the registry's population
view
for the algedonic agenda and the curator's ORIENT.

Every tool refuses an unknown parameter, and the closed vocabularies (layer,
role, verdict, scientific outcome, rubric kind, status) are enumerated in
the input schemas from the constants the handlers check.

## The expectation signal

The `Prediction` type is a pre-registered claim with the experiment's own
confidence — "the tiny controller (§P8.1)". The registry stores the claim,
the confidence and the resolution; it does not score them. The skills that
read the registry compute the per-prediction Brier themselves, through
`lisp_eval` (`eureka-cycle` EUR-2, `self-improvement` SI-3). A linked kanban goal records verification progress, never automatic human closure or duplicate independent forecast weight. The seal adds a
second expectation carriage: the eval contract is fingerprinted before the
challengers run, so the measurement that resolves the claim is provably the
measurement that was declared.

## Architecture

- **Store**: `ExperimentationStore` over the `hkask_storage` database driver
  trait — SQLCipher in production, the in-memory driver in tests. One
  database per server (`HKASK_EXPERIMENTATION_DB` overrides the per-agent
  default). Tables: experiments (with rubrics, max_runs, linked_goal_id,
  `continues_experiment_id`, and the additive guarded
  `eval_set_size INTEGER NULL` / `eval_set_unit TEXT NULL` columns of task
  `52a39301` — existing rows stay NULL = unknown, with no backfill or
  inference), variants (with role), fitness_records (with run_count,
  seal_id, and the additive guarded `stage` column — legacy NULL rows derive
  `baseline` when `seal_id` is NULL and `admission` otherwise, with no
  fabricated backfill), seals
  (UNIQUE experiment_id — one seal per experiment), final_evaluations,
  selection_records. The full schema is declared at creation. One guarded
  additive migration runs at open (`store.rs`
  `migrate_scientific_design_columns`, 2026-10-19): it adds
  `experiments.design_spec` and `selection_records.scientific_outcome` and
  rebuilds `seals` in one transaction so `baseline_pass_rate` may be NULL,
  keeping every existing row. The earlier pre-contract accommodations were
  removed 2026-10-15 under the operator's no-backward-compatibility ruling.
- **Shared read model**: `ExperimentationStore::read_model` loads the
  experiment, seal, variants, fitness records, final evaluations, selections,
  derived budget totals, and reliability's bounded prior-outcome view once.
  `lineage_read` and reliability project that same model; the pure
  `review.rs` projection adds the deterministic `review` block. The read-model
  module is crate-private and the MCP adapter stays a thin serializer.

```mermaid
erDiagram
    EXPERIMENTATION_STORE ||--|| EXPERIMENT_READ_MODEL : "loads"
    EXPERIMENT_READ_MODEL ||--|| REVIEW_SNAPSHOT : "projects"
    EXPERIMENT_READ_MODEL ||--|| RELIABILITY_FEATURES : "projects"
    MCP_LINEAGE_READ ||--|| EXPERIMENT_READ_MODEL : "reads"
    MCP_LINEAGE_READ ||--|| REVIEW_SNAPSHOT : "exposes"
    MCP_SELECTION_RECORD ||--|| SELECTION_INVARIANTS : "delegates"
    EXPERIMENTATION_STORE ||--|| SELECTION_INVARIANTS : "enforces"
```

<!-- DIAGRAM_ALIGNMENT
id: DIAG-PLAN-EXPERIMENTATION-READMODEL-001
verified_date: 2026-12-27
verified_against: kask/crates/hkask-experimentation/src/read_model.rs; kask/crates/hkask-experimentation/src/review.rs; kask/crates/hkask-experimentation/src/reliability.rs; kask/crates/hkask-experimentation/src/store.rs; kask/mcp-servers/hkask-mcp-experimentation/src/server.rs
status: VERIFIED
-->

- **Write transactions**:  each of `variant_register`, `fitness_record`,
  `final_evaluation_record` and `selection_record` re-reads what its insert
  depends on (the experiment is open, one baseline, the seal state, run-ref
  overlap, the run budget) inside the same immediate write transaction as
  the insert, so two concurrent calls cannot both pass a check the other
  invalidates. Affirmative selection's seal and recorded-run preconditions
  live in `record_selection_with_outcomes`, so direct store callers receive
  the same protection as MCP callers; non-affirmative/void resolutions stay
  open on unsealed experiments.
- **Seal fingerprint**: SHA-256 (workspace `sha2`) over the JSON text of
  (eval_set, fitness_fn, noise_band, rubrics, design_spec) in that order,
  each object in its declared key order (the workspace builds `serde_json`
  with `preserve_order`; the text is not key-sorted) — identical
  declarations seal to identical fingerprints, and the computation is pinned
  to fixed digests by `seal_fingerprint_computation_is_pinned`; the headroom arm
  (`baseline_pass_rate` / `scientific_headroom`) round-trips through TEXT
  (Rust's shortest-round-trip f64 Display).
- **Replay convergence**: `experiment_propose` and `variant_register` take
  optional caller keys (UNIQUE + INSERT OR IGNORE); `experiment_seal`
  converges structurally — UNIQUE(experiment_id) plus an args-equality check
  (identical retries return the existing seal; different attempts are typed
  `AlreadySealed` refusals).
- **Errors**: `ExperimentationError` classified per-variant for MCP dispatch
  via `map_experimentation_error` — never a blanket internal. An unknown
  experiment, variant, continuation parent or lineage reference is not_found.
  State refusals (a resolved experiment, a second baseline, budget exhausted,
  not sealed / confirmation before seal / already sealed / citation missing /
  no headroom / baseline not measured) are failed_precondition. Malformed input — a value outside a closed set,
  both or neither headroom form, a blank optional, overlapping run refs, a
  key reused for a different payload — is invalid_argument. A request that
  fails to deserialize (a wrong type, a missing or unknown parameter) is
  refused by the rmcp layer before the handler runs and carries no kind on
  the wire.
- **Health snapshot**: `ExperimentationStore::health_snapshot` returns, per
  experiment, its status, creation time, `last_activity_at` (latest of
  creation, variant registration, seal, fitness record, final evaluation, or
  dispatch receipt), run ceiling, `recorded_runs` (fitness records plus final
  evaluations plus dispatch receipts — the sum the budget refusal uses),
  optional `expected_progress_interval_days` (default 7 days when undeclared),
  and optional `block_reason` (`operator_decision` | `resource_budget` |
  `external_dependency`). Its one reader is the editor's cybernetics loop
  (`kask_bridge` `experimentation_health_bridge.rs`, seam D87): `stuck_running`
  excludes blocked running experiments, while `blocked_running` and
  `blocked_queue_depth` surface decision/resource queue depth separately.
- **Shared rubric authority**: `Authority` is re-exported from `hkask-rubric`
  (`kask/crates/hkask-experimentation/src/types.rs:119-133`);
  `Rubric::authority_class` parses the pinned class
  (`kask/crates/hkask-experimentation/src/types.rs:187-190`), and
  `validate_rubrics` refuses a `pinned_ai_judge` or untagged disqualifier
  (`kask/crates/hkask-experimentation/src/types.rs:223-238`). The registry
  stores the declaration and never runs the check
  (`kask/crates/hkask-experimentation/src/types.rs:137-149`).
- **Credentials**: `HKASK_DB_PASSPHRASE` declared required — the canonical
  2-tier chain; startup failures map to Infrastructure.

## Testing

The tool count is pinned by `tool_surface_is_exactly_10_registered_tools`
(build-generated TOOL_NAMES against the live router); the tool-behavior
suite drives all ten tools through their `Parameters` seams (rubric
validation, role enforcement, the sealed lifecycle, disjointness, budget
boundaries, replay convergence, continuation readback, measurement stages,
review snapshots, the credential pin), and its 2026-11-12 wire pins build
each request from JSON the way a tool call arrives (unknown parameters,
blank optionals, keyed retries, held-out refs in both directions,
`created_since` across UTC offsets, the pinned fingerprint digests, error
kinds); the lib suite pins the live schemas (closed inputs, enumerated
vocabularies, described parameters, descriptions that lead with a complete
sentence); the store suite drives the full registry lifecycle on the
in-memory driver and three races on a file-backed pool (concurrent
selections, baseline registrations and final evaluations on one run ref).
New store pins cover the shared read model, store-side selection
preconditions, continuation versus replay, stage derivation and legacy-row
reads, and deterministic review projections; new tool pins cover
continuation and stage readback and the parent-experiment review for variant
reads. These are regression/conformance tests, not efficacy evidence.

## Reference models

The experimentation reference model
(`kask/docs/research/experimentation-reference-model.md` — design authority,
P8 execution history, and the current repair record); the implemented
capability recomposition (read model, continuation, measurement stages,
review snapshot), whose remaining executor-math work is the Proposed,
blocked Slice M plan
(`kask/docs/plans/experimentation-mcp-capability-refactor-2026-12-09.md`); its
predecessor reliability/readback plan was retired into git history on
2026-12-11;
the agentic-scientist-v3 integration (landed 2026-10-15 — the D1–D4 operator
rulings are recorded in the derived ontology registry,
`kask/crates/hkask-bridge-ontology/src/derived.rs`; the proposal record
lives in git history). The loop-register's L24 row
classifies the registry cycle (primary Layer B, secondary C; INV2 held by
design).
