use super::*;
use crate::types::{
    Prediction, RUBRIC_KIND_GROUNDED_REPORT, RUBRIC_KIND_IMPLEMENTATION, RUBRIC_KIND_METRIC,
    Rubric, RubricVerification, ScientificHeadroom, ScientificOutcome, VARIANT_ROLE_ABLATION,
    VARIANT_ROLE_BASELINE, VARIANT_ROLE_CHALLENGER, validate_rubrics,
};
use hkask_storage::database::sqlite::SqliteDriver;

fn store() -> ExperimentationStore {
    ExperimentationStore::with_driver(SqliteDriver::in_memory_driver())
        .expect("in-memory driver store")
}

fn json<T: serde::Serialize>(value: &T) -> serde_json::Value {
    serde_json::to_value(value).expect("serialize read-model comparison")
}

fn assert_read_model_matches_store(store: &ExperimentationStore, experiment_id: &str) {
    let model = store.read_model(experiment_id).expect("read model");
    assert_eq!(
        json(&model.experiment),
        json(&store.experiment_by_id(experiment_id).expect("experiment"))
    );
    assert_eq!(
        json(&model.seal),
        json(&store.seal_for_experiment(experiment_id).expect("seal"))
    );
    assert_eq!(
        json(&model.variants),
        json(
            &store
                .variants_for_experiment(experiment_id)
                .expect("variants")
        )
    );
    assert_eq!(
        json(&model.fitness),
        json(
            &store
                .fitness_for_experiment(experiment_id)
                .expect("fitness")
        )
    );
    assert_eq!(
        json(&model.final_evaluations),
        json(
            &store
                .final_evaluations_for_experiment(experiment_id)
                .expect("final evaluations")
        )
    );
    assert_eq!(
        json(&model.selections),
        json(
            &store
                .selections_for_experiment(experiment_id)
                .expect("selections")
        )
    );
}

/// A valid rubric bundle (P1): one metric rubric verified by a recorded
/// harness report, one implementation rubric verified by a contains
/// check — the rubric verification vocabulary.
fn rubrics() -> Vec<Rubric> {
    vec![
        Rubric {
            id: "pass_rate_threshold".to_string(),
            description: "evaluator pass rate on the fixed set reaches 0.8".to_string(),
            kind: RUBRIC_KIND_METRIC.to_string(),
            verification: RubricVerification::ReportRef {
                harness: "eval_harness".to_string(),
            },
            authority: None,
        },
        Rubric {
            id: "uses_lisp_gate".to_string(),
            description: "the skill routes its gate through lisp_eval".to_string(),
            kind: RUBRIC_KIND_IMPLEMENTATION.to_string(),
            verification: RubricVerification::Contains {
                spec: "lisp_eval".to_string(),
            },
            authority: None,
        },
    ]
}

fn propose(store: &ExperimentationStore, layer: &str, key: Option<&str>) -> ExperimentRecord {
    propose_with(store, layer, key, None, 18)
}

fn propose_with(
    store: &ExperimentationStore,
    layer: &str,
    key: Option<&str>,
    continues_experiment_id: Option<&str>,
    max_runs: u64,
) -> ExperimentRecord {
    try_propose_with(store, layer, key, continues_experiment_id, max_runs).expect("propose")
}

fn try_propose_with(
    store: &ExperimentationStore,
    layer: &str,
    key: Option<&str>,
    continues_experiment_id: Option<&str>,
    max_runs: u64,
) -> Result<ExperimentRecord, ExperimentationError> {
    store.propose_experiment(ExperimentProposal {
        hypothesis: "Variant B beats the baseline on the fixed task set",
        layer,
        genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
        eval_set: &serde_json::json!({"task_set": "fixed-5", "pin_suites": ["lisp_eval_tool"]}),
        fitness_fn: "evaluator pass rate on the fixed set",
        noise_band: &serde_json::json!({"cost_band_pct": 10}),
        rubrics: &rubrics(),
        prediction: &Prediction {
            claim: "variant B wins".to_string(),
            confidence: 0.7,
        },
        budget: &serde_json::json!({"energy_budget": "one eval run", "max_runs": max_runs}),
        max_runs,
        linked_goal_id: None,
        continues_experiment_id,
        expected_progress_interval_days: None,
        block_reason: None,
        experiment_key: key,
        design_spec: None,
    })
}

fn variant(
    store: &ExperimentationStore,
    experiment_id: &str,
    name: &str,
    parent: Option<&str>,
    key: Option<&str>,
) -> VariantRecord {
    variant_role(
        store,
        experiment_id,
        name,
        parent,
        key,
        VARIANT_ROLE_CHALLENGER,
    )
}

/// Register a variant with an explicit role (P4) — the default helper
/// above registers challengers, matching the server's default.
fn variant_role(
    store: &ExperimentationStore,
    experiment_id: &str,
    name: &str,
    parent: Option<&str>,
    key: Option<&str>,
    role: &str,
) -> VariantRecord {
    store
        .register_variant(
            experiment_id,
            &serde_json::json!({"name": name}),
            parent,
            role,
            key,
        )
        .expect("variant")
}

#[test]
fn lifecycle_propose_register_fitness_select() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    assert_eq!(experiment.status, ExperimentStatus::Proposed);

    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    assert_eq!(baseline.experiment_id, experiment.id);
    // First variant moves the experiment to running.
    assert_eq!(
        store
            .experiment_by_id(&experiment.id)
            .expect("reload")
            .status,
        ExperimentStatus::Running
    );

    let challenger = variant(
        &store,
        &experiment.id,
        "challenger",
        Some(&baseline.id),
        None,
    );
    // The baseline measures, then the seal freezes the contract (P2) —
    // the challenger's fitness cites the seal.
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline harness report".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.6}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
        .expect("seal");
    let fitness = store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["eval_harness run 42".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.8, "total_tokens": 1200}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("fitness");
    assert_eq!(fitness.variant_id, challenger.id);
    assert_eq!(fitness.run_count, 3);
    assert_eq!(fitness.seal_id.as_deref(), Some(seal.id.as_str()));
    assert_eq!(fitness.runs, vec!["eval_harness run 42".to_string()]);

    let (selection, updated) = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            Some(&challenger.id),
            &[],
            Some("algedonic 2026-09-30#1"),
            &[],
        )
        .expect("selection");
    assert_eq!(selection.verdict, ResolutionToken::Selected);
    assert_eq!(
        selection.selected_variant_id.as_deref(),
        Some(challenger.id.as_str())
    );
    assert_eq!(updated.status, ExperimentStatus::Resolved);

    // Resolved experiments refuse further work.
    let error = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({}),
            None,
            VARIANT_ROLE_CHALLENGER,
            None,
        )
        .expect_err("resolved refuses variants");
    assert!(matches!(error, ExperimentationError::ExperimentResolved(_)));
    let error = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Rejected,
            None,
            &["late".into()],
            None,
            &[],
        )
        .expect_err("resolved refuses re-selection");
    assert!(matches!(error, ExperimentationError::ExperimentResolved(_)));
}

#[test]
fn read_model_matches_individual_store_reads_for_empty_and_resolved_experiments() {
    let store = store();
    let empty = propose(&store, "skill", None);
    assert_read_model_matches_store(&store, &empty.id);
    let empty_model = store.read_model(&empty.id).expect("empty read model");
    assert_eq!(
        empty_model.budget,
        crate::read_model::BudgetTotals {
            max_runs: 18,
            recorded_runs: 0,
            fitness_final_runs: 0,
            dispatch_runs: 0,
            remaining_runs: 18,
        }
    );
    assert_eq!(empty_model.prior_outcomes.prior_experiments, 0);

    let resolved = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &resolved.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &resolved.id,
            &baseline.id,
            &["baseline report".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.6}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&resolved.id, &baseline.id, Some(0.6), None)
        .expect("seal");
    store
        .record_final_evaluation(
            &resolved.id,
            &baseline.id,
            &["held-out report".to_string()],
            2,
            &serde_json::json!({"pass_rate": 0.55}),
        )
        .expect("final evaluation");
    store
        .record_selection_with_outcomes(
            &resolved.id,
            ResolutionToken::Rejected,
            None,
            &["no headroom: baseline saturated".to_string()],
            None,
            &[],
        )
        .expect("resolve");
    assert_read_model_matches_store(&store, &resolved.id);
    let resolved_model = store.read_model(&resolved.id).expect("resolved read model");
    assert_eq!(resolved_model.experiment.status, ExperimentStatus::Resolved);
    assert_eq!(
        resolved_model.seal.as_ref().map(|s| s.id.as_str()),
        Some(seal.id.as_str())
    );
    assert_eq!(
        resolved_model.budget,
        crate::read_model::BudgetTotals {
            max_runs: 18,
            recorded_runs: 5,
            fitness_final_runs: 5,
            dispatch_runs: 0,
            remaining_runs: 13,
        }
    );
    assert_eq!(resolved_model.prior_outcomes.prior_experiments, 1);
    assert_eq!(resolved_model.prior_outcomes.prior_no_headroom, 0);

    let observer = propose(&store, "skill", None);
    let observer_model = store.read_model(&observer.id).expect("observer read model");
    assert_eq!(observer_model.prior_outcomes.prior_experiments, 2);
    assert_eq!(observer_model.prior_outcomes.prior_no_headroom, 1);
}

#[test]
fn continuation_links_running_and_resolved_parents_without_copying_state() {
    let store = store();
    let running = propose(&store, "skill", None);
    variant(&store, &running.id, "challenger", None, None);
    assert_eq!(
        store.experiment_by_id(&running.id).expect("running").status,
        ExperimentStatus::Running
    );
    let running_child = propose_with(&store, "skill", None, Some(&running.id), 7);
    assert_eq!(
        running_child.continues_experiment_id.as_deref(),
        Some(running.id.as_str())
    );
    assert_eq!(running_child.status, ExperimentStatus::Proposed);
    assert_eq!(running_child.max_runs, 7);
    assert_eq!(
        store.experiment_by_id(&running.id).expect("parent").status,
        ExperimentStatus::Running,
        "continuation does not mutate the running parent"
    );
    assert!(
        store
            .variants_for_experiment(&running_child.id)
            .expect("variants")
            .is_empty()
    );
    assert!(
        store
            .seal_for_experiment(&running_child.id)
            .expect("seal")
            .is_none()
    );
    assert!(
        store
            .fitness_for_experiment(&running_child.id)
            .expect("fitness")
            .is_empty()
    );
    assert!(
        store
            .final_evaluations_for_experiment(&running_child.id)
            .expect("final evaluations")
            .is_empty()
    );
    assert!(
        store
            .selections_for_experiment(&running_child.id)
            .expect("selections")
            .is_empty()
    );

    let resolved = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &resolved.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &resolved.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .seal_experiment(&resolved.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    store
        .record_selection_with_outcomes(
            &resolved.id,
            ResolutionToken::Rejected,
            None,
            &["no effect".to_string()],
            None,
            &[],
        )
        .expect("resolve parent");
    let resolved_child = propose_with(&store, "skill", None, Some(&resolved.id), 9);
    assert_eq!(
        resolved_child.continues_experiment_id.as_deref(),
        Some(resolved.id.as_str())
    );
    assert_eq!(resolved_child.status, ExperimentStatus::Proposed);
    assert_eq!(resolved_child.max_runs, 9);
    assert_eq!(
        store.experiment_by_id(&resolved.id).expect("parent").status,
        ExperimentStatus::Resolved
    );
    assert!(
        store
            .variants_for_experiment(&resolved_child.id)
            .expect("variants")
            .is_empty()
    );
    assert!(
        store
            .seal_for_experiment(&resolved_child.id)
            .expect("seal")
            .is_none()
    );
    assert!(
        store
            .fitness_for_experiment(&resolved_child.id)
            .expect("fitness")
            .is_empty()
    );
    assert!(
        store
            .final_evaluations_for_experiment(&resolved_child.id)
            .expect("final evaluations")
            .is_empty()
    );
    assert!(
        store
            .selections_for_experiment(&resolved_child.id)
            .expect("selections")
            .is_empty()
    );
}

#[test]
fn continuation_requires_an_existing_nonblank_parent() {
    let store = store();
    let missing = try_propose_with(&store, "skill", None, Some("exp_missing"), 18)
        .expect_err("missing parent is refused");
    assert!(matches!(
        missing,
        ExperimentationError::ContinuationNotFound(ref id) if id == "exp_missing"
    ));
    let blank = try_propose_with(&store, "skill", None, Some("   "), 18)
        .expect_err("blank parent is refused");
    assert!(matches!(
        blank,
        ExperimentationError::BlankOptional("continues_experiment_id")
    ));
    assert_eq!(
        store
            .population(None, None, None, 50)
            .expect("population")
            .len(),
        0
    );
}

#[test]
fn continuation_replay_converges_and_refuses_changed_or_self_parent() {
    let store = store();
    let first_parent = propose(&store, "skill", None);
    let second_parent = propose(&store, "prompt_template", None);
    let first = propose_with(
        &store,
        "skill",
        Some("continued-key"),
        Some(&first_parent.id),
        18,
    );
    let replay = propose_with(
        &store,
        "skill",
        Some("continued-key"),
        Some(&first_parent.id),
        18,
    );
    assert_eq!(replay.id, first.id);
    let changed = try_propose_with(
        &store,
        "skill",
        Some("continued-key"),
        Some(&second_parent.id),
        18,
    )
    .expect_err("changed continuation is refused");
    assert!(matches!(
        changed,
        ExperimentationError::ExperimentKeyDiffers(_)
    ));
    let removed = try_propose_with(&store, "skill", Some("continued-key"), None, 18)
        .expect_err("removed continuation is refused");
    assert!(matches!(
        removed,
        ExperimentationError::ExperimentKeyDiffers(_)
    ));
    let self_parent = try_propose_with(&store, "skill", Some("continued-key"), Some(&first.id), 18)
        .expect_err("self-referential replay is refused");
    assert!(matches!(
        self_parent,
        ExperimentationError::ExperimentKeyDiffers(_)
    ));
}

#[test]
fn continuation_does_not_change_the_seal_fingerprint() {
    let store = store();
    let parent = propose(&store, "skill", None);
    let plain = propose_with(&store, "skill", None, None, 18);
    let continued = propose_with(&store, "skill", None, Some(&parent.id), 18);
    let seal = |experiment: &ExperimentRecord| {
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            Some("baseline"),
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["baseline report".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal")
    };
    let plain_seal = seal(&plain);
    let continued_seal = seal(&continued);
    assert_eq!(plain_seal.fingerprint, continued_seal.fingerprint);
}

#[test]
fn review_snapshot_represents_empty_unsealed_and_budget_boundaries() {
    let store = store();
    let empty = propose(&store, "skill", None);
    let empty_review = store.read_model(&empty.id).expect("read model").review();
    assert_eq!(empty_review.experiment_id, empty.id);
    assert_eq!(empty_review.status, ExperimentStatus::Proposed);
    assert!(!empty_review.contract.sealed);
    assert_eq!(empty_review.contract.fingerprint, None);
    assert_eq!(
        empty_review.budget,
        crate::review::BudgetReview {
            max_runs: 18,
            recorded_runs: 0,
            fitness_final_runs: 0,
            dispatch_runs: 0,
            remaining_runs: 18,
        }
    );
    assert!(empty_review.variants.is_empty());
    assert!(empty_review.evidence.evaluator_report_refs.is_empty());
    assert!(empty_review.evidence.declared_assumptions.is_empty());
    assert!(empty_review.resolution.is_none());

    let bounded = propose_with(&store, "skill", None, None, 3);
    let baseline = variant_role(
        &store,
        &bounded.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &bounded.id,
            &baseline.id,
            &["r1".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &["declared but unverified".to_string()],
            FitnessKind::Admission,
        )
        .expect("baseline at budget");
    let review = store.read_model(&bounded.id).expect("read model").review();
    assert_eq!(review.status, ExperimentStatus::Running);
    assert!(!review.contract.sealed);
    assert_eq!(
        review.budget,
        crate::review::BudgetReview {
            max_runs: 3,
            recorded_runs: 3,
            fitness_final_runs: 3,
            dispatch_runs: 0,
            remaining_runs: 0,
        }
    );
    assert_eq!(review.variants.len(), 1);
    assert_eq!(review.variants[0].role, VARIANT_ROLE_BASELINE);
    assert_eq!(
        review.variants[0].stage_counts,
        crate::review::StageCounts {
            baseline: 1,
            admission: 0,
            confirmation: 0,
            held_out: 0,
        }
    );
    assert_eq!(
        review.evidence.evaluator_report_refs,
        vec!["r1".to_string()]
    );
    assert_eq!(
        review.evidence.declared_assumptions,
        vec!["declared but unverified".to_string()]
    );
    let error = store
        .record_fitness(
            &bounded.id,
            &baseline.id,
            &["r2".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("budget is exhausted");
    assert!(matches!(
        error,
        ExperimentationError::BudgetExhausted(_, 4, 3)
    ));
}

#[test]
fn review_snapshot_reports_resolved_contract_evidence_and_resolution() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 10);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["base-1".to_string()],
            2,
            &serde_json::json!({"score": 1}),
            None,
            &["baseline assumption".to_string()],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["admission-1".to_string()],
            3,
            &serde_json::json!({"score": 1}),
            Some(&seal.id),
            &["challenger assumption".to_string()],
            FitnessKind::Admission,
        )
        .expect("admission");
    store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["confirmation-1".to_string()],
            1,
            &serde_json::json!({"score": 1}),
            Some(&seal.id),
            &[],
            FitnessKind::Confirmation,
        )
        .expect("confirmation");
    store
        .record_final_evaluation(
            &experiment.id,
            &challenger.id,
            &["held-out-1".to_string()],
            2,
            &serde_json::json!({"score": 1}),
        )
        .expect("held-out");
    store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            Some(&challenger.id),
            &[],
            Some("gemba walk card 7"),
            &[],
        )
        .expect("selection");

    let review = store
        .read_model(&experiment.id)
        .expect("read model")
        .review();
    assert_eq!(review.status, ExperimentStatus::Resolved);
    assert!(review.contract.sealed);
    assert_eq!(review.contract.seal_id.as_deref(), Some(seal.id.as_str()));
    assert_eq!(
        review.contract.fingerprint.as_deref(),
        Some(seal.fingerprint.as_str())
    );
    assert_eq!(review.contract.baseline_pass_rate, Some(0.5));
    assert_eq!(review.budget.max_runs, 10);
    assert_eq!(review.budget.recorded_runs, 8);
    assert_eq!(review.budget.remaining_runs, 2);
    let baseline_review = review
        .variants
        .iter()
        .find(|variant| variant.variant_id == baseline.id)
        .expect("baseline review");
    assert_eq!(
        baseline_review.stage_counts,
        crate::review::StageCounts {
            baseline: 1,
            admission: 0,
            confirmation: 0,
            held_out: 0,
        }
    );
    let challenger_review = review
        .variants
        .iter()
        .find(|variant| variant.variant_id == challenger.id)
        .expect("challenger review");
    assert_eq!(
        challenger_review.stage_counts,
        crate::review::StageCounts {
            baseline: 0,
            admission: 1,
            confirmation: 1,
            held_out: 1,
        }
    );
    assert_eq!(
        challenger_review.latest_scores,
        Some(serde_json::json!({"score": 1}))
    );
    assert_eq!(
        review.evidence.evaluator_report_refs,
        vec![
            "admission-1".to_string(),
            "base-1".to_string(),
            "confirmation-1".to_string(),
            "held-out-1".to_string(),
        ]
    );
    assert_eq!(
        review.evidence.declared_assumptions,
        vec![
            "baseline assumption".to_string(),
            "challenger assumption".to_string(),
        ]
    );
    let resolution = review.resolution.as_ref().expect("resolution");
    assert_eq!(resolution.verdict, ResolutionToken::Selected);
    assert_eq!(
        resolution.selected_variant_id.as_deref(),
        Some(challenger.id.as_str())
    );
    assert_eq!(
        resolution.algedonic_reference.as_deref(),
        Some("gemba walk card 7")
    );
}

#[test]
fn review_snapshot_is_deterministic_and_does_not_rank_or_recommend() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let model = store.read_model(&experiment.id).expect("read model");
    let first = model.review();
    let second = model.review();
    assert_eq!(first, second);
    let value = serde_json::to_value(&first).expect("review JSON");
    for forbidden in ["winner", "recommended", "adoption", "rank"] {
        assert!(
            value.get(forbidden).is_none(),
            "review must not carry {forbidden}: {value}"
        );
    }
    assert_eq!(
        store
            .read_model(&experiment.id)
            .expect("read model")
            .review(),
        first,
        "a read-only projection leaves the registry unchanged"
    );
}

#[test]
fn measurement_stages_are_derived_from_seal_state_and_kind() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    let baseline_fit = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    assert_eq!(baseline_fit.stage, MeasurementStage::Baseline);
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    let admission = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["admission report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.7}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("admission fitness");
    assert_eq!(admission.stage, MeasurementStage::Admission);
    let confirmation = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["confirmation report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.75}),
            Some(&seal.id),
            &[],
            FitnessKind::Confirmation,
        )
        .expect("confirmation fitness");
    assert_eq!(confirmation.stage, MeasurementStage::Confirmation);
    let held_out = store
        .record_final_evaluation(
            &experiment.id,
            &baseline.id,
            &["held-out report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.72}),
        )
        .expect("final evaluation");
    assert_eq!(held_out.stage, MeasurementStage::HeldOut);

    let loaded = store
        .fitness_for_experiment(&experiment.id)
        .expect("fitness readback");
    let stage = |id: &str| {
        loaded
            .iter()
            .find(|record| record.id == id)
            .map(|record| record.stage)
            .expect("stored stage")
    };
    assert_eq!(stage(&baseline_fit.id), MeasurementStage::Baseline);
    assert_eq!(stage(&admission.id), MeasurementStage::Admission);
    assert_eq!(stage(&confirmation.id), MeasurementStage::Confirmation);
    assert_eq!(
        store
            .final_evaluations_for_experiment(&experiment.id)
            .expect("final evaluation readback")[0]
            .stage,
        MeasurementStage::HeldOut
    );

    // Simulate legacy rows: the reader derives their stage from the seal
    // citation and leaves the stored column NULL (no fabricated backfill).
    for id in [&baseline_fit.id, &admission.id] {
        store
            .driver
            .execute(
                "UPDATE fitness_records SET stage = NULL WHERE id = ?1",
                &[DbValue::Text(id.clone())],
            )
            .expect("simulate legacy row");
    }
    let legacy = store
        .fitness_for_experiment(&experiment.id)
        .expect("legacy readback");
    let legacy_stage = |id: &str| {
        legacy
            .iter()
            .find(|record| record.id == id)
            .map(|record| record.stage)
            .expect("legacy stage")
    };
    assert_eq!(legacy_stage(&baseline_fit.id), MeasurementStage::Baseline);
    assert_eq!(legacy_stage(&admission.id), MeasurementStage::Admission);
    for id in [&baseline_fit.id, &admission.id] {
        let row = store
            .driver
            .query_optional(
                "SELECT stage FROM fitness_records WHERE id = ?1",
                &[DbValue::Text(id.clone())],
            )
            .expect("raw stage")
            .expect("row");
        assert!(row.get_str(0).is_err(), "legacy stage remains unbackfilled");
    }
}

#[test]
fn confirmation_fitness_requires_a_seal_and_leaves_no_record() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    let error = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["confirmation report".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Confirmation,
        )
        .expect_err("pre-seal confirmation is refused");
    assert!(matches!(
        error,
        ExperimentationError::ConfirmationRequiresSeal
    ));
    assert!(
        store
            .fitness_for_experiment(&experiment.id)
            .expect("fitness")
            .is_empty(),
        "the refused confirmation leaves no stored row"
    );
}

#[test]
fn experiment_key_converges_replays() {
    let store = store();
    let first = propose(&store, "skill", Some("key-1"));
    let second = propose(&store, "skill", Some("key-1"));
    assert_eq!(
        first.id, second.id,
        "a retried propose with the same key must converge, not duplicate"
    );
}

/// A DIFFERENT payload under a converged experiment_key is a typed
/// refusal (dual-axis review Q3): the caller must learn its revision
/// was not recorded — never receive the stale record in silence.
#[test]
fn experiment_key_refuses_a_different_payload() {
    let store = store();
    let first = propose(&store, "skill", Some("key-1"));
    let error = store
        .propose_experiment(ExperimentProposal {
            hypothesis: "A DIFFERENT hypothesis under the same key",
            layer: "skill",
            genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
            eval_set: &serde_json::json!({"task_set": "fixed-5", "pin_suites": ["lisp_eval_tool"]}),
            fitness_fn: "evaluator pass rate on the fixed set",
            noise_band: &serde_json::json!({"cost_band_pct": 10}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "variant B wins".to_string(),
                confidence: 0.7,
            },
            budget: &serde_json::json!({"energy_budget": "one eval run", "max_runs": 18}),
            max_runs: 18,
            linked_goal_id: None,
            continues_experiment_id: None,
            expected_progress_interval_days: None,
            block_reason: None,
            experiment_key: Some("key-1"),
            design_spec: None,
        })
        .expect_err("a different payload under a converged key is refused");
    assert!(
        matches!(error, ExperimentationError::ExperimentKeyDiffers(_)),
        "got: {error:?}"
    );
    assert_eq!(
        store
            .experiment_by_key("key-1")
            .expect("original intact")
            .id,
        first.id,
        "the refusal leaves the stored record untouched"
    );
}

#[test]
fn variant_key_converges_within_an_experiment() {
    let store = store();
    let experiment = propose(&store, "prompt_template", None);
    let first = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
    let second = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
    assert_eq!(
        first.id, second.id,
        "a retried register with the same key must converge, not duplicate"
    );
}

/// A DIFFERENT variant payload under a converged variant_key is a typed
/// refusal (dual-axis review Q3) — same rule as the propose path.
#[test]
fn variant_key_refuses_a_different_payload() {
    let store = store();
    let experiment = propose(&store, "prompt_template", None);
    let first = variant(&store, &experiment.id, "v1", None, Some("v1-key"));
    let error = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({"name": "a different genotype"}),
            None,
            VARIANT_ROLE_CHALLENGER,
            Some("v1-key"),
        )
        .expect_err("a different payload under a converged key is refused");
    assert!(
        matches!(error, ExperimentationError::VariantKeyDiffers(_)),
        "got: {error:?}"
    );
    assert_eq!(
        store
            .variant_by_key(&experiment.id, "v1-key")
            .expect("lookup")
            .expect("original intact")
            .id,
        first.id
    );
}

#[test]
fn parent_must_belong_to_the_same_experiment() {
    let store = store();
    let first = propose(&store, "skill", None);
    let second = propose(&store, "skill", None);
    let parent = variant(&store, &first.id, "parent", None, None);
    let error = store
        .register_variant(
            &second.id,
            &serde_json::json!({"name": "orphan"}),
            Some(&parent.id),
            VARIANT_ROLE_CHALLENGER,
            None,
        )
        .expect_err("cross-experiment parent");
    assert!(matches!(
        error,
        ExperimentationError::VariantNotInExperiment(_, _)
    ));
}

#[test]
fn selection_verdict_validation() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    variant(&store, &experiment.id, "challenger", None, None);
    let error = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            None,
            &[],
            None,
            &[],
        )
        .expect_err("selected without a variant");
    assert!(matches!(
        error,
        ExperimentationError::SelectedWithoutVariant
    ));
    let error = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Rejected,
            None,
            &[],
            None,
            &[],
        )
        .expect_err("rejected without reasons");
    assert!(matches!(
        error,
        ExperimentationError::RejectedWithoutReasons
    ));
    // The closed vocabulary is parsed at the tool boundary; an unknown
    // token cannot reach the store as a typed resolution.
    assert!("maybe".parse::<ResolutionToken>().is_err());
    // A valid rejected selection still resolves the experiment.
    let (record, updated) = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Rejected,
            None,
            &["no variant beat the noise band".to_string()],
            None,
            &[],
        )
        .expect("rejected selection");
    assert_eq!(record.verdict, ResolutionToken::Rejected);
    assert_eq!(updated.status, ExperimentStatus::Resolved);
}

#[test]
fn affirmative_selection_preconditions_are_enforced_by_the_store() {
    let store = store();
    let unsealed = propose(&store, "skill", None);
    let unsealed_variant = variant(&store, &unsealed.id, "challenger", None, None);
    for resolution in [
        ResolutionToken::Scientific(ScientificOutcome::Corroborated),
        ResolutionToken::Scientific(ScientificOutcome::Equivalence),
        ResolutionToken::Selected,
    ] {
        let selected = resolution
            .requires_selected_variant()
            .then_some(unsealed_variant.id.as_str());
        let error = store
            .record_selection_with_outcomes(
                &unsealed.id,
                resolution,
                selected,
                &[],
                Some("algedonic test"),
                &[],
            )
            .expect_err("unsealed affirmative resolution is refused");
        assert!(
            matches!(error, ExperimentationError::ExperimentNotSealed(_)),
            "{resolution:?}: {error:?}"
        );
    }

    // A seal attests baseline fitness even when that row records zero
    // runs, so the store's evidence check is reachable without MCP's
    // positive-run-count validation.
    let zero = propose(&store, "skill", None);
    let zero_baseline = variant_role(
        &store,
        &zero.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &zero.id,
            &zero_baseline.id,
            &["zero-run report".to_string()],
            0,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("zero-run baseline record");
    store
        .seal_experiment(&zero.id, &zero_baseline.id, Some(0.5), None)
        .expect("seal");
    let error = store
        .record_selection_with_outcomes(
            &zero.id,
            ResolutionToken::Scientific(ScientificOutcome::Corroborated),
            None,
            &[],
            Some("algedonic test"),
            &[],
        )
        .expect_err("zero recorded evaluations are refused");
    assert_eq!(
        error.to_string(),
        format!(
            "cannot record affirmative scientific_outcome on experiment '{}' with zero recorded evaluations",
            zero.id
        )
    );
    assert!(matches!(
        error,
        ExperimentationError::SelectionWithoutEvidence(_)
    ));

    let sealed = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &sealed.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &sealed.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&sealed.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    let challenger = variant(&store, &sealed.id, "challenger", None, None);
    let error = store
        .record_selection_with_outcomes(
            &sealed.id,
            ResolutionToken::Selected,
            Some(&challenger.id),
            &[],
            Some("algedonic test"),
            &[],
        )
        .expect_err("an unmeasured selected variant is refused");
    assert_eq!(
        error.to_string(),
        format!(
            "cannot select variant '{}' with zero recorded fitness or final-evaluation runs",
            challenger.id
        )
    );
    assert!(matches!(
        error,
        ExperimentationError::SelectionWithoutEvidence(_)
    ));
    // Measurement under the seal makes the same selection valid.
    store
        .record_fitness(
            &sealed.id,
            &challenger.id,
            &["challenger report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.8}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("challenger fitness");
    let (_, resolved) = store
        .record_selection_with_outcomes(
            &sealed.id,
            ResolutionToken::Selected,
            Some(&challenger.id),
            &[],
            Some("algedonic test"),
            &[],
        )
        .expect("measured selection");
    assert_eq!(resolved.status, ExperimentStatus::Resolved);
}

#[test]
fn non_affirmative_and_void_outcomes_resolve_unsealed_experiments_in_the_store() {
    let cases = [
        (ResolutionToken::Rejected, true),
        (
            ResolutionToken::Scientific(ScientificOutcome::Rejected),
            true,
        ),
        (
            ResolutionToken::Scientific(ScientificOutcome::Inconclusive),
            false,
        ),
        (
            ResolutionToken::Scientific(ScientificOutcome::MeasurementVoid),
            false,
        ),
        (
            ResolutionToken::Scientific(ScientificOutcome::DesignVoid),
            false,
        ),
    ];
    for (resolution, needs_reason) in cases {
        let store = store();
        let experiment = propose(&store, "skill", None);
        let reasons = needs_reason
            .then(|| vec!["falsified before measurement".to_string()])
            .unwrap_or_default();
        let (_, resolved) = store
            .record_selection_with_outcomes(&experiment.id, resolution, None, &reasons, None, &[])
            .expect("non-affirmative resolution stays open on an unsealed experiment");
        assert_eq!(resolved.status, ExperimentStatus::Resolved);
    }
}

#[test]
fn ancestry_walks_parents_oldest_first() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let v1 = variant(&store, &experiment.id, "v1", None, None);
    let v2 = variant(&store, &experiment.id, "v2", Some(&v1.id), None);
    let v3 = variant(&store, &experiment.id, "v3", Some(&v2.id), None);
    let ancestry = store.variant_ancestry(&v3.id).expect("ancestry");
    let ids: Vec<&str> = ancestry.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(ids, vec![v1.id.as_str(), v2.id.as_str(), v3.id.as_str()]);
}

#[test]
fn population_filters_by_layer_and_status() {
    let store = store();
    let skill = propose(&store, "skill", None);
    let template = propose(&store, "prompt_template", None);
    let all = store.population(None, None, None, 50).expect("all");
    assert_eq!(all.len(), 2);
    let skills = store
        .population(Some("skill"), None, None, 50)
        .expect("skills");
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].id, skill.id);
    // Registering a variant moves the template experiment to running.
    variant(&store, &template.id, "v1", None, None);
    let running = store
        .population(
            Some("prompt_template"),
            Some(ExperimentStatus::Running.as_str()),
            None,
            50,
        )
        .expect("running");
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].id, template.id);
    let proposed = store
        .population(
            Some("skill"),
            Some(ExperimentStatus::Proposed.as_str()),
            None,
            50,
        )
        .expect("proposed");
    assert_eq!(proposed.len(), 1);
    assert_eq!(proposed[0].id, skill.id);
}

#[test]
fn budget_refusal_at_the_boundary() {
    let store = store();
    let experiment = propose(&store, "skill", None); // max_runs = 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    // 9 recorded: 9/18 — fine.
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            9,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("first half");
    // 9 more: exactly at the ceiling (18) — allowed (§P8.9 step 2: the
    // refusal is for records that would EXCEED the ceiling).
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r2".to_string()],
            9,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("at ceiling");
    // One more run would make 19 > 18 — typed refusal naming the
    // experiment, the would-be total, and the declared ceiling.
    let error = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r3".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("over ceiling");
    assert!(
        matches!(&error, ExperimentationError::BudgetExhausted(id, would_record, ceiling)
            if id == &experiment.id && *would_record == 19 && *ceiling == 18),
        "unexpected error: {error}"
    );
}

/// A-1: a max_runs above the i64 storage range must be rejected at the
/// store boundary — an unchecked `as i64` cast wraps it negative, and a
/// negative ceiling reads as an unspent budget forever (the budget
/// refusal and the stuck-running sensor fail together). The defensive
/// db_int floor rejects it even when a caller skips tool-boundary
/// validation.
#[test]
fn oversized_max_runs_is_rejected_never_wrapped() {
    let store = store();
    let oversized = i64::MAX as u64 + 1; // 9223372036854775808 — wraps to i64::MIN
    let error = store
        .propose_experiment(ExperimentProposal {
            hypothesis: "Hypothesis",
            layer: "skill",
            genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
            eval_set: &serde_json::json!({"task_set": "fixed-5"}),
            fitness_fn: "evaluator pass rate on the fixed set",
            noise_band: &serde_json::json!({"cost_band_pct": 10}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "variant B wins".to_string(),
                confidence: 0.7,
            },
            budget: &serde_json::json!({"max_runs": 18}),
            max_runs: oversized,
            linked_goal_id: None,
            continues_experiment_id: None,
            expected_progress_interval_days: None,
            block_reason: None,
            experiment_key: None,
            design_spec: None,
        })
        .expect_err("oversized max_runs rejected, never wrapped");
    assert!(
        matches!(&error, ExperimentationError::Serialization(_)),
        "unexpected error: {error}"
    );
    // No partially-inserted experiment row survives the refusal — the
    // ceiling column never carries a wrapped value.
    let population = store.population(None, None, None, 50).expect("population");
    assert!(population.is_empty(), "no residue behind the refusal");
}

/// A-1: the fitness-record defensive floor — an oversized run_count is
/// rejected before the write, and the budget refusal it produces names
/// the true recorded total, not an undercounted one.
#[test]
fn oversized_run_count_is_rejected_never_wrapped() {
    let store = store();
    let experiment = propose(&store, "skill", None); // max_runs = 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    let oversized = i64::MAX as u64 + 1;
    let error = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            oversized,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("oversized run_count rejected, never wrapped");
    assert!(
        matches!(&error, ExperimentationError::Serialization(_)),
        "unexpected error: {error}"
    );
    // No partially-inserted fitness row survives behind the error.
    let fitness = store
        .fitness_for_experiment(&experiment.id)
        .expect("fitness list");
    assert!(fitness.is_empty(), "no residue behind the refusal");
}

/// A-1: the fitness budget predicate counts fitness records AND final
/// evaluations — both consume the same declared budget (§P8.9 step 2),
/// so a final evaluation followed by a fitness record cannot
/// undercount and slip past the ceiling.
#[test]
fn fitness_budget_counts_final_evaluations_too() {
    let store = store();
    let experiment = propose(&store, "skill", None); // max_runs = 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    // Baseline fitness is required before a seal (SealFitnessMissing).
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r0".to_string()],
            3,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    // Seal so a final evaluation is possible.
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    // Final evaluation consumes 12 more of the 18-run budget.
    store
        .record_final_evaluation(
            &experiment.id,
            &baseline.id,
            &["fev1".to_string()],
            12,
            &serde_json::json!({}),
        )
        .expect("final evaluation");
    // A subsequent post-seal fitness record of 9 would total 3 + 12 + 9
    // = 24 > 18 — the OLD fitness predicate counted only fitness_records
    // (3) and let 3 + 9 = 12 through; the repaired predicate counts both
    // tables and refuses it.
    let error = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            9,
            &serde_json::json!({}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect_err("fitness after final evaluation must count both");
    assert!(
        matches!(&error, ExperimentationError::BudgetExhausted(id, would_record, ceiling)
            if id == &experiment.id && *would_record == 24 && *ceiling == 18),
        "unexpected error: {error}"
    );
}

/// The snapshot's recorded-run total is the sum the budget refusal uses:
/// fitness records plus final evaluations. Counting fitness alone left an
/// experiment whose last runs were a final evaluation reading as under
/// budget, so the stuck sensor never saw it (mcp-tool-review EX-01).
#[test]
fn health_snapshot_counts_final_evaluations_toward_recorded_runs() {
    let store = store();
    let experiment = propose(&store, "skill", None); // ceiling 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            9,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("fitness");
    store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    let snapshot = store.health_snapshot().expect("snapshot");
    assert_eq!(snapshot.experiments[0].recorded_runs, 9);
    assert!(
        snapshot.stuck_running(7).is_empty(),
        "9 of 18 runs recorded: not stuck"
    );

    store
        .record_final_evaluation(
            &experiment.id,
            &baseline.id,
            &["held-out".to_string()],
            9,
            &serde_json::json!({}),
        )
        .expect("final evaluation to the ceiling");
    let snapshot = store.health_snapshot().expect("snapshot");
    let row = &snapshot.experiments[0];
    assert_eq!(row.id, experiment.id);
    assert_eq!(row.max_runs, 18);
    assert_eq!(row.recorded_runs, 18, "fitness 9 + final evaluation 9");
    assert_eq!(
        snapshot.stuck_running(7),
        vec![experiment.id.clone()],
        "the whole budget is recorded with no selection: stuck"
    );

    store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            Some(&baseline.id),
            &[],
            Some("card 1"),
            &[],
        )
        .expect("selection");
    let snapshot = store.health_snapshot().expect("snapshot");
    assert_eq!(snapshot.experiments[0].status, ExperimentStatus::Resolved);
    assert!(snapshot.stuck_running(7).is_empty(), "resolved: not stuck");
}

/// D-3's stale set point measures inactivity, not age: an experiment
/// created long ago but with a recent fitness record is still
/// progressing and must not read as stuck.
#[test]
fn health_snapshot_staleness_uses_last_activity_not_creation() {
    let store = store();
    let experiment = propose(&store, "skill", None); // ceiling 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let old = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
    store
        .driver
        .execute(
            "UPDATE experiments SET created_at = ?1 WHERE id = ?2",
            &[DbValue::Text(old), DbValue::Text(experiment.id.clone())],
        )
        .expect("age the experiment");
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("fitness");
    let snapshot = store.health_snapshot().expect("snapshot");
    assert!(
        snapshot.stuck_running(7).is_empty(),
        "recent activity keeps a long-running experiment healthy"
    );
}

#[test]
fn snapshot_stuck_rules() {
    use crate::types::{ExperimentHealth, ExperimentationHealthSnapshot};
    let old = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
    let fresh = chrono::Utc::now().to_rfc3339();
    let row = |id: &str,
               status: ExperimentStatus,
               created_at: &str,
               last_activity_at: &str,
               recorded_runs: u64| {
        ExperimentHealth {
            id: id.to_string(),
            status,
            created_at: created_at.to_string(),
            last_activity_at: last_activity_at.to_string(),
            max_runs: 18,
            recorded_runs,
            expected_progress_interval_days: None,
            block_reason: None,
        }
    };
    let snapshot = ExperimentationHealthSnapshot {
        experiments: vec![
            // Running, no activity for 30 days: stuck on inactivity (D-3).
            row("exp_stale", ExperimentStatus::Running, &old, &old, 3),
            // Running, created 30 days ago but active today: healthy —
            // the stale rule reads last activity, not creation.
            row("exp_active_old", ExperimentStatus::Running, &old, &fresh, 3),
            // Running, fresh, whole budget recorded: stuck on spend.
            row("exp_spent", ExperimentStatus::Running, &fresh, &fresh, 18),
            // Running, fresh, under budget: healthy.
            row("exp_healthy", ExperimentStatus::Running, &fresh, &fresh, 3),
            // Proposed and old: the queue is not the running set.
            row("exp_queued", ExperimentStatus::Proposed, &old, &old, 0),
            // Resolved, old, budget spent: never stuck.
            row("exp_done", ExperimentStatus::Resolved, &old, &old, 18),
            // Running with an unreadable activity timestamp: reads as stuck.
            row(
                "exp_bad_stamp",
                ExperimentStatus::Running,
                &fresh,
                "not a timestamp",
                0,
            ),
        ],
    };
    assert_eq!(
        snapshot.stuck_running(7),
        vec![
            "exp_stale".to_string(),
            "exp_spent".to_string(),
            "exp_bad_stamp".to_string()
        ]
    );
}

#[test]
fn snapshot_option_b_per_experiment_interval_and_block_reason_separation() {
    use crate::types::{
        BlockedExperiment, ExperimentBlockReason, ExperimentHealth, ExperimentationHealthSnapshot,
    };
    let days_ago = |d: i64| (chrono::Utc::now() - chrono::Duration::days(d)).to_rfc3339();
    let row = |id: &str,
               last_activity_at: String,
               recorded_runs: u64,
               expected_progress_interval_days: Option<u64>,
               block_reason: Option<ExperimentBlockReason>| {
        ExperimentHealth {
            id: id.to_string(),
            status: ExperimentStatus::Running,
            created_at: days_ago(60),
            last_activity_at,
            max_runs: 18,
            recorded_runs,
            expected_progress_interval_days,
            block_reason,
        }
    };
    let snapshot = ExperimentationHealthSnapshot {
        experiments: vec![
            // Undeclared interval keeps default (7d): 15d inactive is stuck.
            row("exp_default_stale", days_ago(15), 2, None, None),
            // Custom 30d interval: 15d inactive is healthy.
            row("exp_long_horizon", days_ago(15), 2, Some(30), None),
            // Custom 2d interval: 3d inactive is stuck even though < 7d default.
            row("exp_fast_cadence_stale", days_ago(3), 2, Some(2), None),
            // Blocked on operator decision: excluded from stuck even at 40d inactive.
            row(
                "exp_blocked_operator",
                days_ago(40),
                2,
                None,
                Some(ExperimentBlockReason::OperatorDecision),
            ),
            // Blocked on resource budget: excluded from stuck even when budget spent.
            row(
                "exp_blocked_budget",
                days_ago(40),
                18,
                None,
                Some(ExperimentBlockReason::ResourceBudget),
            ),
        ],
    };

    assert_eq!(
        snapshot.stuck_running(7),
        vec![
            "exp_default_stale".to_string(),
            "exp_fast_cadence_stale".to_string(),
        ]
    );
    assert_eq!(
        snapshot.blocked_running(),
        vec![
            BlockedExperiment {
                id: "exp_blocked_operator".to_string(),
                block_reason: ExperimentBlockReason::OperatorDecision,
            },
            BlockedExperiment {
                id: "exp_blocked_budget".to_string(),
                block_reason: ExperimentBlockReason::ResourceBudget,
            },
        ]
    );
    let depth = snapshot.blocked_queue_depth();
    assert_eq!(
        depth.get(&ExperimentBlockReason::OperatorDecision),
        Some(&1)
    );
    assert_eq!(depth.get(&ExperimentBlockReason::ResourceBudget), Some(&1));
    assert_eq!(depth.get(&ExperimentBlockReason::ExternalDependency), None);
}

#[test]
fn health_snapshot_progress_clock_advances_on_variant_and_seal() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let old = (chrono::Utc::now() - chrono::Duration::days(30)).to_rfc3339();
    // Backdate creation to 30 days ago.
    store
        .driver
        .execute(
            "UPDATE experiments SET created_at = ?1 WHERE id = ?2",
            &[
                DbValue::Text(old.clone()),
                DbValue::Text(experiment.id.clone()),
            ],
        )
        .expect("backdate experiment");
    // Registering a variant advances last_activity_at beyond creation.
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let snap_after_variant = store.health_snapshot().expect("snapshot after variant");
    assert!(
        snap_after_variant.stuck_running(7).is_empty(),
        "recent variant registration counts as recorded progress"
    );

    // Backdate variant and baseline fitness to 30 days ago, then seal: sealing
    // itself counts as recorded progress.
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .driver
        .execute(
            "UPDATE variants SET created_at = ?1 WHERE experiment_id = ?2",
            &[
                DbValue::Text(old.clone()),
                DbValue::Text(experiment.id.clone()),
            ],
        )
        .expect("backdate variant");
    store
        .driver
        .execute(
            "UPDATE fitness_records SET created_at = ?1 WHERE experiment_id = ?2",
            &[DbValue::Text(old), DbValue::Text(experiment.id.clone())],
        )
        .expect("backdate fitness");
    assert_eq!(
        store
            .health_snapshot()
            .expect("stale before seal")
            .stuck_running(7),
        vec![experiment.id.clone()]
    );

    store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    assert!(
        store
            .health_snapshot()
            .expect("fresh after seal")
            .stuck_running(7)
            .is_empty(),
        "recent seal counts as recorded progress"
    );
}

#[test]
fn set_health_metadata_validates_interval_and_refuses_resolved() {
    use crate::types::ExperimentBlockReason;
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );

    // Zero interval is rejected.
    let err = store
        .set_health_metadata(&experiment.id, Some(Some(0)), None)
        .expect_err("zero interval must fail");
    assert!(matches!(
        err,
        ExperimentationError::InvalidExpectedProgressInterval(0)
    ));

    // Setting interval + block_reason updates metadata without changing status.
    let updated = store
        .set_health_metadata(
            &experiment.id,
            Some(Some(21)),
            Some(Some(ExperimentBlockReason::ExternalDependency)),
        )
        .expect("set health metadata");
    assert_eq!(updated.status, ExperimentStatus::Running);
    assert_eq!(updated.expected_progress_interval_days, Some(21));
    assert_eq!(
        updated.block_reason,
        Some(ExperimentBlockReason::ExternalDependency)
    );

    // Clearing block_reason returns it to None while preserving interval.
    let unblocked = store
        .set_health_metadata(&experiment.id, None, Some(None))
        .expect("clear block reason");
    assert_eq!(unblocked.expected_progress_interval_days, Some(21));
    assert_eq!(unblocked.block_reason, None);

    // Resolving the experiment freezes health metadata too.
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r1".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Rejected,
            None,
            &["no headroom".to_string()],
            None,
            &[],
        )
        .expect("reject");
    let err = store
        .set_health_metadata(
            &experiment.id,
            None,
            Some(Some(ExperimentBlockReason::OperatorDecision)),
        )
        .expect_err("resolved experiment refuses metadata mutation");
    assert!(matches!(err, ExperimentationError::ExperimentResolved(_)));
}

/// mcp-tool-review EX-15: the one-baseline rule and the proposed ->
/// running flip hold under concurrent registration. The status check,
/// the baseline check, the insert and the flip are one write
/// transaction; before, they were four separate statements on pooled
/// connections. Runs on a multi-connection file-backed pool, like the
/// selection race below.
#[test]
fn concurrent_baseline_registrations_record_exactly_one_baseline() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("experimentation-baseline-race.db");
    let db_path = db_path.to_string_lossy().to_string();
    let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
    let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
        Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
    let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
    let experiment = propose(&store, "skill", None);

    let (winners, losers) = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for index in 0..6 {
            let store = Arc::clone(&store);
            let experiment_id = experiment.id.clone();
            handles.push(scope.spawn(move || {
                store.register_variant(
                    &experiment_id,
                    &serde_json::json!({"name": format!("baseline-{index}")}),
                    None,
                    VARIANT_ROLE_BASELINE,
                    None,
                )
            }));
        }
        let mut winners = 0;
        let mut losers = 0;
        for handle in handles {
            match handle.join().expect("registration thread") {
                Ok(_) => winners += 1,
                Err(ExperimentationError::DuplicateBaseline(..)) => losers += 1,
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        (winners, losers)
    });
    assert_eq!(winners, 1, "exactly one baseline registers");
    assert_eq!(losers, 5, "the others are refused as a second baseline");
    let variants = store
        .variants_for_experiment(&experiment.id)
        .expect("variants");
    assert_eq!(variants.len(), 1, "exactly one variant row");
    assert_eq!(
        store
            .experiment_by_id(&experiment.id)
            .expect("reload")
            .status,
        ExperimentStatus::Running
    );
}

/// mcp-tool-review EX-15: the held-out rule holds under concurrent
/// final evaluations. Measured before the fix (2026-11-12, this test, 40
/// runs on the file-backed pool): in 6 runs, 2 or 3 of 8 concurrent final
/// evaluations citing the SAME run ref were all accepted, because the
/// overlap check and the insert were separate statements. They are now
/// one write transaction.
#[test]
fn concurrent_final_evaluations_never_share_a_run_ref() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("experimentation-ref-race.db");
    let db_path = db_path.to_string_lossy().to_string();
    let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
    let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
        Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
    let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
    let experiment = propose(&store, "skill", None); // ceiling 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["base".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");

    let winners = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..8 {
            let store = Arc::clone(&store);
            let experiment_id = experiment.id.clone();
            let variant_id = baseline.id.clone();
            handles.push(scope.spawn(move || {
                store.record_final_evaluation(
                    &experiment_id,
                    &variant_id,
                    &["held-out".to_string()],
                    1,
                    &serde_json::json!({}),
                )
            }));
        }
        let mut winners = 0;
        for handle in handles {
            match handle.join().expect("final evaluation thread") {
                Ok(_) => winners += 1,
                Err(ExperimentationError::RunRefsNotDisjoint(_)) => {}
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        winners
    });
    assert_eq!(winners, 1, "exactly one final evaluation takes the ref");
    assert_eq!(
        store
            .final_evaluations_for_experiment(&experiment.id)
            .expect("final evaluations")
            .len(),
        1
    );
}

/// mcp-tool-review EX-15: a seal accounts for every baseline record
/// written before it. Each fitness record of the baseline either is
/// listed in the seal's `baseline_fitness_ids` or cites the seal.
/// Measured before the fix (2026-11-12, this test, 300 runs on the
/// file-backed pool): 253 runs left 1 to 8 baseline records with no
/// seal_id outside the seal's evidence, because the seal read the
/// baseline's records and inserted itself in separate statements. Both
/// are now one write transaction.
#[test]
fn a_seal_accounts_for_every_baseline_record_written_before_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("experimentation-seal-race.db");
    let db_path = db_path.to_string_lossy().to_string();
    let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
    let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
        Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
    let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));
    let experiment = propose(&store, "skill", None); // ceiling 18
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["base-0".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("first baseline fitness");

    std::thread::scope(|scope| {
        let mut recorders = Vec::new();
        for index in 1..=8 {
            let store = Arc::clone(&store);
            let experiment_id = experiment.id.clone();
            let variant_id = baseline.id.clone();
            recorders.push(scope.spawn(move || {
                store.record_fitness(
                    &experiment_id,
                    &variant_id,
                    &[format!("base-{index}")],
                    1,
                    &serde_json::json!({}),
                    None,
                    &[],
                    FitnessKind::Admission,
                )
            }));
        }
        let sealer = {
            let store = Arc::clone(&store);
            let experiment_id = experiment.id.clone();
            let variant_id = baseline.id.clone();
            scope.spawn(move || store.seal_experiment(&experiment_id, &variant_id, Some(0.5), None))
        };
        for recorder in recorders {
            match recorder.join().expect("recorder thread") {
                Ok(_) | Err(ExperimentationError::SealCitationMissing(..)) => {}
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        sealer
            .join()
            .expect("sealer thread")
            .expect("the seal lands");
    });

    let seal = store
        .seal_for_experiment(&experiment.id)
        .expect("seal read")
        .expect("sealed");
    let uncited = store
        .fitness_for_experiment(&experiment.id)
        .expect("baseline fitness")
        .into_iter()
        .filter(|record| record.variant_id == baseline.id && record.seal_id.is_none())
        .filter(|record| !seal.baseline_fitness_ids.contains(&record.id))
        .count();
    assert_eq!(
        uncited, 0,
        "a baseline record with no seal_id is missing from the seal's evidence"
    );
}

/// The §P8.9 follow-up (2026-10-01): concurrent selections on one
/// experiment record exactly one fossil. The insert and the conditional
/// resolve are ONE transaction; a loser's UPDATE sees the winner's
/// committed status, rolls back its insert, and surfaces
/// `ExperimentResolved` — never a double-recorded verdict. Runs on a
/// multi-connection file-backed pool (the in-memory helper is
/// max_size(1) and serializes at the pool, which cannot reproduce the
/// race).
#[test]
fn concurrent_selections_record_exactly_one_fossil() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("experimentation-race.db");
    let db_path = db_path.to_string_lossy().to_string();
    let pool = SqliteDriver::file_pool(&db_path).expect("file pool");
    let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
        Arc::new(SqliteDriver::new_labeled(pool, db_path.as_str()));
    let store = Arc::new(ExperimentationStore::with_driver(driver).expect("race store"));

    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        Some("baseline"),
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    let variant = variant(&store, &experiment.id, "challenger", None, None);
    store
        .record_fitness(
            &experiment.id,
            &variant.id,
            &["challenger report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.8}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("challenger fitness");

    let (winners, losers) = std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..4 {
            let store = Arc::clone(&store);
            let experiment_id = experiment.id.clone();
            let variant_id = variant.id.clone();
            handles.push(scope.spawn(move || {
                store.record_selection_with_outcomes(
                    &experiment_id,
                    ResolutionToken::Selected,
                    Some(&variant_id),
                    &[],
                    Some("algedonic test"),
                    &[],
                )
            }));
        }
        let mut winners = 0;
        let mut losers = 0;
        for handle in handles {
            match handle.join().expect("selection thread") {
                Ok(_) => winners += 1,
                Err(ExperimentationError::ExperimentResolved(_)) => losers += 1,
                Err(other) => panic!("unexpected error: {other}"),
            }
        }
        (winners, losers)
    });
    assert_eq!(winners, 1, "exactly one selection records");
    assert_eq!(losers, 3, "the losers surface ExperimentResolved");
    let selections = store
        .selections_for_experiment(&experiment.id)
        .expect("selections");
    assert_eq!(selections.len(), 1, "exactly one fossil row");
    assert_eq!(
        store
            .experiment_by_id(&experiment.id)
            .expect("reload")
            .status,
        ExperimentStatus::Resolved
    );
}

#[test]
fn rubric_bundle_round_trips_on_the_declaration() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    assert_eq!(experiment.rubrics.len(), 2);
    assert_eq!(experiment.rubrics[0].id, "pass_rate_threshold");
    assert_eq!(experiment.rubrics[0].kind, RUBRIC_KIND_METRIC);
    assert_eq!(experiment.rubrics[1].kind, RUBRIC_KIND_IMPLEMENTATION);
}

#[test]
fn rubric_validation_rejects_missing_kinds_duplicates_and_bad_ids() {
    let metric = || Rubric {
        id: "pass_rate".to_string(),
        description: "pass rate reaches threshold".to_string(),
        kind: RUBRIC_KIND_METRIC.to_string(),
        verification: RubricVerification::ReportRef {
            harness: "eval_harness".to_string(),
        },
        authority: None,
    };
    let implementation = || Rubric {
        id: "uses_gate".to_string(),
        description: "routes the gate through lisp_eval".to_string(),
        kind: RUBRIC_KIND_IMPLEMENTATION.to_string(),
        verification: RubricVerification::Contains {
            spec: "lisp_eval".to_string(),
        },
        authority: None,
    };
    // Empty bundle.
    assert!(matches!(
        validate_rubrics(&[]),
        Err(ExperimentationError::RubricsRequired)
    ));
    // Missing the metric rubric.
    assert!(matches!(
        validate_rubrics(&[implementation()]),
        Err(ExperimentationError::RubricsMissingKind(kind)) if kind == "metric"
    ));
    // Missing the implementation/grounded_report rubric.
    assert!(matches!(
        validate_rubrics(&[metric()]),
        Err(ExperimentationError::RubricsMissingKind(_))
    ));
    // Duplicate ids.
    let duplicate = vec![
        metric(),
        Rubric {
            id: "pass_rate".to_string(),
            description: "duplicate id".to_string(),
            kind: RUBRIC_KIND_GROUNDED_REPORT.to_string(),
            verification: RubricVerification::ReportRef {
                harness: "eval_harness".to_string(),
            },
            authority: None,
        },
    ];
    assert!(matches!(
        validate_rubrics(&duplicate),
        Err(ExperimentationError::DuplicateRubricId(_))
    ));
    // Unknown kind.
    let unknown = vec![
        Rubric {
            id: "a".to_string(),
            description: "d".to_string(),
            kind: "vibe".to_string(),
            verification: RubricVerification::Contains {
                spec: "x".to_string(),
            },
            authority: None,
        },
        implementation(),
    ];
    assert!(matches!(
        validate_rubrics(&unknown),
        Err(ExperimentationError::UnknownRubricKind(_))
    ));
    // Non-snake-case id.
    let bad_id = vec![
        Rubric {
            id: "PassRate".to_string(),
            ..metric()
        },
        implementation(),
    ];
    assert!(matches!(
        validate_rubrics(&bad_id),
        Err(ExperimentationError::RubricIdInvalid(_))
    ));
    // A valid bundle passes.
    assert!(validate_rubrics(&[metric(), implementation()]).is_ok());
}

#[test]
fn variant_roles_are_enforced_one_baseline_and_parented_ablations() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    assert_eq!(baseline.role, VARIANT_ROLE_BASELINE);

    // Exactly one baseline — the refusal names the existing one.
    let error = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({"name": "second baseline"}),
            None,
            VARIANT_ROLE_BASELINE,
            None,
        )
        .expect_err("second baseline refused");
    assert!(matches!(
        &error,
        ExperimentationError::DuplicateBaseline(id, existing)
            if id == &experiment.id && existing == &baseline.id
    ));

    // An ablation names its parent — the component it ablates.
    let error = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({"name": "orphan ablation"}),
            None,
            VARIANT_ROLE_ABLATION,
            None,
        )
        .expect_err("unparented ablation refused");
    assert!(matches!(error, ExperimentationError::AblationWithoutParent));
    let ablation = variant_role(
        &store,
        &experiment.id,
        "no gate",
        Some(&baseline.id),
        None,
        VARIANT_ROLE_ABLATION,
    );
    assert_eq!(ablation.role, VARIANT_ROLE_ABLATION);
    assert_eq!(
        ablation.parent_variant_id.as_deref(),
        Some(baseline.id.as_str())
    );

    // Unknown roles are refused.
    let error = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({"name": "vibe"}),
            None,
            "vibe",
            None,
        )
        .expect_err("unknown role refused");
    assert!(matches!(error, ExperimentationError::UnknownVariantRole(_)));

    // The default path registers a challenger.
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    assert_eq!(challenger.role, VARIANT_ROLE_CHALLENGER);
}

#[test]
fn scientific_hypothesis_layer_round_trips() {
    // D2 (operator ruling 2026-10-15): the registry is the general lab
    // notebook — a scientific-hypothesis experiment declares and
    // queries like any other layer.
    let store = store();
    let experiment = propose(&store, "scientific_hypothesis", None);
    assert_eq!(experiment.layer, "scientific_hypothesis");
    let hypotheses = store
        .population(Some("scientific_hypothesis"), None, None, 50)
        .expect("population");
    assert_eq!(hypotheses.len(), 1);
    assert_eq!(hypotheses[0].id, experiment.id);
}

#[test]
fn seal_freezes_the_contract_and_gates_challengers() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );

    // Pre-seal, a challenger cannot record fitness.
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    let error = store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["r".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("pre-seal challenger fitness refused");
    assert!(matches!(
        error,
        ExperimentationError::ExperimentNotSealed(_)
    ));

    // The baseline measures, then the seal freezes the contract.
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline run".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.6}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
        .expect("seal");
    assert_eq!(seal.baseline_variant_id, baseline.id);
    assert_eq!(seal.baseline_fitness_ids.len(), 1);
    assert_eq!(seal.fingerprint.len(), 64, "SHA-256 hex");

    // An identical retried seal converges on the existing record.
    let retried = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
        .expect("replay converges");
    assert_eq!(retried.id, seal.id);

    // A different seal attempt is a typed refusal.
    let error = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.7), None)
        .expect_err("different seal refused");
    assert!(matches!(error, ExperimentationError::AlreadySealed(_, _)));

    // Post-seal, challenger fitness cites the seal.
    let fitness = store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["challenger run".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.8}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("post-seal challenger fitness");
    assert_eq!(fitness.seal_id.as_deref(), Some(seal.id.as_str()));

    // Without the citation, post-seal fitness is refused.
    let error = store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["r".to_string()],
            1,
            &serde_json::json!({}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("missing citation refused");
    assert!(matches!(
        error,
        ExperimentationError::SealCitationMissing(_, _)
    ));

    // A wrong citation is refused.
    let error = store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["r".to_string()],
            1,
            &serde_json::json!({}),
            Some("seal_other"),
            &[],
            FitnessKind::Admission,
        )
        .expect_err("wrong seal refused");
    assert!(matches!(error, ExperimentationError::SealMismatch(_, _)));
}

#[test]
fn seal_headroom_and_baseline_role_are_enforced() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["r".to_string()],
            1,
            &serde_json::json!({"pass_rate": 1.0}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("saturated baseline fitness");

    // A saturated baseline is the no-headroom void condition (§5 Q6).
    let error = store
        .seal_experiment(&experiment.id, &baseline.id, Some(1.0), None)
        .expect_err("saturation refused");
    assert!(matches!(
        error,
        ExperimentationError::NoHeadroom(rate) if rate == 1.0
    ));

    // An out-of-range rate is invalid input.
    let error = store
        .seal_experiment(&experiment.id, &baseline.id, Some(1.5), None)
        .expect_err("out-of-range rate refused");
    assert!(matches!(
        error,
        ExperimentationError::SealPassRateInvalid(_)
    ));

    // The seal's variant must carry the baseline role.
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    let error = store
        .seal_experiment(&experiment.id, &challenger.id, Some(0.6), None)
        .expect_err("non-baseline seal refused");
    assert!(matches!(
        error,
        ExperimentationError::SealBaselineMismatch(_, _)
    ));

    // An unmeasured baseline cannot seal.
    let fresh = propose(&store, "skill", None);
    let fresh_baseline = variant_role(
        &store,
        &fresh.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let error = store
        .seal_experiment(&fresh.id, &fresh_baseline.id, Some(0.6), None)
        .expect_err("unmeasured baseline refused");
    assert!(matches!(error, ExperimentationError::SealFitnessMissing));
}

#[test]
fn seal_fingerprint_is_deterministic_over_the_contract() {
    let store = store();
    let seal_baseline = |experiment: &ExperimentRecord| -> SealRecord {
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal")
    };
    // Identical declarations seal to identical fingerprints.
    let first = propose(&store, "skill", None);
    let second = propose(&store, "skill", None);
    let first_seal = seal_baseline(&first);
    let second_seal = seal_baseline(&second);
    assert_eq!(first_seal.fingerprint, second_seal.fingerprint);

    // A different contract seals to a different fingerprint.
    let third = store
        .propose_experiment(ExperimentProposal {
            hypothesis: "Different contract",
            layer: "skill",
            genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
            eval_set: &serde_json::json!({"task_set": "fixed-5"}),
            fitness_fn: "evaluator pass rate on the fixed set",
            noise_band: &serde_json::json!({"cost_band_pct": 20}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "c".to_string(),
                confidence: 0.7,
            },
            budget: &serde_json::json!({"max_runs": 18}),
            max_runs: 18,
            linked_goal_id: None,
            continues_experiment_id: None,
            expected_progress_interval_days: None,
            block_reason: None,
            experiment_key: None,
            design_spec: None,
        })
        .expect("propose");
    let third_seal = seal_baseline(&third);
    assert_ne!(first_seal.fingerprint, third_seal.fingerprint);
}

#[test]
fn final_evaluation_requires_seal_disjointness_and_budget() {
    let store = store();
    let experiment = propose(&store, "skill", None); // max_runs = 18

    // No seal — the final evaluation requires one (P3).
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let error = store
        .record_final_evaluation(
            &experiment.id,
            &baseline.id,
            &["r".to_string()],
            1,
            &serde_json::json!({}),
        )
        .expect_err("unsealed final evaluation refused");
    assert!(matches!(
        error,
        ExperimentationError::ExperimentNotSealed(_)
    ));

    // The sealed flow: baseline (3 runs) + seal + challenger (3 runs).
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["b1".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.6}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
        .expect("seal");
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    store
        .record_fitness(
            &experiment.id,
            &challenger.id,
            &["c1".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.8}),
            Some(&seal.id),
            &[],
            FitnessKind::Admission,
        )
        .expect("challenger fitness");

    // A reused run ref is a typed refusal naming the overlap.
    let error = store
        .record_final_evaluation(
            &experiment.id,
            &challenger.id,
            &["c1".to_string()],
            3,
            &serde_json::json!({}),
        )
        .expect_err("overlapping refs refused");
    assert!(matches!(
        error,
        ExperimentationError::RunRefsNotDisjoint(overlap) if overlap == vec!["c1".to_string()]
    ));

    // A disjoint selection set records under the seal and the budget.
    let final_eval = store
        .record_final_evaluation(
            &experiment.id,
            &challenger.id,
            &["f1".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.85}),
        )
        .expect("final evaluation");
    assert_eq!(final_eval.seal_id, seal.id);
    assert_eq!(final_eval.variant_id, challenger.id);
    let readback = store
        .final_evaluations_for_experiment(&experiment.id)
        .expect("readback");
    assert_eq!(readback.len(), 1);
    assert_eq!(readback[0].id, final_eval.id);

    // The budget counts fitness + final evaluations: 9 recorded, a
    // 10-run final evaluation would make 19 > 18 — typed refusal.
    let error = store
        .record_final_evaluation(
            &experiment.id,
            &challenger.id,
            &["f2".to_string()],
            10,
            &serde_json::json!({}),
        )
        .expect_err("over ceiling refused");
    assert!(matches!(
        error,
        ExperimentationError::BudgetExhausted(id, would, ceiling)
            if id == experiment.id && would == 19 && ceiling == 18
    ));
}

// ── Scientific-design evolution (task `f1a90cd2`) ────────────────────

/// Propose an experiment carrying a typed `DesignSpec` — the scientific
/// declaration the artifact-only `propose` helper cannot express.
fn propose_design(
    store: &ExperimentationStore,
    design_spec: &serde_json::Value,
) -> ExperimentRecord {
    store
        .propose_experiment(ExperimentProposal {
            hypothesis: "Carrier exposure versus targeting dominates ADC efficacy",
            layer: "scientific_hypothesis",
            genotype_refs: &["experimental-design/design-spec-v1".to_string()],
            eval_set: &serde_json::json!({"schema": "experimental-design-registry-adapter-v1"}),
            fitness_fn: "primary interaction confidence width relative to the ratified margin",
            noise_band: &serde_json::json!({"tie_rule": "within the practical margin"}),
            rubrics: &rubrics(),
            prediction: &Prediction {
                claim: "targeting contributes a practically meaningful advantage".to_string(),
                confidence: 0.6,
            },
            budget: &serde_json::json!({"max_runs": 24}),
            max_runs: 24,
            linked_goal_id: None,
            continues_experiment_id: None,
            expected_progress_interval_days: None,
            block_reason: None,
            experiment_key: None,
            design_spec: Some(design_spec),
        })
        .expect("propose with design")
}

fn design_spec(stopping: &str) -> serde_json::Value {
    serde_json::json!({
        "spec_version": "design-spec-v1",
        "spec_id": "adc-factorial-v1",
        "design_family": "blocked_factorial",
        "stopping": stopping,
    })
}

/// Register the baseline arm and record its fitness — the pre-seal
/// preamble every seal test needs.
fn baseline_with_fitness(
    store: &ExperimentationStore,
    experiment_id: &str,
    pass_rate: f64,
) -> VariantRecord {
    let baseline = variant_role(
        store,
        experiment_id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            experiment_id,
            &baseline.id,
            &["baseline report".to_string()],
            2,
            &serde_json::json!({"pass_rate": pass_rate}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    baseline
}

/// Criterion 1: a typed, versioned `design_spec` is stored and read back
/// through the record; a legacy eval_set-only declaration carries `None`.
#[test]
fn design_spec_is_stored_and_read_back() {
    let store = store();
    let with_design = propose_design(&store, &design_spec("fixed: all branches once"));
    assert_eq!(
        with_design
            .design_spec
            .as_ref()
            .and_then(|v| v.get("spec_id")),
        Some(&serde_json::json!("adc-factorial-v1")),
    );
    let readback = store.experiment_by_id(&with_design.id).expect("readback");
    assert!(readback.design_spec.is_some());

    // Legacy artifact declaration: no design_spec.
    let legacy = propose(&store, "skill", None);
    assert!(legacy.design_spec.is_none());
}

/// The store persists whatever design object it is handed — the
/// version check is a tool-boundary contract (`validate_design_spec`,
/// pinned in `tool_behavior.rs`), matching the `validate_rubrics` split.
/// This pins the store half: an arbitrary object round-trips.
#[test]
fn store_round_trips_the_design_object_verbatim() {
    let store = store();
    let design = serde_json::json!({"spec_version": "design-spec-v1", "nested": {"a": 1}});
    let experiment = propose_design(&store, &design);
    assert_eq!(experiment.design_spec.as_ref(), Some(&design));
}

/// Criterion 1 (fingerprint): changing only the DesignSpec yields a
/// different seal fingerprint — post-seal design drift is refused, not
/// silently reused.
#[test]
fn design_spec_joins_the_seal_fingerprint() {
    let store = store();
    let seal_for = |stopping: &str| -> SealRecord {
        let experiment = propose_design(&store, &design_spec(stopping));
        let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal")
    };
    let fixed = seal_for("fixed: all branches once");
    let sequential = seal_for("sequential: stop at 3 matches");
    assert_ne!(fixed.fingerprint, sequential.fingerprint);

    // A design-less legacy seal fingerprints stably (design_spec → null).
    let legacy = propose(&store, "skill", None);
    let legacy_baseline = baseline_with_fitness(&store, &legacy.id, 0.6);
    let a = store
        .seal_experiment(&legacy.id, &legacy_baseline.id, Some(0.6), None)
        .expect("legacy seal");
    assert!(a.baseline_pass_rate == Some(0.6));
    assert!(a.scientific_headroom.is_none());
}

/// A retried headroom seal converges only on the IDENTICAL attestation
/// (dual-axis review H6): a different scientific_headroom under the
/// same seal is a different attempt — AlreadySealed, never a silent
/// convergence.
#[test]
fn a_headroom_seal_refuses_a_different_headroom_on_replay() {
    let store = store();
    let experiment = propose_design(&store, &design_spec("fixed"));
    let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
    let headroom = ScientificHeadroom {
        design_family: "single_arm".to_string(),
        criterion: "the single-arm interval width is below the ratified margin".to_string(),
        evidence: vec!["power simulation report".to_string()],
    };
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
        .expect("headroom seal");

    // An identical retry converges on the existing record.
    let retried = store
        .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
        .expect("identical replay converges");
    assert_eq!(retried.id, seal.id);

    // A different headroom attestation is a different attempt.
    let different = ScientificHeadroom {
        design_family: "single_arm".to_string(),
        criterion: "A DIFFERENT criterion under the same seal".to_string(),
        evidence: vec!["power simulation report".to_string()],
    };
    let error = store
        .seal_experiment(&experiment.id, &baseline.id, None, Some(&different))
        .expect_err("different headroom refused");
    assert!(matches!(error, ExperimentationError::AlreadySealed(_, _)));
}

/// Criterion 2: a design-family seal attests `scientific_headroom` with no
/// baseline pass rate; supplying both or neither is a typed refusal.
/// Covers the single-arm and observational-estimation design families.
#[test]
fn scientific_headroom_replaces_the_pass_rate() {
    let store = store();
    for family in ["single_arm", "observational_estimation"] {
        let experiment = propose_design(&store, &design_spec("fixed"));
        let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
        let headroom = ScientificHeadroom {
            design_family: family.to_string(),
            criterion: "the estimate interval width is below the ratified margin".to_string(),
            evidence: vec!["power simulation report".to_string()],
        };
        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, None, Some(&headroom))
            .expect("headroom seal");
        assert!(seal.baseline_pass_rate.is_none());
        assert_eq!(
            seal.scientific_headroom
                .as_ref()
                .map(|h| h.design_family.as_str()),
            Some(family)
        );
    }

    let headroom = ScientificHeadroom {
        design_family: "single_arm".to_string(),
        criterion: "the single-arm interval width is below the ratified margin".to_string(),
        evidence: vec!["power simulation report".to_string()],
    };

    // Both supplied → typed refusal.
    let both = propose_design(&store, &design_spec("fixed"));
    let both_baseline = baseline_with_fitness(&store, &both.id, 0.6);
    let error = store
        .seal_experiment(&both.id, &both_baseline.id, Some(0.6), Some(&headroom))
        .expect_err("both attestations refused");
    assert!(matches!(
        error,
        ExperimentationError::SealAttestationConflict
    ));

    // Neither supplied → typed refusal.
    let neither = propose_design(&store, &design_spec("fixed"));
    let neither_baseline = baseline_with_fitness(&store, &neither.id, 0.6);
    let error = store
        .seal_experiment(&neither.id, &neither_baseline.id, None, None)
        .expect_err("no attestation refused");
    assert!(matches!(
        error,
        ExperimentationError::SealAttestationConflict
    ));
}

/// Every scientific outcome is stored on its own field under its own
/// name, with no variant required; only `rejected` needs a reason.
#[test]
fn every_scientific_outcome_is_stored_as_itself() {
    for outcome in ScientificOutcome::ALL {
        let store = store();
        let experiment = propose_design(&store, &design_spec("fixed"));
        let baseline = baseline_with_fitness(&store, &experiment.id, 0.6);
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal");
        let reasons: Vec<String> = if *outcome == ScientificOutcome::Rejected {
            vec!["no variant beat the margin".to_string()]
        } else {
            Vec::new()
        };
        let (selection, resolved) = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Scientific(*outcome),
                None,
                &reasons,
                Some("algedonic test"),
                &[],
            )
            .expect("selection");
        assert_eq!(selection.scientific_outcome, Some(*outcome));
        assert_eq!(selection.verdict, ResolutionToken::Scientific(*outcome));
        assert_eq!(resolved.status, ExperimentStatus::Resolved);
    }
}

/// Criterion 3 (vocabulary): the typed resolution parses only its closed
/// vocabularies. An unknown token is a parse failure at the tool boundary,
/// and a scientific outcome is never renamed selected/rejected.
#[test]
fn scientific_outcome_vocabulary_is_closed() {
    assert!("proved".parse::<ScientificOutcome>().is_err());
    assert!("proved".parse::<ResolutionToken>().is_err());
    assert_eq!(
        "rejected".parse::<ScientificOutcome>(),
        Ok(ScientificOutcome::Rejected)
    );
    assert_eq!(
        "inconclusive".parse::<ResolutionToken>(),
        Ok(ResolutionToken::Scientific(ScientificOutcome::Inconclusive))
    );
    assert_eq!(
        "selected".parse::<ResolutionToken>(),
        Ok(ResolutionToken::Selected)
    );
}

/// Criterion 4 (legacy): a legacy artifact experiment still seals with a
/// pass rate and resolves selected/rejected — the scientific vocabulary
/// is additive, never a replacement.
#[test]
fn legacy_artifact_experiments_are_unchanged() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = baseline_with_fitness(&store, &experiment.id, 0.5);
    let seal = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("legacy seal");
    assert_eq!(seal.baseline_pass_rate, Some(0.5));
    let (selection, updated) = store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            Some(&baseline.id),
            &[],
            Some("algedonic test"),
            &[],
        )
        .expect("legacy selection");
    assert_eq!(selection.verdict, ResolutionToken::Selected);
    assert!(selection.scientific_outcome.is_none());
    assert_eq!(updated.status, ExperimentStatus::Resolved);
}

/// EX-17 item 3 pin: `max_runs` is stored in its dedicated column only,
/// stripped from the stored `budget` JSON (while preserving all other
/// budget keys), and legacy rows that still carry `max_runs` inside
/// `budget` converge on identical replay.
#[test]
fn budget_json_does_not_duplicate_max_runs_and_legacy_rows_still_replay() {
    let store = store();
    let created = propose(&store, "skill", Some("ex17-key"));
    assert_eq!(created.max_runs, 18);
    assert!(
        created.budget.get("max_runs").is_none(),
        "stored budget JSON must not duplicate max_runs: {}",
        created.budget
    );
    assert_eq!(created.budget["energy_budget"], "one eval run");

    // Replaying with the original caller payload (including max_runs)
    // converges onto the existing experiment.
    let replayed = propose(&store, "skill", Some("ex17-key"));
    assert_eq!(replayed.id, created.id);

    // Simulate a legacy row whose `budget` JSON still carries `max_runs`:
    // replay must still converge and read `max_runs` from the column.
    store
        .driver
        .execute(
            "UPDATE experiments SET budget = ?1 WHERE id = ?2",
            &[
                DbValue::Text(r#"{"energy_budget":"one eval run","max_runs":18}"#.to_string()),
                DbValue::Text(created.id.clone()),
            ],
        )
        .expect("simulate legacy row");
    let legacy_replayed = propose(&store, "skill", Some("ex17-key"));
    assert_eq!(legacy_replayed.id, created.id);
    assert_eq!(legacy_replayed.max_runs, 18);
}

/// EX-17 item 4 pin: `population_summaries` returns compact rows without
/// large declaration blobs.
#[test]
fn population_summaries_returns_compact_fields() {
    let store = store();
    let created = propose(&store, "skill", None);
    let summaries = store
        .population_summaries(Some("skill"), None, None, 10)
        .expect("summaries");
    assert_eq!(summaries.len(), 1);
    let summary = &summaries[0];
    assert_eq!(summary.id, created.id);
    assert_eq!(summary.hypothesis, created.hypothesis);
    assert_eq!(summary.layer, "skill");
    assert_eq!(summary.status, ExperimentStatus::Proposed);
    assert_eq!(summary.max_runs, 18);
    assert_eq!(summary.prediction.confidence, 0.7);
    let json = serde_json::to_value(summary).expect("serialize summary");
    for omitted in [
        "eval_set",
        "rubrics",
        "genotype_refs",
        "noise_band",
        "budget",
        "design_spec",
        "fitness_fn",
    ] {
        assert!(
            json.get(omitted).is_none(),
            "summary must omit heavy field {omitted}"
        );
    }
}

#[test]
fn disqualifier_and_pinned_authority_validate_and_reject_unknown() {
    use crate::types::{
        RUBRIC_AUTHORITIES, RUBRIC_AUTHORITY_DETERMINISTIC, RUBRIC_AUTHORITY_NAMED_HUMAN,
        RUBRIC_AUTHORITY_PINNED_AI_JUDGE, RUBRIC_KIND_DISQUALIFIER,
    };
    let bundle = vec![
        Rubric {
            id: "pass_rate".to_string(),
            description: "pass rate reaches threshold".to_string(),
            kind: RUBRIC_KIND_METRIC.to_string(),
            verification: RubricVerification::ReportRef {
                harness: "eval_harness".to_string(),
            },
            authority: Some(RUBRIC_AUTHORITY_DETERMINISTIC.to_string()),
        },
        Rubric {
            id: "grounded_report_ok".to_string(),
            description: "blinded report passes rubric".to_string(),
            kind: RUBRIC_KIND_GROUNDED_REPORT.to_string(),
            verification: RubricVerification::ReportRef {
                harness: "blinded_assessor".to_string(),
            },
            authority: Some(RUBRIC_AUTHORITY_PINNED_AI_JUDGE.to_string()),
        },
        Rubric {
            id: "no_hardcoded_bypass".to_string(),
            description: "voids payout if agent hardcodes test outputs".to_string(),
            kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
            verification: RubricVerification::NotContains {
                spec: "HARDCODED_BYPASS".to_string(),
            },
            authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.to_string()),
        },
    ];
    assert_eq!(RUBRIC_AUTHORITIES.len(), 3);
    assert!(validate_rubrics(&bundle).is_ok());

    let bad_auth = vec![
        Rubric {
            authority: Some("self_graded".to_string()),
            ..bundle[0].clone()
        },
        bundle[1].clone(),
    ];
    assert!(matches!(
        validate_rubrics(&bad_auth),
        Err(ExperimentationError::UnknownRubricAuthority(a)) if a == "self_graded"
    ));
}

#[test]
fn fitness_declared_assumptions_round_trip_and_reject_blank() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let baseline = store
        .register_variant(
            &experiment.id,
            &serde_json::json!({"v": "base"}),
            None,
            VARIANT_ROLE_BASELINE,
            None,
        )
        .expect("baseline");
    let assumptions = vec![
        "assumes fixed OpenRouter embedding model".to_string(),
        "assumes single-tenant local SQLCipher store".to_string(),
    ];
    let recorded = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["run-1".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &assumptions,
            FitnessKind::Admission,
        )
        .expect("fitness with assumptions");
    assert_eq!(recorded.declared_assumptions, assumptions);

    let loaded = store
        .fitness_for_experiment(&experiment.id)
        .expect("load fitness");
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].declared_assumptions, assumptions);

    let blank_err = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["run-2".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.6}),
            None,
            &["  ".to_string()],
            FitnessKind::Admission,
        )
        .expect_err("blank assumption must be rejected");
    assert!(matches!(
        blank_err,
        ExperimentationError::Empty("declared_assumptions entry")
    ));
}

/// Loop-closure reopen/recovery check (testing-protocol.md §4):
/// a full lifecycle (propose → variants → baseline fitness → seal →
/// challenger fitness → final evaluation → selection fossil) written to a
/// file-backed SQLite store must survive closing the pool and reopening a
/// fresh store over the same file, preserving lineage, seal fingerprint,
/// declared assumptions, budget accounting, and replay convergence.
#[test]
fn file_backed_store_reopens_with_full_lifecycle_state_intact() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("experimentation-reopen.db");
    let db_path_str = db_path.to_string_lossy().to_string();

    let (
        experiment_id,
        baseline_id,
        challenger_id,
        ablation_id,
        seal_id,
        seal_fingerprint,
        final_eval_id,
        selection_id,
    ) = {
        let pool = SqliteDriver::file_pool(&db_path_str).expect("file pool 1");
        let driver: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
            Arc::new(SqliteDriver::new_labeled(pool, db_path_str.as_str()));
        let store = ExperimentationStore::with_driver(driver).expect("store 1");

        let experiment = propose(&store, "skill", Some("reopen-key"));
        let baseline = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"v": "base"}),
                None,
                VARIANT_ROLE_BASELINE,
                Some("base-key"),
            )
            .expect("baseline");
        let challenger = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"v": "challenger"}),
                Some(&baseline.id),
                VARIANT_ROLE_CHALLENGER,
                Some("challenger-key"),
            )
            .expect("challenger");
        let ablation = store
            .register_variant(
                &experiment.id,
                &serde_json::json!({"v": "ablation"}),
                Some(&challenger.id),
                VARIANT_ROLE_ABLATION,
                None,
            )
            .expect("ablation");

        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["run-base-1".to_string()],
                2,
                &serde_json::json!({"pass_rate": 0.6}),
                None,
                &["fixed local eval harness".to_string()],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");

        let seal = store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.6), None)
            .expect("seal");

        store
            .record_fitness(
                &experiment.id,
                &challenger.id,
                &["run-chal-1".to_string()],
                3,
                &serde_json::json!({"pass_rate": 0.85}),
                Some(&seal.id),
                &["same eval harness as baseline".to_string()],
                FitnessKind::Admission,
            )
            .expect("challenger fitness");

        let final_eval = store
            .record_final_evaluation(
                &experiment.id,
                &challenger.id,
                &["held-out-1".to_string()],
                4,
                &serde_json::json!({"pass_rate": 0.88}),
            )
            .expect("final eval");

        let (selection, _) = store
            .record_selection_with_outcomes(
                &experiment.id,
                ResolutionToken::Selected,
                Some(&challenger.id),
                &[],
                Some("algedonic-card-42"),
                &[],
            )
            .expect("selection");

        (
            experiment.id,
            baseline.id,
            challenger.id,
            ablation.id,
            seal.id,
            seal.fingerprint,
            final_eval.id,
            selection.id,
        )
    };

    // Reopen the exact file from scratch in a fresh pool + store.
    let pool2 = SqliteDriver::file_pool(&db_path_str).expect("file pool 2");
    let driver2: Arc<dyn hkask_storage::database::driver::DatabaseDriver> =
        Arc::new(SqliteDriver::new_labeled(pool2, db_path_str.as_str()));
    let reopened = ExperimentationStore::with_driver(driver2).expect("store 2");

    let loaded_exp = reopened
        .experiment_by_id(&experiment_id)
        .expect("experiment survives reopen");
    assert_eq!(loaded_exp.status, ExperimentStatus::Resolved);
    assert_eq!(loaded_exp.max_runs, 18);

    let variants = reopened
        .variants_for_experiment(&experiment_id)
        .expect("variants survive reopen");
    assert_eq!(variants.len(), 3);
    let ancestry = reopened
        .variant_ancestry(&ablation_id)
        .expect("ancestry survives reopen");
    let ancestry_ids: Vec<&str> = ancestry.iter().map(|v| v.id.as_str()).collect();
    assert_eq!(
        ancestry_ids,
        vec![
            baseline_id.as_str(),
            challenger_id.as_str(),
            ablation_id.as_str()
        ]
    );

    let seal = reopened
        .seal_for_experiment(&experiment_id)
        .expect("seal query")
        .expect("seal survives reopen");
    assert_eq!(seal.id, seal_id);
    assert_eq!(seal.fingerprint, seal_fingerprint);
    assert_eq!(seal.baseline_fitness_ids.len(), 1);

    let fitness = reopened
        .fitness_for_experiment(&experiment_id)
        .expect("fitness survives reopen");
    assert_eq!(fitness.len(), 2);
    assert_eq!(
        fitness[0].declared_assumptions,
        vec!["fixed local eval harness".to_string()]
    );
    assert_eq!(
        fitness[1].declared_assumptions,
        vec!["same eval harness as baseline".to_string()]
    );

    let final_evals = reopened
        .final_evaluations_for_experiment(&experiment_id)
        .expect("final evals survive reopen");
    assert_eq!(final_evals.len(), 1);
    assert_eq!(final_evals[0].id, final_eval_id);
    assert_eq!(final_evals[0].run_count, 4);

    let selections = reopened
        .selections_for_experiment(&experiment_id)
        .expect("selection survives reopen");
    assert_eq!(selections.len(), 1);
    assert_eq!(selections[0].id, selection_id);
    assert_eq!(selections[0].verdict, ResolutionToken::Selected);
    assert_eq!(
        selections[0].selected_variant_id.as_deref(),
        Some(challenger_id.as_str())
    );
    assert_eq!(
        selections[0].algedonic_reference.as_deref(),
        Some("algedonic-card-42")
    );

    // Replay convergence still holds after reopen.
    let replayed = propose(&reopened, "skill", Some("reopen-key"));
    assert_eq!(replayed.id, experiment_id);
}

mod prop_tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::HashSet;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        /// Seal fingerprint determinism & sensitivity: identical contract
        /// declarations produce identical 64-hex SHA-256 fingerprints,
        /// while mutating `fitness_fn`, `eval_set`, or `noise_band`
        /// changes the fingerprint.
        #[test]
        fn seal_fingerprint_is_deterministic_and_sensitive_to_contract_fields(
            fitness_fn in "[a-z][a-z0-9 _-]{2,24}",
            eval_tag in "[a-z][a-z0-9_-]{1,16}",
            cost_band in 1u64..100,
            delta_band in 1u64..50,
        ) {
            let store = store();
            let make_and_seal = |f_fn: &str, e_tag: &str, band: u64| -> String {
                let genotype = vec![".agents/skills/self-improvement/SKILL.md".to_string()];
                let eval_set = serde_json::json!({ "task_set": e_tag });
                let noise_band = serde_json::json!({ "cost_band_pct": band });
                let rubrics = rubrics();
                let prediction = Prediction {
                    claim: "variant wins".to_string(),
                    confidence: 0.7,
                };
                let budget = serde_json::json!({ "max_runs": 10 });
                let exp = store
                    .propose_experiment(ExperimentProposal {
                        hypothesis: "test hypothesis",
                        layer: "skill",
                        genotype_refs: &genotype,
                        eval_set: &eval_set,
                        fitness_fn: f_fn,
                        noise_band: &noise_band,
                        rubrics: &rubrics,
                        prediction: &prediction,
                        budget: &budget,
                        max_runs: 10,
                        design_spec: None,
                        linked_goal_id: None,
                        continues_experiment_id: None,
                        expected_progress_interval_days: None,
                        block_reason: None,
                        experiment_key: None,
                    })
                    .expect("propose");
                let base = baseline_with_fitness(&store, &exp.id, 0.5);
                store
                    .seal_experiment(&exp.id, &base.id, Some(0.5), None)
                    .expect("seal")
                    .fingerprint
            };

            let fp1 = make_and_seal(&fitness_fn, &eval_tag, cost_band);
            let fp2 = make_and_seal(&fitness_fn, &eval_tag, cost_band);
            prop_assert_eq!(fp1.len(), 64);
            prop_assert_eq!(&fp1, &fp2);

            let fp_diff_fn = make_and_seal(&format!("{fitness_fn}_mut"), &eval_tag, cost_band);
            prop_assert_ne!(&fp1, &fp_diff_fn);

            let fp_diff_eval = make_and_seal(&fitness_fn, &format!("{eval_tag}_mut"), cost_band);
            prop_assert_ne!(&fp1, &fp_diff_eval);

            let fp_diff_band = make_and_seal(&fitness_fn, &eval_tag, cost_band + delta_band);
            prop_assert_ne!(&fp1, &fp_diff_band);
        }

        /// Budget conservation & run-ref disjointness across arbitrary
        /// post-seal sequences of fitness and final-evaluation records:
        /// 1. Stored total runs never exceed `max_runs`.
        /// 2. Any call that would exceed `max_runs` returns `BudgetExhausted`
        ///    and leaves stored run totals unchanged.
        /// 3. Every accepted `final_evaluation_record` uses run refs strictly
        ///    disjoint from all prior fitness and final-eval run refs, and
        ///    no subsequent `fitness_record` may reuse a final-eval run ref.
        #[test]
        fn budget_and_disjoint_run_refs_conserve_across_arbitrary_sequences(
            max_runs in 2u64..=16,
            ops in prop::collection::vec((any::<bool>(), 1u64..=5, 0u8..=7), 1..=12),
        ) {
            let store = store();
            let genotype = vec![".agents/skills/self-improvement/SKILL.md".to_string()];
            let eval_set = serde_json::json!({ "task_set": "fixed-5" });
            let noise_band = serde_json::json!({ "cost_band_pct": 10 });
            let rubrics = rubrics();
            let prediction = Prediction {
                claim: "variant wins".to_string(),
                confidence: 0.7,
            };
            let budget = serde_json::json!({ "max_runs": max_runs });
            let exp = store
                .propose_experiment(ExperimentProposal {
                    hypothesis: "budget and disjointness invariant",
                    layer: "skill",
                    genotype_refs: &genotype,
                    eval_set: &eval_set,
                    fitness_fn: "pass_rate",
                    noise_band: &noise_band,
                    rubrics: &rubrics,
                    prediction: &prediction,
                    budget: &budget,
                    max_runs,
                    design_spec: None,
                    linked_goal_id: None,
                    continues_experiment_id: None,
                    expected_progress_interval_days: None,
                    block_reason: None,
                    experiment_key: None,
                })
                .expect("propose");
            let baseline = store
                .register_variant(
                    &exp.id,
                    &serde_json::json!({"v": "base"}),
                    None,
                    VARIANT_ROLE_BASELINE,
                    None,
                )
                .expect("baseline");
            let challenger = store
                .register_variant(
                    &exp.id,
                    &serde_json::json!({"v": "chal"}),
                    Some(&baseline.id),
                    VARIANT_ROLE_CHALLENGER,
                    None,
                )
                .expect("challenger");
            store
                .record_fitness(
                    &exp.id,
                    &baseline.id,
                    &["ref-base".to_string()],
                    1,
                    &serde_json::json!({"pass_rate": 0.5}),
                    None,
                    &[],
                    FitnessKind::Admission,
                )
                .expect("baseline fitness");
            let seal = store
                .seal_experiment(&exp.id, &baseline.id, Some(0.5), None)
                .expect("seal");

            let mut used_runs: u64 = 1;
            let mut fitness_refs: HashSet<String> = HashSet::from(["ref-base".to_string()]);
            let mut final_refs: HashSet<String> = HashSet::new();

            for (is_final, run_count, ref_idx) in ops {
                let run_ref = format!("ref-{ref_idx}");
                let would_exceed = used_runs + run_count > max_runs;
                if is_final {
                    let overlaps = fitness_refs.contains(&run_ref) || final_refs.contains(&run_ref);
                    let res = store.record_final_evaluation(
                        &exp.id,
                        &challenger.id,
                        std::slice::from_ref(&run_ref),
                        run_count,
                        &serde_json::json!({"pass_rate": 0.8}),
                    );
                    if overlaps {
                        prop_assert!(
                            matches!(res, Err(ExperimentationError::RunRefsNotDisjoint(_))),
                            "expected RunRefsNotDisjoint, got {res:?}"
                        );
                    } else if would_exceed {
                        prop_assert!(
                            matches!(res, Err(ExperimentationError::BudgetExhausted(..))),
                            "expected BudgetExhausted, got {res:?}"
                        );
                    } else {
                        prop_assert!(res.is_ok(), "unexpected error: {res:?}");
                        used_runs += run_count;
                        final_refs.insert(run_ref);
                    }
                } else {
                    let overlaps_final = final_refs.contains(&run_ref);
                    let res = store.record_fitness(
                        &exp.id,
                        &challenger.id,
                        std::slice::from_ref(&run_ref),
                        run_count,
                        &serde_json::json!({"pass_rate": 0.7}),
                        Some(&seal.id),
                        &[],
                        FitnessKind::Admission,
                    );
                    if overlaps_final {
                        prop_assert!(
                            matches!(res, Err(ExperimentationError::RunRefsNotDisjoint(_))),
                            "expected RunRefsNotDisjoint, got {res:?}"
                        );
                    } else if would_exceed {
                        prop_assert!(
                            matches!(res, Err(ExperimentationError::BudgetExhausted(..))),
                            "expected BudgetExhausted, got {res:?}"
                        );
                    } else {
                        prop_assert!(res.is_ok(), "unexpected error: {res:?}");
                        used_runs += run_count;
                        fitness_refs.insert(run_ref);
                    }
                }
            }

            let stored_fitness_runs: u64 = store
                .fitness_for_experiment(&exp.id)
                .expect("load fitness")
                .iter()
                .map(|r| r.run_count)
                .sum();
            let stored_final_runs: u64 = store
                .final_evaluations_for_experiment(&exp.id)
                .expect("load final evals")
                .iter()
                .map(|r| r.run_count)
                .sum();
            prop_assert_eq!(stored_fitness_runs + stored_final_runs, used_runs);
            prop_assert!(used_runs <= max_runs);
            prop_assert!(fitness_refs.is_disjoint(&final_refs));
        }
    }
}

#[test]
fn reliability_readback_uses_typed_registry_fields() {
    let store = store();
    let experiment = propose(&store, "skill", None);
    let assessment = store
        .reliability_for_experiment(&experiment.id)
        .expect("reliability readback");

    // No seal yet: binary headroom is unknown, and the layer has no
    // prior experiments. The test fixture's rubrics carry no
    // disqualifier, so that flag is present too.
    assert!(
        assessment
            .flags
            .contains(&crate::reliability::ReliabilityFlag::SparseHistory)
    );
    assert!(
        assessment
            .flags
            .contains(&crate::reliability::ReliabilityFlag::MissingDisqualifier)
    );
    assert!(
        !assessment
            .flags
            .contains(&crate::reliability::ReliabilityFlag::NoHeadroomRisk)
    );
    assert!(
        assessment
            .rationale
            .iter()
            .any(|line| line.contains("design-family seal"))
    );
}

fn resolve_rejected(store: &ExperimentationStore, layer: &str, reason: &str) -> ExperimentRecord {
    let experiment = propose(store, layer, None);
    store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Rejected,
            None,
            &[reason.to_string()],
            None,
            &[],
        )
        .expect("reject");
    experiment
}

#[test]
fn reliability_features_normalize_selection_fossils() {
    let store = store();
    resolve_rejected(&store, "skill", "no-headroom (§5 Q6): baseline saturated");
    resolve_rejected(
        &store,
        "skill",
        "NO HEADROOM — the predeclared eval set does not discriminate",
    );
    resolve_rejected(&store, "skill", "No_Headroom: baseline at ceiling");
    resolve_rejected(
        &store,
        "skill",
        "drift-twin instrument: measurement-void for calibration purposes",
    );
    resolve_rejected(&store, "skill", "MEASUREMENT VOID — instrument unusable");
    resolve_rejected(&store, "skill", "tie within the declared 30pp noise band");
    let typed_void = propose(&store, "skill", None);
    store
        .record_selection_with_outcomes(
            &typed_void.id,
            ResolutionToken::Scientific(ScientificOutcome::MeasurementVoid),
            None,
            &[],
            None,
            &[],
        )
        .expect("typed measurement void");

    let probe = propose(&store, "skill", None);
    let features = store
        .read_model(&probe.id)
        .expect("read model")
        .reliability_features();
    assert_eq!(features.prior_experiments, 7);
    assert_eq!(
        features.prior_no_headroom, 3,
        "literal, upper-case/space, and underscore no-headroom fossils all count"
    );
    assert_eq!(
        features.prior_measurement_voids, 3,
        "two worded and one typed measurement-void fossil all count"
    );
}

fn propose_eval_set(
    store: &ExperimentationStore,
    eval_set: &serde_json::Value,
) -> Result<ExperimentRecord, ExperimentationError> {
    store.propose_experiment(ExperimentProposal {
        hypothesis: "eval-set declaration probe",
        layer: "skill",
        genotype_refs: &[".agents/skills/self-improvement/SKILL.md".to_string()],
        eval_set,
        fitness_fn: "evaluator pass rate",
        noise_band: &serde_json::json!({"cost_band_pct": 10}),
        rubrics: &rubrics(),
        prediction: &Prediction {
            claim: "c".to_string(),
            confidence: 0.7,
        },
        budget: &serde_json::json!({"max_runs": 18}),
        max_runs: 18,
        linked_goal_id: None,
        continues_experiment_id: None,
        expected_progress_interval_days: None,
        block_reason: None,
        experiment_key: None,
        design_spec: None,
    })
}

#[test]
fn eval_set_columns_are_added_to_a_legacy_schema() {
    let driver = SqliteDriver::in_memory_driver();
    driver
        .execute_batch(
            "CREATE TABLE experiments (\
                 id TEXT PRIMARY KEY, \
                 experiment_key TEXT UNIQUE, \
                 hypothesis TEXT NOT NULL, \
                 layer TEXT NOT NULL, \
                 genotype_refs TEXT NOT NULL, \
                 eval_set TEXT NOT NULL, \
                 fitness_fn TEXT NOT NULL, \
                 noise_band TEXT NOT NULL, \
                 prediction TEXT NOT NULL, \
                 budget TEXT NOT NULL, \
                 max_runs INTEGER NOT NULL, \
                 linked_goal_id TEXT, \
                 rubrics TEXT NOT NULL, \
                 design_spec TEXT, \
                 status TEXT NOT NULL, \
                 created_at TEXT NOT NULL \
             );",
        )
        .expect("legacy schema");
    let store = ExperimentationStore::with_driver(driver).expect("guarded migration");
    store
        .driver
        .execute(
            "INSERT INTO experiments \
             (id, hypothesis, layer, genotype_refs, eval_set, fitness_fn, noise_band, \
              prediction, budget, max_runs, rubrics, status, created_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            &[
                DbValue::Text("exp_legacy".to_string()),
                DbValue::Text("legacy declaration".to_string()),
                DbValue::Text("skill".to_string()),
                DbValue::Text("[]".to_string()),
                DbValue::Text("{}".to_string()),
                DbValue::Text("pass rate".to_string()),
                DbValue::Text("{}".to_string()),
                DbValue::Text("{\"claim\":\"c\",\"confidence\":0.5}".to_string()),
                DbValue::Text("{}".to_string()),
                DbValue::Integer(1),
                DbValue::Text("[]".to_string()),
                DbValue::Text(ExperimentStatus::Proposed.as_str().to_string()),
                DbValue::Text("2026-01-01T00:00:00Z".to_string()),
            ],
        )
        .expect("legacy row");
    let record = store.experiment_by_id("exp_legacy").expect("read legacy");
    assert_eq!(record.eval_set_size, None);
    assert_eq!(record.eval_set_unit, None);
}

#[test]
fn eval_set_size_is_verified_from_the_canonical_items_and_defaults_to_unknown() {
    let store = store();
    // Size omitted: the registry computes it from the canonical items.
    let computed = propose_eval_set(
        &store,
        &serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [{"id": "a"}, {"id": "b"}, {"id": "c"}]
        }),
    )
    .expect("computed");
    assert_eq!(computed.eval_set_size, Some(3));
    assert_eq!(computed.eval_set_unit.as_deref(), Some("task"));

    // Size present: verified against the items and round-tripped.
    let verified = propose_eval_set(
        &store,
        &serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [{"id": "a"}, {"id": "b"}],
            "eval_set_size": 2
        }),
    )
    .expect("verified");
    let reread = store.experiment_by_id(&verified.id).expect("reread");
    assert_eq!(reread.eval_set_size, Some(2));
    assert_eq!(reread.eval_set_unit.as_deref(), Some("task"));

    // No reserved keys: unknown, never inferred.
    let unknown =
        propose_eval_set(&store, &serde_json::json!({"task_set": "fixed-5"})).expect("unknown");
    assert_eq!(unknown.eval_set_size, None);
    assert_eq!(unknown.eval_set_unit, None);
}

#[test]
fn eval_set_size_validation_refuses_bad_declarations() {
    let store = store();
    for eval_set in [
        // Declared size outside the canonical shape is never stored.
        serde_json::json!({"eval_set_size": 12, "eval_set_unit": "task"}),
        serde_json::json!({"eval_set_unit": "task"}),
        serde_json::json!({"eval_set_items": [1, 2]}),
        serde_json::json!({
            "eval_set_schema": "eval-set-v2",
            "eval_set_unit": "task",
            "eval_set_items": [1]
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_items": [1]
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "widgets",
            "eval_set_items": [1]
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": "two"
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": []
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 3
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 0
        }),
    ] {
        let error = propose_eval_set(&store, &eval_set).expect_err("refused");
        assert!(
            matches!(error, ExperimentationError::EvalSetSizeInvalid(_)),
            "{eval_set}"
        );
    }
}

#[test]
fn eval_set_size_changes_the_seal_fingerprint() {
    let store = store();
    let seal_baseline = |experiment: &ExperimentRecord| -> SealRecord {
        let baseline = variant_role(
            &store,
            &experiment.id,
            "baseline",
            None,
            None,
            VARIANT_ROLE_BASELINE,
        );
        store
            .record_fitness(
                &experiment.id,
                &baseline.id,
                &["r".to_string()],
                1,
                &serde_json::json!({"pass_rate": 0.5}),
                None,
                &[],
                FitnessKind::Admission,
            )
            .expect("baseline fitness");
        store
            .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
            .expect("seal")
    };
    let small = propose_eval_set(
        &store,
        &serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2, 3, 4, 5]
        }),
    )
    .expect("small");
    let large = propose_eval_set(
        &store,
        &serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10]
        }),
    )
    .expect("large");
    assert_ne!(
        seal_baseline(&small).fingerprint,
        seal_baseline(&large).fingerprint,
        "the declared size lives in eval_set, so the seal fingerprint covers it"
    );
}

#[test]
fn reliability_features_carry_verified_eval_set_size() {
    let store = store();
    let declared = propose_eval_set(
        &store,
        &serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
        }),
    )
    .expect("declared");
    assert_eq!(
        store
            .read_model(&declared.id)
            .expect("read model")
            .reliability_features()
            .eval_set_size,
        Some(12)
    );

    let unknown =
        propose_eval_set(&store, &serde_json::json!({"task_set": "fixed-5"})).expect("unknown");
    assert_eq!(
        store
            .read_model(&unknown.id)
            .expect("read model")
            .reliability_features()
            .eval_set_size,
        None
    );
}

#[test]
fn dispatch_reservation_replays_and_spends_budget_once() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 2);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let reservation = DispatchReservation {
        experiment_id: &experiment.id,
        variant_id: &baseline.id,
        step_id: "step-1",
        request_digest: "digest-a",
        destination: "ipc:///tmp/test.sock",
        requested_model: "OpenRouter/test",
        mode: "scripted",
        run_count: 1,
    };

    let first = store.reserve_dispatch(reservation).expect("reserve");
    let receipt = match first {
        DispatchReservationOutcome::Reserved(receipt) => receipt,
        DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
    };
    assert_eq!(receipt.status, "reserved");
    assert_eq!(store.used_run_count(&experiment.id).expect("used"), 1);

    // Replaying the same step returns the existing receipt and spends nothing.
    let replay = store.reserve_dispatch(reservation).expect("replay");
    assert!(matches!(replay, DispatchReservationOutcome::Existing(_)));
    assert_eq!(store.used_run_count(&experiment.id).expect("used"), 1);

    // A second step that would exceed max_runs is refused.
    let over = store.reserve_dispatch(DispatchReservation {
        step_id: "step-2",
        run_count: 2,
        ..reservation
    });
    assert!(matches!(
        over,
        Err(ExperimentationError::BudgetExhausted(..))
    ));

    // Pre-seal, a challenger may not dispatch.
    let challenger = variant(&store, &experiment.id, "challenger", None, None);
    let refused = store.reserve_dispatch(DispatchReservation {
        variant_id: &challenger.id,
        step_id: "challenger-step",
        ..reservation
    });
    assert!(matches!(
        refused,
        Err(ExperimentationError::DispatchRequiresBaseline(_))
    ));

    let done = store
        .complete_dispatch(
            &receipt.id,
            "success",
            Some("scripted"),
            Some("A"),
            None,
            None,
        )
        .expect("complete");
    assert_eq!(done.status, "success");
    assert_eq!(done.result_text.as_deref(), Some("A"));
    let read = store
        .dispatch_receipt_by_step(&experiment.id, &baseline.id, "step-1")
        .expect("read")
        .expect("receipt present");
    assert_eq!(read.id, receipt.id);
}

#[test]
fn dispatch_receipts_count_toward_the_fitness_budget() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 2);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "step-1",
            request_digest: "digest-a",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 2,
        })
        .expect("reserve the whole budget");

    let error = store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect_err("a dispatch reservation spends the same budget");
    assert!(
        matches!(error, ExperimentationError::BudgetExhausted(..)),
        "{error:?}"
    );
}

#[test]
fn review_budget_matches_enforcement_after_dispatch() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 10);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "budget-step",
            request_digest: "digest-budget",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 2,
        })
        .expect("reserve dispatch");
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            3,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    assert_eq!(store.used_run_count(&experiment.id).expect("used"), 5);
    let model = store.read_model(&experiment.id).expect("read model");
    assert_eq!(model.budget.recorded_runs, 5);
    assert_eq!(model.budget.fitness_final_runs, 3);
    assert_eq!(model.budget.dispatch_runs, 2);
    assert_eq!(model.budget.remaining_runs, 5);
}

#[test]
fn health_snapshot_counts_dispatch_runs_toward_the_ceiling() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 10);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "health-step",
            request_digest: "digest-health",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 4,
        })
        .expect("reserve dispatch");
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            2,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    let snapshot = store.health_snapshot().expect("health snapshot");
    let row = snapshot
        .experiments
        .iter()
        .find(|row| row.id == experiment.id)
        .expect("experiment health row");
    assert_eq!(row.recorded_runs, 6);
}

#[test]
fn dispatch_usage_round_trips_and_preserves_unreported() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 10);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    let reserved = store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "usage-step",
            request_digest: "digest-usage",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "live",
            run_count: 1,
        })
        .expect("reserve usage step");
    let receipt = match reserved {
        DispatchReservationOutcome::Reserved(receipt) => receipt,
        DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
    };
    let done = store
        .complete_dispatch(
            &receipt.id,
            "success",
            Some("test-model"),
            Some("answer"),
            None,
            Some(DispatchTokenUsage {
                prompt_tokens: 11,
                completion_tokens: 7,
                total_tokens: 18,
            }),
        )
        .expect("complete with reported usage");
    assert_eq!(done.prompt_tokens, Some(11));
    assert_eq!(done.completion_tokens, Some(7));
    assert_eq!(done.total_tokens, Some(18));
    assert!(done.usage_reported);

    let read = store
        .dispatch_receipt_by_step(&experiment.id, &baseline.id, "usage-step")
        .expect("read")
        .expect("receipt present");
    assert_eq!(read.prompt_tokens, Some(11));
    assert_eq!(read.completion_tokens, Some(7));
    assert_eq!(read.total_tokens, Some(18));
    assert!(read.usage_reported);
    let json = serde_json::to_value(&read).expect("receipt json");
    for key in [
        "prompt_tokens",
        "completion_tokens",
        "total_tokens",
        "usage_reported",
    ] {
        assert!(json.get(key).is_some(), "receipt JSON lacks {key}");
    }

    let reserved = store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &experiment.id,
            variant_id: &baseline.id,
            step_id: "unreported-step",
            request_digest: "digest-unreported",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 1,
        })
        .expect("reserve unreported step");
    let receipt = match reserved {
        DispatchReservationOutcome::Reserved(receipt) => receipt,
        DispatchReservationOutcome::Existing(_) => panic!("first reservation must be new"),
    };
    let done = store
        .complete_dispatch(
            &receipt.id,
            "success",
            Some("scripted"),
            Some("answer"),
            None,
            None,
        )
        .expect("complete without usage");
    assert_eq!(done.prompt_tokens, None);
    assert_eq!(done.completion_tokens, None);
    assert_eq!(done.total_tokens, None);
    assert!(!done.usage_reported);
}

#[test]
fn dispatch_usage_migration_preserves_unreported_legacy_rows() {
    let driver = SqliteDriver::in_memory_driver();
    driver
        .execute(
            "CREATE TABLE dispatch_receipts ( \
                 id TEXT PRIMARY KEY, \
                 experiment_id TEXT NOT NULL, \
                 variant_id TEXT NOT NULL, \
                 step_id TEXT NOT NULL, \
                 request_digest TEXT NOT NULL, \
                 destination TEXT NOT NULL, \
                 requested_model TEXT NOT NULL, \
                 mode TEXT NOT NULL, \
                 status TEXT NOT NULL, \
                 reported_model TEXT, \
                 result_text TEXT, \
                 error TEXT, \
                 run_count INTEGER NOT NULL, \
                 created_at TEXT NOT NULL, \
                 UNIQUE (experiment_id, variant_id, step_id) \
             )",
            &[],
        )
        .expect("legacy dispatch schema");
    driver
        .execute(
            "INSERT INTO dispatch_receipts \
             (id, experiment_id, variant_id, step_id, request_digest, destination, \
              requested_model, mode, status, reported_model, result_text, error, \
              run_count, created_at) \
             VALUES ('legacy', 'exp', 'var', 'step', 'digest', 'ipc:///tmp/test.sock', \
                     'OpenRouter/test', 'live', 'success', 'model', 'answer', NULL, \
                     3, '2026-12-16T00:00:00+00:00')",
            &[],
        )
        .expect("legacy receipt");
    let store = ExperimentationStore::with_driver(driver).expect("migrated store");
    let receipt = store
        .dispatch_receipt_by_id("legacy")
        .expect("read legacy")
        .expect("legacy receipt present");
    assert_eq!(receipt.run_count, 3);
    assert_eq!(receipt.prompt_tokens, None);
    assert_eq!(receipt.completion_tokens, None);
    assert_eq!(receipt.total_tokens, None);
    assert!(!receipt.usage_reported);
}

#[test]
fn seal_after_resolution_is_refused() {
    let store = store();
    let experiment = propose_with(&store, "skill", None, None, 10);
    let baseline = variant_role(
        &store,
        &experiment.id,
        "baseline",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );
    store
        .record_fitness(
            &experiment.id,
            &baseline.id,
            &["baseline report".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect("seal");
    store
        .record_selection_with_outcomes(
            &experiment.id,
            ResolutionToken::Selected,
            Some(&baseline.id),
            &[],
            Some("algedonic test"),
            &[],
        )
        .expect("resolve");

    let error = store
        .seal_experiment(&experiment.id, &baseline.id, Some(0.5), None)
        .expect_err("a resolved experiment cannot be sealed again");
    assert!(
        matches!(error, ExperimentationError::ExperimentResolved(_)),
        "{error:?}"
    );
}

#[test]
fn preview_dispatch_admission_matches_reserve_dispatch_rules() {
    let store = store();
    let exp = propose_with(&store, "skill", None, None, 2);
    let other_exp = propose_with(&store, "skill", None, None, 2);
    let baseline = variant_role(&store, &exp.id, "base", None, None, VARIANT_ROLE_BASELINE);
    let challenger = variant_role(&store, &exp.id, "chal", None, None, "challenger");
    let other_variant = variant_role(
        &store,
        &other_exp.id,
        "other",
        None,
        None,
        VARIANT_ROLE_BASELINE,
    );

    // Cross-experiment variant is rejected just like reserve_dispatch.
    let mismatch = store
        .preview_dispatch_admission(&exp, &other_variant, None, "dig-1", 1)
        .expect_err("cross-experiment variant must be refused");
    assert!(matches!(
        mismatch,
        ExperimentationError::VariantNotInExperiment(..)
    ));

    // Pre-seal: baseline allowed, challenger refused, u64::MAX overflow refused.
    let base_ok = store
        .preview_dispatch_admission(&exp, &baseline, None, "dig-1", 1)
        .expect("baseline preview");
    assert!(base_ok.dispatch_allowed);
    assert_eq!(base_ok.used_runs, 0);
    assert_eq!(base_ok.remaining_runs, 2);

    let chal_pre_seal = store
        .preview_dispatch_admission(&exp, &challenger, None, "dig-1", 1)
        .expect("challenger pre-seal preview");
    assert!(!chal_pre_seal.dispatch_allowed);

    let overflow = store
        .preview_dispatch_admission(&exp, &baseline, None, "dig-1", u64::MAX)
        .expect("overflow preview");
    assert!(!overflow.dispatch_allowed);

    // Spend 1 run on baseline fitness and seal.
    store
        .record_fitness(
            &exp.id,
            &baseline.id,
            &["base-run".to_string()],
            1,
            &serde_json::json!({"pass_rate": 0.5}),
            None,
            &[],
            FitnessKind::Admission,
        )
        .expect("baseline fitness");
    store
        .seal_experiment(&exp.id, &baseline.id, Some(0.5), None)
        .expect("seal");

    // Post-seal: challenger allowed within remaining budget (1), refused above it (2).
    let chal_ok = store
        .preview_dispatch_admission(&exp, &challenger, None, "dig-c1", 1)
        .expect("challenger post-seal preview");
    assert!(chal_ok.dispatch_allowed);
    assert_eq!(chal_ok.used_runs, 1);
    assert_eq!(chal_ok.remaining_runs, 1);

    let chal_over = store
        .preview_dispatch_admission(&exp, &challenger, None, "dig-c1", 2)
        .expect("challenger over-budget preview");
    assert!(!chal_over.dispatch_allowed);

    // Reserve the final run so budget is exhausted (2/2).
    let reserved = match store
        .reserve_dispatch(DispatchReservation {
            experiment_id: &exp.id,
            variant_id: &challenger.id,
            step_id: "step-1",
            request_digest: "dig-c1",
            destination: "ipc:///tmp/test.sock",
            requested_model: "OpenRouter/test",
            mode: "scripted",
            run_count: 1,
        })
        .expect("reserve final run")
    {
        DispatchReservationOutcome::Reserved(receipt) => receipt,
        DispatchReservationOutcome::Existing(_) => panic!("expected fresh reservation"),
    };

    // At ceiling: matching-digest replay is allowed; conflicting-digest replay is refused.
    let replay_match = store
        .preview_dispatch_admission(&exp, &challenger, Some(&reserved), "dig-c1", 1)
        .expect("matching replay preview");
    assert!(replay_match.dispatch_allowed);
    assert_eq!(replay_match.remaining_runs, 0);

    let replay_conflict = store
        .preview_dispatch_admission(&exp, &challenger, Some(&reserved), "dig-different", 1)
        .expect("conflicting replay preview");
    assert!(!replay_conflict.dispatch_allowed);

    // Resolved experiment refuses even matching-digest replay.
    let (_, resolved_exp) = store
        .record_selection_with_outcomes(
            &exp.id,
            ResolutionToken::Selected,
            Some(&baseline.id),
            &[],
            Some("algedonic-ref"),
            &[],
        )
        .expect("resolve");
    let resolved_preview = store
        .preview_dispatch_admission(&resolved_exp, &challenger, Some(&reserved), "dig-c1", 1)
        .expect("resolved preview");
    assert!(!resolved_preview.dispatch_allowed);
}
