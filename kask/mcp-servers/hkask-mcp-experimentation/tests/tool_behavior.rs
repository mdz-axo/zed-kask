// test-pattern: mcp-contract-case
// Reference: kask/docs/reference/test-harness-framework.md#pattern-register

//! Tool-behavior contract tests — every tool invoked through its public
//! `Parameters<T>` seam (the registry README's testing standard; the CI gate
//! is `kask/scripts/check-mcp-tool-tests.sh`).
//!
//! The server is constructed directly over an in-memory SQLCipher driver, so
//! these tests exercise the real tool surface end-to-end: request shapes,
//! validation, per-variant error classification, and the full protocol
//! lifecycle — the in-process rehearsal of the §P8.5 run-one-through.

use hkask_experimentation::store::ExperimentationStore;
use hkask_experimentation::types::{
    ExperimentStatus, Prediction, RUBRIC_KIND_IMPLEMENTATION, RUBRIC_KIND_METRIC, Rubric,
    RubricVerification,
};
use hkask_mcp_experimentation::server::{
    DispatchMessage, DispatchReceiptReadRequest, ExperimentDispatchRequest,
    ExperimentProposeRequest, ExperimentSealRequest, ExperimentationServer,
    FinalEvaluationRecordRequest, FitnessRecordRequest, LineageReadRequest, PopulationQueryRequest,
    SelectionRecordRequest, VariantRegisterRequest,
};
use hkask_mcp_test_support::{contract_tests, invoke_tool};
use hkask_storage::database::sqlite::SqliteDriver;
use hkask_types::AnyJsonValue;
use hkask_types::WebID;
use rmcp::handler::server::wrapper::Parameters;
use std::sync::Arc;

fn make_server() -> ExperimentationServer {
    let store = ExperimentationStore::with_driver(SqliteDriver::in_memory_driver())
        .expect("in-memory experimentation store");
    ExperimentationServer::new(
        WebID::new(),
        Arc::new(store),
        hkask_experimentation::reliability::ReliabilitySettings::default(),
    )
}

fn proposal(layer: &str) -> ExperimentProposeRequest {
    ExperimentProposeRequest {
        hypothesis: "Variant B beats the baseline on the fixed task set".to_string(),
        layer: layer.to_string(),
        genotype_refs: vec![".agents/skills/self-improvement/SKILL.md".to_string()],
        eval_set: AnyJsonValue(serde_json::json!({"task_set": "fixed-5"})),
        fitness_fn: "evaluator pass rate on the fixed set".to_string(),
        noise_band: AnyJsonValue(serde_json::json!({"cost_band_pct": 10})),
        rubrics: vec![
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
        ],
        prediction: Prediction {
            claim: "variant B wins".to_string(),
            confidence: 0.7,
        },
        budget: AnyJsonValue(serde_json::json!({"energy_budget": "one eval run", "max_runs": 18})),
        design_spec: None,
        linked_goal_id: None,
        continues_experiment_id: None,
        expected_progress_interval_days: None,
        block_reason: None,
        experiment_key: None,
    }
}

#[tokio::test]
async fn population_query_surfaces_blocked_queue_depth_and_expected_interval() {
    let server = make_server();
    let mut req = proposal("skill");
    req.expected_progress_interval_days = Some(30);
    req.block_reason = Some(hkask_experimentation::types::ExperimentBlockReason::ResourceBudget);
    let proposed = invoke_tool!(server, experiment_propose, req);
    let exp_id = proposed["experiment"]["id"].as_str().expect("id");
    assert_eq!(
        proposed["experiment"]["expected_progress_interval_days"],
        30
    );
    assert_eq!(proposed["experiment"]["block_reason"], "resource_budget");

    // Register a variant so the experiment enters Running and counts toward
    // the blocked running queue depth.
    register_variant(&server, exp_id, "baseline", None).await;

    let pop = invoke_tool!(
        server,
        population_query,
        PopulationQueryRequest {
            layer: None,
            status: None,
            created_since: None,
            limit: None,
        }
    );
    assert_eq!(pop["blocked_queue_depth"]["resource_budget"], 1);
    assert_eq!(pop["experiments"][0]["expected_progress_interval_days"], 30);
    assert_eq!(pop["experiments"][0]["block_reason"], "resource_budget");
}

async fn propose(server: &ExperimentationServer, layer: &str) -> serde_json::Value {
    invoke_tool!(server, experiment_propose, proposal(layer))
}

async fn register_variant(
    server: &ExperimentationServer,
    experiment_id: &str,
    name: &str,
    parent: Option<&str>,
) -> serde_json::Value {
    register_variant_with_role(server, experiment_id, name, parent, None).await
}

/// Register a variant with an explicit role (P4) — the default helper
/// above registers challengers, matching the server's default.
async fn register_variant_with_role(
    server: &ExperimentationServer,
    experiment_id: &str,
    name: &str,
    parent: Option<&str>,
    role: Option<&str>,
) -> serde_json::Value {
    invoke_tool!(
        server,
        variant_register,
        VariantRegisterRequest {
            experiment_id: experiment_id.to_string(),
            genotype_config: AnyJsonValue(serde_json::json!({"name": name})),
            parent_variant_id: parent.map(str::to_string),
            role: role.map(str::to_string),
            variant_key: None,
        }
    )
}

/// Propose an experiment and register its first variant — the preamble the
/// fitness-record and selection tests need. Returns (experiment_id, variant_id).
async fn propose_with_variant(
    server: &ExperimentationServer,
    layer: &str,
    variant_name: &str,
) -> (String, String) {
    let proposed = propose(server, layer).await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let variant = register_variant(server, &experiment_id, variant_name, None).await;
    let variant_id = variant["variant"]["id"].as_str().expect("id").to_string();
    (experiment_id, variant_id)
}

/// The full §P8.3 protocol through the tool seam: Declare → Vary → Test →
/// The central `execute_tool` hook stamps the ontology axes; handlers must
/// not need to remember to do it themselves.
#[tokio::test]
async fn tool_responses_carry_the_central_dual_axis_annotation() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let ontology = &proposed["ontology"];
    assert!(ontology["pko_procedure"].is_string());
    assert!(ontology["dc_type"].is_string());
}

/// Select → Retain, then lineage and population read back the whole record.
#[tokio::test]
async fn full_protocol_runs_through_the_tool_seam() {
    let server = make_server();

    // Declare — the pre-registered prediction round-trips.
    let proposed = propose(&server, "skill").await;
    assert_eq!(proposed["status"], "proposed");
    assert_eq!(proposed["experiment"]["status"], "proposed");
    assert_eq!(proposed["experiment"]["prediction"]["confidence"], 0.7);
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("experiment id")
        .to_string();

    // Vary — a baseline, then a challenger with lineage.
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    assert_eq!(baseline["status"], "registered");
    let baseline_id = baseline["variant"]["id"].as_str().expect("id").to_string();
    let challenger =
        register_variant(&server, &experiment_id, "challenger", Some(&baseline_id)).await;
    let challenger_id = challenger["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    // Test — the baseline measures, the seal freezes the contract (P2),
    // then the challenger's recorded report refs cite the seal.
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["baseline harness report".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.6})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("baseline fitness_record succeeds");
    let sealed = invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: baseline_id.clone(),
            baseline_pass_rate: Some(0.6),
            scientific_headroom: None,
        }
    );
    assert_eq!(sealed["status"], "sealed");
    let seal_id = sealed["seal"]["id"].as_str().expect("seal id").to_string();
    assert_eq!(
        sealed["seal"]["fingerprint"]
            .as_str()
            .expect("fingerprint")
            .len(),
        64
    );

    let fitness = invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["eval_harness run 42".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.8, "total_tokens": 1200})),
            seal_id: Some(seal_id.clone()),
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );
    assert_eq!(fitness["fitness"]["variant_id"], challenger_id.as_str());
    assert_eq!(fitness["fitness"]["run_count"], 3);
    assert_eq!(fitness["fitness"]["seal_id"], seal_id.as_str());
    assert_eq!(fitness["fitness"]["runs"][0], "eval_harness run 42");

    // Select — the fossil resolves the experiment.
    let selection = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: experiment_id.clone(),
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: Some(challenger_id.clone()),
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic 2026-09-30#1".to_string()),
            rubric_outcomes: Vec::new(),
        }
    );
    assert_eq!(selection["status"], "resolved");
    assert_eq!(selection["selection"]["verdict"], "selected");
    assert_eq!(selection["experiment"]["status"], "resolved");

    // Retain — lineage and population read the full record back.
    let lineage = invoke_tool!(
        server,
        lineage_read,
        LineageReadRequest {
            artifact_ref: experiment_id.clone(),
        }
    );
    assert_eq!(lineage["kind"], "experiment");
    assert_eq!(lineage["variants"].as_array().expect("variants").len(), 2);
    assert_eq!(lineage["selections"][0]["verdict"], "selected");

    let population = invoke_tool!(
        server,
        population_query,
        PopulationQueryRequest {
            layer: Some("skill".to_string()),
            status: Some(ExperimentStatus::Resolved),
            created_since: None,
            limit: None,
        }
    );
    assert_eq!(population["count"], 1);
}

/// P1: the declaration requires a valid typed rubric bundle — the
/// machine-checkable eval contract. Empty bundles and bundles missing a
/// required kind are typed invalid_argument refusals; a valid bundle
/// round-trips on the experiment record.
#[tokio::test]
async fn declarations_require_a_valid_rubric_bundle() {
    let server = make_server();

    let mut request = proposal("skill");
    request.rubrics = Vec::new();
    let error = server
        .experiment_propose(Parameters(request))
        .await
        .expect_err("empty rubric bundle refused");
    assert!(error.to_string().contains("rubric"), "{error}");

    let mut request = proposal("skill");
    request.rubrics.truncate(1); // only the metric rubric remains
    let error = server
        .experiment_propose(Parameters(request))
        .await
        .expect_err("missing implementation rubric refused");
    assert!(
        error
            .to_string()
            .contains("implementation or grounded_report"),
        "{error}"
    );

    let proposed = propose(&server, "skill").await;
    assert_eq!(
        proposed["experiment"]["rubrics"][0]["id"],
        "pass_rate_threshold"
    );
    assert_eq!(
        proposed["experiment"]["rubrics"][1]["verification"]["type"],
        "contains"
    );
}

/// P4: variant roles are enforced through the tool seam — exactly one
/// baseline per experiment; an ablation names its parent; unknown roles
/// are refused; the default role is challenger.
#[tokio::test]
async fn variant_roles_are_enforced_through_the_tool_seam() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    let baseline = invoke_tool!(
        server,
        variant_register,
        VariantRegisterRequest {
            experiment_id: experiment_id.clone(),
            genotype_config: AnyJsonValue(serde_json::json!({"name": "baseline"})),
            parent_variant_id: None,
            role: Some("baseline".to_string()),
            variant_key: None,
        }
    );
    assert_eq!(baseline["variant"]["role"], "baseline");

    // A second baseline is a typed refusal naming the existing one.
    let error = server
        .variant_register(Parameters(VariantRegisterRequest {
            experiment_id: experiment_id.clone(),
            genotype_config: AnyJsonValue(serde_json::json!({"name": "second baseline"})),
            parent_variant_id: None,
            role: Some("baseline".to_string()),
            variant_key: None,
        }))
        .await
        .expect_err("second baseline refused");
    assert!(
        error.to_string().contains("exactly one baseline"),
        "{error}"
    );

    // An ablation without a parent is refused.
    let error = server
        .variant_register(Parameters(VariantRegisterRequest {
            experiment_id: experiment_id.clone(),
            genotype_config: AnyJsonValue(serde_json::json!({"name": "orphan"})),
            parent_variant_id: None,
            role: Some("ablation".to_string()),
            variant_key: None,
        }))
        .await
        .expect_err("unparented ablation refused");
    assert!(error.to_string().contains("parent_variant_id"), "{error}");

    // Unknown roles are refused with the valid values.
    let error = server
        .variant_register(Parameters(VariantRegisterRequest {
            experiment_id: experiment_id.clone(),
            genotype_config: AnyJsonValue(serde_json::json!({"name": "vibe"})),
            parent_variant_id: None,
            role: Some("vibe".to_string()),
            variant_key: None,
        }))
        .await
        .expect_err("unknown role refused");
    assert!(
        error.to_string().contains("baseline, challenger, ablation"),
        "{error}"
    );

    // The default role is challenger.
    let challenger = register_variant(&server, &experiment_id, "challenger", None).await;
    assert_eq!(challenger["variant"]["role"], "challenger");
}

/// P2: the seal through the tool seam — the baseline measures, the seal
/// freezes the contract (fingerprint + headroom attestation), post-seal
/// challenger fitness must cite the seal, and a saturated baseline is
/// the no-headroom void condition.
#[tokio::test]
async fn experiment_seal_freezes_the_contract_through_the_tool_seam() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    // Baseline with role + measured fitness.
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let baseline_id = baseline["variant"]["id"].as_str().expect("id").to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["baseline harness report".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.6})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("baseline fitness");

    // Seal.
    let sealed = invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: baseline_id.clone(),
            baseline_pass_rate: Some(0.6),
            scientific_headroom: None,
        }
    );
    assert_eq!(sealed["status"], "sealed");
    assert_eq!(sealed["seal"]["baseline_pass_rate"], 0.6);
    let seal_id = sealed["seal"]["id"].as_str().expect("seal id").to_string();

    // Post-seal challenger fitness cites the seal; without the citation,
    // a typed refusal.
    let challenger = register_variant(&server, &experiment_id, "challenger", None).await;
    let challenger_id = challenger["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let error = server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["r".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect_err("missing citation refused");
    assert!(error.to_string().contains("seal_id"), "{error}");
    let fitness = invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id,
            runs: vec!["challenger harness report".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.8})),
            seal_id: Some(seal_id.clone()),
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );
    assert_eq!(fitness["fitness"]["seal_id"], seal_id.as_str());

    // A second, different seal is refused.
    let error = server
        .experiment_seal(Parameters(ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: baseline_id.clone(),
            baseline_pass_rate: Some(0.7),
            scientific_headroom: None,
        }))
        .await
        .expect_err("different seal refused");
    assert!(error.to_string().contains("already sealed"), "{error}");

    // A saturated baseline is the no-headroom void condition.
    let fresh = propose(&server, "skill").await;
    let fresh_id = fresh["experiment"]["id"].as_str().expect("id").to_string();
    let fresh_baseline =
        register_variant_with_role(&server, &fresh_id, "baseline", None, Some("baseline")).await;
    let fresh_baseline_id = fresh_baseline["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: fresh_id.clone(),
            variant_id: fresh_baseline_id.clone(),
            runs: vec!["saturated baseline".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 1.0})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("saturated baseline fitness");
    let error = server
        .experiment_seal(Parameters(ExperimentSealRequest {
            experiment_id: fresh_id,
            baseline_variant_id: fresh_baseline_id,
            baseline_pass_rate: Some(1.0),
            scientific_headroom: None,
        }))
        .await
        .expect_err("saturation refused");
    assert!(error.to_string().contains("headroom"), "{error}");
}

/// P3: the final evaluation through the tool seam — requires the seal,
/// enforces run-ref disjointness, and counts against the budget.
#[tokio::test]
async fn final_evaluation_record_enforces_disjointness_through_the_tool_seam() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    // The sealed flow: baseline + fitness + seal + challenger fitness.
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let baseline_id = baseline["variant"]["id"].as_str().expect("id").to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["b1".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.6})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("baseline fitness");
    let sealed = invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: baseline_id,
            baseline_pass_rate: Some(0.6),
            scientific_headroom: None,
        }
    );
    let seal_id = sealed["seal"]["id"].as_str().expect("id").to_string();
    let challenger = register_variant(&server, &experiment_id, "challenger", None).await;
    let challenger_id = challenger["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["c1".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.8})),
            seal_id: Some(seal_id.clone()),
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("challenger fitness");

    // A reused run ref is refused naming the overlap.
    let error = server
        .final_evaluation_record(Parameters(FinalEvaluationRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["c1".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({})),
        }))
        .await
        .expect_err("overlap refused");
    assert!(error.to_string().contains("c1"), "{error}");

    // A disjoint selection set records; the lineage reads it back.
    let final_eval = invoke_tool!(
        server,
        final_evaluation_record,
        FinalEvaluationRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["f1".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.85})),
        }
    );
    assert_eq!(final_eval["final_evaluation"]["seal_id"], seal_id.as_str());

    let lineage = invoke_tool!(
        server,
        lineage_read,
        LineageReadRequest {
            artifact_ref: experiment_id.clone(),
        }
    );
    assert_eq!(
        lineage["final_evaluations"].as_array().expect("list").len(),
        1
    );
    assert!(
        lineage["seal"]["fingerprint"].is_string(),
        "the seal rides the experiment lineage"
    );
}

// Invalid `experiment_propose` input is rejected with a typed
// `invalid_argument` error that names the offending field — the
// error-specificity half of the contract (an error that does not teach
// produces identical retries). One generated test per case keeps the
// failure isolation nextest provides.
contract_tests! {
    server = make_server;
    case blank_hypothesis_is_rejected {
        tool: "experiment_propose",
        call: move |server| async move {
            let mut request = proposal("skill");
            request.hypothesis = "   ".to_string();
            server.experiment_propose(Parameters(request)).await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "hypothesis"),
    }
    case unknown_layer_is_rejected {
        tool: "experiment_propose",
        call: move |server| async move {
            server.experiment_propose(Parameters(proposal("genome"))).await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "skill, prompt_template"),
    }
    case confidence_out_of_range_is_rejected {
        tool: "experiment_propose",
        call: move |server| async move {
            let mut request = proposal("skill");
            request.prediction.confidence = 1.5;
            server.experiment_propose(Parameters(request)).await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "confidence"),
    }
    case empty_genotype_refs_are_rejected {
        tool: "experiment_propose",
        call: move |server| async move {
            let mut request = proposal("skill");
            request.genotype_refs = Vec::new();
            server.experiment_propose(Parameters(request)).await
        },
        expect: error(McpErrorKind::InvalidArgument, contains: "genotype_refs"),
    }
}

/// Fitness refuses records without runs (§P8.3, §P8.9 step 2). These cases
/// need a registered experiment first, so they stay as explicit tests rather
/// than the stateless macro table.
#[tokio::test]
async fn fitness_record_requires_runs() {
    let server = make_server();
    let (experiment_id, variant_id) = propose_with_variant(&server, "skill", "v1").await;
    let result = server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id,
            variant_id,
            runs: Vec::new(),
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await;
    let _ = hkask_mcp_test_support::check_tool_result(
        "fitness without runs",
        "fitness_record",
        &hkask_mcp_test_support::Expectation::Failure {
            kind: McpErrorKind::InvalidArgument,
            message_contains: Some("runs"),
        },
        result,
    );
}

#[tokio::test]
async fn fitness_record_requires_a_positive_run_count() {
    let server = make_server();
    let (experiment_id, variant_id) = propose_with_variant(&server, "skill", "v2").await;
    let result = server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id,
            variant_id,
            runs: vec!["r".to_string()],
            run_count: 0,
            scores: AnyJsonValue(serde_json::json!({})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await;
    let _ = hkask_mcp_test_support::check_tool_result(
        "fitness with zero run_count",
        "fitness_record",
        &hkask_mcp_test_support::Expectation::Failure {
            kind: McpErrorKind::InvalidArgument,
            message_contains: Some("run_count"),
        },
        result,
    );
}

/// Task 52a39301: the canonical eval-set declaration is verified at the
/// tool seam; the registry computes the size from the items, a matching
/// declared size round-trips, and every malformed or unverified form is a
/// typed invalid_argument naming the field.
#[tokio::test]
async fn eval_set_size_is_verified_at_the_tool_seam() {
    let server = make_server();

    let mut request = proposal("skill");
    request.eval_set = AnyJsonValue(serde_json::json!({
        "eval_set_schema": "eval-set-v1",
        "eval_set_unit": "task",
        "eval_set_items": [{"id": "a"}, {"id": "b"}, {"id": "c"}]
    }));
    let proposed = invoke_tool!(server, experiment_propose, request);
    assert_eq!(proposed["experiment"]["eval_set_size"], 3);
    assert_eq!(proposed["experiment"]["eval_set_unit"], "task");

    let mut request = proposal("skill");
    request.eval_set = AnyJsonValue(serde_json::json!({
        "eval_set_schema": "eval-set-v1",
        "eval_set_unit": "task",
        "eval_set_items": [{"id": "a"}, {"id": "b"}],
        "eval_set_size": 2
    }));
    let proposed = invoke_tool!(server, experiment_propose, request);
    assert_eq!(proposed["experiment"]["eval_set_size"], 2);

    for eval_set in [
        // A declared size outside the canonical shape is never stored.
        serde_json::json!({"eval_set_size": 12, "eval_set_unit": "task"}),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": [1, 2],
            "eval_set_size": 3
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "task",
            "eval_set_items": []
        }),
        serde_json::json!({
            "eval_set_schema": "eval-set-v1",
            "eval_set_unit": "widgets",
            "eval_set_items": [1]
        }),
    ] {
        let mut request = proposal("skill");
        request.eval_set = AnyJsonValue(eval_set.clone());
        let error = server
            .experiment_propose(Parameters(request))
            .await
            .expect_err("invalid declaration refused");
        assert_eq!(
            error.kind,
            hkask_types::McpErrorKind::InvalidArgument,
            "{eval_set}"
        );
        assert!(error.to_string().contains("eval_set"), "{error}");
    }
}

/// Unknown records are not_found; a resolved experiment refuses further
/// work; verdict validation is enforced at the tool boundary.
#[tokio::test]
async fn variant_lineage_review_is_the_parent_experiment_review() {
    let server = make_server();
    let (experiment, _baseline, challenger, _seal, _fingerprint) =
        sealed(&server, wire_proposal()).await;
    let experiment_read = invoke_tool!(
        server,
        lineage_read,
        from_wire(serde_json::json!({"artifact_ref": experiment}))
    );
    let variant_read = invoke_tool!(
        server,
        lineage_read,
        from_wire(serde_json::json!({"artifact_ref": challenger}))
    );
    assert_eq!(variant_read["review"], experiment_read["review"]);
    assert_eq!(variant_read["review"]["experiment_id"], experiment.as_str());
    assert_eq!(variant_read["review"]["status"], "running");
}

#[tokio::test]
async fn unknown_records_are_not_found_and_resolved_experiments_refuse_work() {
    let server = make_server();

    let error = server
        .variant_register(Parameters(VariantRegisterRequest {
            experiment_id: "exp_missing".to_string(),
            genotype_config: AnyJsonValue(serde_json::json!({})),
            parent_variant_id: None,
            role: None,
            variant_key: None,
        }))
        .await
        .expect_err("unknown experiment is not found");
    assert!(error.to_string().contains("not found"), "{error}");

    // Drive one experiment to resolved, then verify the refusal.
    let (experiment_id, _variant_id) = propose_with_variant(&server, "skill", "v1").await;
    server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: experiment_id.clone(),
            verdict: Some("rejected".to_string()),
            scientific_outcome: None,
            selected_variant_id: None,
            reject_reasons: vec!["closed to test post-resolution refusal".to_string()],
            algedonic_reference: None,
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect("selection succeeds");
    let error = server
        .variant_register(Parameters(VariantRegisterRequest {
            experiment_id: experiment_id.clone(),
            genotype_config: AnyJsonValue(serde_json::json!({})),
            parent_variant_id: None,
            role: None,
            variant_key: None,
        }))
        .await
        .expect_err("resolved experiment refuses new variants");
    assert!(error.to_string().contains("already resolved"), "{error}");

    // Verdict validation on a fresh experiment.
    let proposed = propose(&server, "skill").await;
    let fresh = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let error = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: fresh.clone(),
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: None,
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect_err("selected without a variant rejected");
    assert!(error.to_string().contains("selected_variant_id"), "{error}");
    let error = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: fresh,
            verdict: Some("rejected".to_string()),
            scientific_outcome: None,
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: None,
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect_err("rejected without reasons rejected");
    assert!(error.to_string().contains("reject_reason"), "{error}");
}

/// Replay convergence through the tool seam: a retried propose with the same
/// experiment_key returns the existing record instead of duplicating it.
#[tokio::test]
async fn replay_keys_converge_retried_calls_through_the_tool_seam() {
    let server = make_server();

    let mut first = proposal("skill");
    first.experiment_key = Some("propose-key-1".to_string());
    let first = invoke_tool!(server, experiment_propose, first);

    let mut second = proposal("skill");
    second.experiment_key = Some("propose-key-1".to_string());
    let second = invoke_tool!(server, experiment_propose, second);

    assert_eq!(
        first["experiment"]["id"], second["experiment"]["id"],
        "a retried propose with the same key must converge, not duplicate"
    );
}

/// §P8.9 step 2 (D-1: enforce) through the tool seam: a declaration without
/// `budget.max_runs` is refused; recording past the declared ceiling is a
/// typed `budget_exhausted` refusal naming the experiment and the ceiling —
/// never a silent overshoot.
#[tokio::test]
async fn budget_max_runs_is_enforced_through_the_tool_seam() {
    let server = make_server();

    // A budget without max_runs is refused at declaration.
    let mut request = proposal("skill");
    request.budget = AnyJsonValue(serde_json::json!({"energy_budget": "one eval run"}));
    let error = server
        .experiment_propose(Parameters(request))
        .await
        .expect_err("budget without max_runs rejected");
    assert!(error.to_string().contains("budget.max_runs"), "{error}");

    // A non-positive max_runs is refused too.
    let mut request = proposal("skill");
    request.budget = AnyJsonValue(serde_json::json!({"max_runs": 0}));
    let error = server
        .experiment_propose(Parameters(request))
        .await
        .expect_err("zero max_runs rejected");
    assert!(error.to_string().contains("budget.max_runs"), "{error}");

    // The ceiling is enforced at fitness_record: 9 + 9 = 18 is allowed at
    // the boundary; the 19th run is a typed refusal.
    let proposed = propose(&server, "skill").await; // max_runs = 18
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    assert_eq!(proposed["experiment"]["max_runs"], 18);
    let variant =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let variant_id = variant["variant"]["id"].as_str().expect("id").to_string();
    for _ in 0..2 {
        server
            .fitness_record(Parameters(FitnessRecordRequest {
                experiment_id: experiment_id.clone(),
                variant_id: variant_id.clone(),
                runs: vec!["harness report".to_string()],
                run_count: 9,
                scores: AnyJsonValue(serde_json::json!({})),
                seal_id: None,
                declared_assumptions: Vec::new(),
                kind: None,
            }))
            .await
            .expect("records up to the ceiling are allowed");
    }
    let error = server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id,
            runs: vec!["one run too many".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect_err("over-ceiling record refused");
    let message = error.to_string();
    assert!(message.contains("budget exhausted"), "{message}");
    assert!(message.contains(&experiment_id), "{message}");
    assert!(message.contains("19"), "{message}");
    assert!(message.contains("18"), "{message}");
}

/// §P8.9 step 5: the linked goal id round-trips through the declaration and
/// the population query — the explicit registry ↔ goal-loop join.
#[tokio::test]
async fn linked_goal_id_round_trips_through_the_declaration() {
    let server = make_server();
    let mut request = proposal("skill");
    request.linked_goal_id = Some("04998f4f-2ae2-4d53-a67d-f178e77072f5".to_string());
    let response = invoke_tool!(server, experiment_propose, request);
    assert_eq!(
        response["experiment"]["linked_goal_id"],
        "04998f4f-2ae2-4d53-a67d-f178e77072f5"
    );
    let experiment_id = response["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let population = invoke_tool!(
        server,
        population_query,
        PopulationQueryRequest {
            layer: None,
            status: None,
            created_since: None,
            limit: Some(10),
        }
    );
    assert_eq!(
        population["experiments"][0]["linked_goal_id"],
        "04998f4f-2ae2-4d53-a67d-f178e77072f5"
    );
    assert_eq!(population["experiments"][0]["id"], experiment_id.as_str());
}

#[test]
fn experimentation_declares_its_db_passphrase_as_required() {
    let requirements = hkask_mcp_experimentation::server::credential_requirements();
    let passphrase = requirements
        .iter()
        .find(|req| req.env_var == "HKASK_DB_PASSPHRASE")
        .expect("HKASK_DB_PASSPHRASE must be declared in credential_requirements()");
    assert!(
        passphrase.required,
        "HKASK_DB_PASSPHRASE must be required — run() refuses to start without it"
    );
    assert!(
        !passphrase.description.trim().is_empty(),
        "credential requirement must carry a non-empty description"
    );
}

/// A-1: an oversized max_runs (> i64::MAX) is rejected at the tool boundary
/// with the typed BudgetMissingMaxRuns error — an unchecked cast wraps it
/// negative, and a negative ceiling reads as an unspent budget forever (the
/// budget refusal and the stuck-running sensor fail together).
#[tokio::test]
async fn oversized_max_runs_is_rejected_through_the_tool_seam() {
    let server = make_server();

    let mut request = proposal("skill");
    request.budget = AnyJsonValue(serde_json::json!({
        "max_runs": 9223372036854775808u64
    }));
    let error = server
        .experiment_propose(Parameters(request))
        .await
        .expect_err("oversized max_runs rejected");
    assert!(error.to_string().contains("budget.max_runs"), "{error}");
}

/// A-1: an oversized run_count (> i64::MAX) is rejected at the tool boundary
/// with the typed RunCountInvalid error — the defensive db_int floor under
/// it would refuse the write even if this boundary check were removed.
#[tokio::test]
async fn oversized_run_count_is_rejected_through_the_tool_seam() {
    let server = make_server();

    let proposed = propose(&server, "skill").await; // max_runs = 18
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let variant =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let variant_id = variant["variant"]["id"].as_str().expect("id").to_string();
    let error = server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id,
            variant_id,
            runs: vec!["harness report".to_string()],
            run_count: 9223372036854775808u64,
            scores: AnyJsonValue(serde_json::json!({})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect_err("oversized run_count rejected");
    assert!(error.to_string().contains("run_count"), "{error}");
}

// ── Scientific-design evolution through the tool seam (task `f1a90cd2`) ──

/// A proposal carrying a typed `DesignSpec` — the scientific declaration the
/// artifact `proposal` helper cannot express.
fn design_proposal(design_spec: serde_json::Value) -> ExperimentProposeRequest {
    ExperimentProposeRequest {
        hypothesis: "Carrier exposure versus targeting dominates ADC efficacy".to_string(),
        layer: "scientific_hypothesis".to_string(),
        genotype_refs: vec!["experimental-design/design-spec-v1".to_string()],
        eval_set: AnyJsonValue(
            serde_json::json!({"schema": "experimental-design-registry-adapter-v1"}),
        ),
        fitness_fn: "primary interaction confidence width relative to the ratified margin"
            .to_string(),
        noise_band: AnyJsonValue(serde_json::json!({"tie_rule": "within the practical margin"})),
        rubrics: vec![
            Rubric {
                id: "interaction_width".to_string(),
                description: "the primary interaction interval is narrower than the margin"
                    .to_string(),
                kind: RUBRIC_KIND_METRIC.to_string(),
                verification: RubricVerification::ReportRef {
                    harness: "eval_harness".to_string(),
                },
                authority: None,
            },
            Rubric {
                id: "design_spec_present".to_string(),
                description: "the declaration carries the versioned design_spec".to_string(),
                kind: RUBRIC_KIND_IMPLEMENTATION.to_string(),
                verification: RubricVerification::Contains {
                    spec: "design_spec_version".to_string(),
                },
                authority: None,
            },
        ],
        prediction: Prediction {
            claim: "targeting contributes a practically meaningful advantage".to_string(),
            confidence: 0.6,
        },
        budget: AnyJsonValue(serde_json::json!({"max_runs": 24})),
        linked_goal_id: None,
        continues_experiment_id: None,
        expected_progress_interval_days: None,
        block_reason: None,
        design_spec: Some(AnyJsonValue(design_spec)),
        experiment_key: None,
    }
}

/// Criterion 1: the tool boundary accepts a versioned design, exposes it on
/// the record, and refuses an unversioned one with a typed error.
#[tokio::test]
async fn design_spec_is_versioned_at_the_tool_boundary() {
    let server = make_server();
    let proposed = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
            "spec_id": "adc-factorial-v1",
        }))
    );
    assert_eq!(
        proposed["experiment"]["design_spec"]["spec_id"],
        "adc-factorial-v1"
    );

    // Unversioned → typed invalid_argument.
    let error = server
        .experiment_propose(Parameters(design_proposal(serde_json::json!({
            "spec_id": "no-version",
        }))))
        .await
        .expect_err("unversioned design refused");
    assert!(error.to_string().contains("spec_version"), "{error}");
}

/// Criterion 2: `experiment_seal` accepts a tagged scientific headroom
/// criterion through the tool seam, with no baseline pass rate.
#[tokio::test]
async fn scientific_headroom_seals_through_the_tool_seam() {
    let server = make_server();
    let proposed = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
        }))
    );
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let baseline_id = baseline["variant"]["id"].as_str().expect("id").to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["baseline report".to_string()],
            run_count: 2,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.6})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("baseline fitness");

    let sealed = invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: baseline_id.clone(),
            baseline_pass_rate: None,
            scientific_headroom: Some(hkask_experimentation::types::ScientificHeadroom {
                design_family: "single_arm".to_string(),
                criterion: "the single-arm interval width is below the ratified margin".to_string(),
                evidence: vec!["power simulation report".to_string()],
            }),
        }
    );
    assert_eq!(
        sealed["seal"]["scientific_headroom"]["design_family"],
        "single_arm"
    );
    assert!(sealed["seal"]["baseline_pass_rate"].is_null());

    // Neither attestation → typed failed_precondition.
    let fresh = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
        }))
    );
    let fresh_id = fresh["experiment"]["id"].as_str().expect("id").to_string();
    let fresh_baseline =
        register_variant_with_role(&server, &fresh_id, "baseline", None, Some("baseline")).await;
    let fresh_baseline_id = fresh_baseline["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    server
        .fitness_record(Parameters(FitnessRecordRequest {
            experiment_id: fresh_id.clone(),
            variant_id: fresh_baseline_id.clone(),
            runs: vec!["baseline report".to_string()],
            run_count: 2,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.6})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }))
        .await
        .expect("baseline fitness");
    let error = server
        .experiment_seal(Parameters(ExperimentSealRequest {
            experiment_id: fresh_id,
            baseline_variant_id: fresh_baseline_id,
            baseline_pass_rate: None,
            scientific_headroom: None,
        }))
        .await
        .expect_err("no attestation refused");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

/// Criterion 1 (read paths): a typed `design_spec` is exposed through
/// both the population query and the lineage read.
#[tokio::test]
async fn design_spec_is_exposed_through_lineage_and_population() {
    let server = make_server();
    let proposed = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
            "spec_id": "adc-factorial-v1",
        }))
    );
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    let lineage = invoke_tool!(
        server,
        lineage_read,
        LineageReadRequest {
            artifact_ref: experiment_id.clone(),
        }
    );
    assert_eq!(
        lineage["experiment"]["design_spec"]["spec_id"],
        "adc-factorial-v1"
    );

    let population = invoke_tool!(
        server,
        population_query,
        PopulationQueryRequest {
            layer: Some("scientific_hypothesis".to_string()),
            status: None,
            created_since: None,
            limit: None,
        }
    );
    let row = population["experiments"]
        .as_array()
        .expect("array")
        .iter()
        .find(|row| row["id"] == experiment_id.as_str())
        .expect("row present");
    // EX-17 item 4: population_query returns compact summaries; heavy
    // declaration blobs like design_spec, rubrics and eval_set live on
    // lineage_read.
    assert_eq!(row["layer"], "scientific_hypothesis");
    assert!(row["max_runs"].as_u64().is_some());
    assert!(row["prediction"]["confidence"].as_f64().is_some());
    for omitted in [
        "design_spec",
        "rubrics",
        "eval_set",
        "genotype_refs",
        "budget",
    ] {
        assert!(
            row.get(omitted).is_none(),
            "population_query summary must omit {omitted}"
        );
    }
}

/// Criterion 3: a typed scientific outcome resolves through the tool seam and
/// is never renamed to selected/rejected.
#[tokio::test]
async fn scientific_outcome_resolves_through_the_tool_seam() {
    let server = make_server();
    let proposed = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
        }))
    );
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let arm =
        register_variant_with_role(&server, &experiment_id, "arm", None, Some("baseline")).await;
    let arm_id = arm["variant"]["id"].as_str().expect("arm id").to_string();
    invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: arm_id.clone(),
            runs: vec!["arm-run-1".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"effect": 0.01})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );
    invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: experiment_id.clone(),
            baseline_variant_id: arm_id,
            baseline_pass_rate: None,
            scientific_headroom: Some(hkask_experimentation::types::ScientificHeadroom {
                design_family: "equivalence".to_string(),
                criterion: "CI within [-0.05, 0.05]".to_string(),
                evidence: Vec::new(),
            }),
        }
    );

    let resolved = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: experiment_id.clone(),
            verdict: None,
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic test".to_string()),
            scientific_outcome: Some("evidence_of_practical_equivalence".to_string()),
            rubric_outcomes: Vec::new(),
        }
    );
    assert_eq!(
        resolved["selection"]["scientific_outcome"],
        "evidence_of_practical_equivalence"
    );
    assert_eq!(
        resolved["selection"]["verdict"],
        "evidence_of_practical_equivalence"
    );

    // Both verdict and outcome → typed invalid_argument.
    let fresh = invoke_tool!(
        server,
        experiment_propose,
        design_proposal(serde_json::json!({
            "spec_version": "design-spec-v1",
        }))
    );
    let fresh_id = fresh["experiment"]["id"].as_str().expect("id").to_string();
    register_variant(&server, &fresh_id, "arm", None).await;
    let error = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: fresh_id,
            verdict: Some("selected".to_string()),
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic test".to_string()),
            scientific_outcome: Some("inconclusive".to_string()),
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect_err("both resolutions refused");
    assert!(error.to_string().contains("exactly one"), "{error}");
}

// ── mcp-tool-review 2026-11-12 wire pins ────────────────────────────────────
//
// Each test below builds its request from JSON, the way a tool call arrives,
// and goes through the tool handler. Every "before" in a comment was measured
// on the installed server (sha256 5b22cf61a9f00b2c) over stdio on a temp
// database.

use hkask_types::McpErrorKind;

fn from_wire<T: serde::de::DeserializeOwned>(arguments: serde_json::Value) -> T {
    serde_json::from_value(arguments).expect("arguments deserialize like a tool call")
}

fn wire_proposal() -> serde_json::Value {
    serde_json::json!({
        "hypothesis": "zz wire hypothesis",
        "layer": "skill",
        "genotype_refs": ["zz/ref"],
        "eval_set": r#"{"task_set":"zz","pins":["a"]}"#,
        "fitness_fn": "zz pass rate",
        "noise_band": r#"{"cost_band_pct":10}"#,
        "rubrics": [
            {"id": "m1", "description": "metric d", "kind": "metric",
             "verification": {"type": "report_ref", "harness": "zz"}},
            {"id": "i1", "description": "impl d", "kind": "implementation",
             "verification": {"type": "contains", "spec": "zz"}}
        ],
        "prediction": {"claim": "zz claim", "confidence": 0.7},
        "budget": r#"{"max_runs":10}"#
    })
}

fn with(mut base: serde_json::Value, extra: serde_json::Value) -> serde_json::Value {
    let target = base.as_object_mut().expect("object");
    for (key, value) in extra.as_object().expect("object") {
        target.insert(key.clone(), value.clone());
    }
    base
}

async fn wire_propose(server: &ExperimentationServer, arguments: serde_json::Value) -> String {
    let body = invoke_tool!(server, experiment_propose, from_wire(arguments));
    body["experiment"]["id"].as_str().expect("id").to_string()
}

async fn wire_variant(
    server: &ExperimentationServer,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, hkask_mcp_server::server::McpToolError> {
    let out = server
        .variant_register(Parameters(from_wire(arguments)))
        .await?;
    Ok(hkask_mcp_test_support::parse_envelope(&out))
}

async fn wire_fitness(
    server: &ExperimentationServer,
    arguments: serde_json::Value,
) -> Result<serde_json::Value, hkask_mcp_server::server::McpToolError> {
    let out = server
        .fitness_record(Parameters(from_wire(arguments)))
        .await?;
    Ok(hkask_mcp_test_support::parse_envelope(&out))
}

async fn wire_select(
    server: &ExperimentationServer,
    mut arguments: serde_json::Value,
) -> Result<serde_json::Value, hkask_mcp_server::server::McpToolError> {
    // Q4: affirmative resolutions name their review record. Inject the
    // default review ref unless the test supplies one; the dedicated
    // missing-review test uses the typed request directly.
    let affirmative = arguments.get("verdict").and_then(|v| v.as_str()) == Some("selected")
        || matches!(
            arguments.get("scientific_outcome").and_then(|v| v.as_str()),
            Some("corroborated" | "evidence_of_practical_equivalence")
        );
    if affirmative && arguments.get("algedonic_reference").is_none() {
        arguments["algedonic_reference"] = serde_json::json!("algedonic test");
    }
    let out = server
        .selection_record(Parameters(from_wire(arguments)))
        .await?;
    Ok(hkask_mcp_test_support::parse_envelope(&out))
}

/// Propose, register a baseline and a challenger, record the baseline and
/// seal at 0.5. Returns (experiment, baseline, challenger, seal, fingerprint).
async fn sealed(
    server: &ExperimentationServer,
    proposal: serde_json::Value,
) -> (String, String, String, String, String) {
    let experiment = wire_propose(server, proposal).await;
    let baseline = wire_variant(
        server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "role": "baseline"}),
    )
    .await
    .expect("baseline")["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let challenger = wire_variant(
        server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}"}),
    )
    .await
    .expect("challenger")["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    wire_fitness(
        server,
        serde_json::json!({"experiment_id": experiment, "variant_id": baseline,
            "runs": ["zz-base"], "run_count": 1, "scores": "{}"}),
    )
    .await
    .expect("baseline fitness");
    let seal = invoke_tool!(
        server,
        experiment_seal,
        from_wire(serde_json::json!({"experiment_id": experiment,
            "baseline_variant_id": baseline, "baseline_pass_rate": 0.5}))
    );
    (
        experiment,
        baseline,
        challenger,
        seal["seal"]["id"].as_str().expect("seal id").to_string(),
        seal["seal"]["fingerprint"]
            .as_str()
            .expect("fingerprint")
            .to_string(),
    )
}

/// EX-04: a misspelled optional parameter is refused. Before: `rol:
/// "baseline"` registered a challenger, `desing_spec` stored no design, and a
/// `statuz` filter returned every status — each a successful call.
#[test]
fn a_misspelled_parameter_is_refused() {
    let refused = |error: serde_json::Error, field: &str| {
        let message = error.to_string();
        assert!(
            message.contains("unknown field") && message.contains(field),
            "{message}"
        );
    };
    refused(
        serde_json::from_value::<VariantRegisterRequest>(serde_json::json!({
            "experiment_id": "e", "genotype_config": "{}", "rol": "baseline"}))
        .expect_err("rol"),
        "rol",
    );
    refused(
        serde_json::from_value::<ExperimentProposeRequest>(with(
            wire_proposal(),
            serde_json::json!({"desing_spec": r#"{"spec_version":"1"}"#}),
        ))
        .expect_err("desing_spec"),
        "desing_spec",
    );
    refused(
        serde_json::from_value::<PopulationQueryRequest>(serde_json::json!({"statuz": "resolved"}))
            .expect_err("statuz"),
        "statuz",
    );
    refused(
        serde_json::from_value::<ExperimentSealRequest>(serde_json::json!({
            "experiment_id": "e", "baseline_variant_id": "v", "pass_rate": 0.5}))
        .expect_err("pass_rate"),
        "pass_rate",
    );
    refused(
        serde_json::from_value::<FitnessRecordRequest>(serde_json::json!({
            "experiment_id": "e", "variant_id": "v", "runs": ["r"], "run_count": 1,
            "scores": "{}", "seal": "s"}))
        .expect_err("seal"),
        "seal",
    );
    refused(
        serde_json::from_value::<FinalEvaluationRecordRequest>(serde_json::json!({
            "experiment_id": "e", "variant_id": "v", "runs": ["r"], "run_count": 1,
            "scores": "{}", "seal_id": "s"}))
        .expect_err("seal_id"),
        "seal_id",
    );
    refused(
        serde_json::from_value::<SelectionRecordRequest>(serde_json::json!({
            "experiment_id": "e", "outcome": "corroborated"}))
        .expect_err("outcome"),
        "outcome",
    );
    refused(
        serde_json::from_value::<LineageReadRequest>(serde_json::json!({
            "artifact_ref": "e", "depth": 2}))
        .expect_err("depth"),
        "depth",
    );
}

/// EX-05: an outcome word in the `verdict` field is refused. Before:
/// `verdict: "corroborated"` was accepted and stored with a NULL
/// scientific_outcome, so the typed field the exclusion rule keys on was
/// empty for a scientific resolution.
#[tokio::test]
async fn a_scientific_outcome_in_the_verdict_field_is_refused() {
    let server = make_server();
    let (experiment, _, _, _, _) = sealed(&server, wire_proposal()).await;
    let error = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "verdict": "corroborated"}),
    )
    .await
    .expect_err("an outcome word is not a verdict");
    assert_eq!(error.kind, McpErrorKind::InvalidArgument);
    assert!(
        error.message.contains("selected, rejected")
            && error.message.contains("scientific_outcome"),
        "{error}"
    );
    // The experiment is still open, and the same word in its own field resolves it.
    let resolved = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "scientific_outcome": "corroborated"}),
    )
    .await
    .expect("the outcome field accepts it");
    assert_eq!(resolved["selection"]["scientific_outcome"], "corroborated");
    assert_eq!(resolved["experiment"]["status"], "resolved");
}

/// EX-06: a named variant is checked under every resolution. Before: a
/// scientific outcome stored `selected_variant_id: "var_nope"` unchecked.
#[tokio::test]
async fn a_selection_never_names_a_variant_that_is_not_in_the_experiment() {
    let server = make_server();
    let experiment = wire_propose(&server, wire_proposal()).await;
    let other = wire_propose(&server, wire_proposal()).await;
    let foreign = wire_variant(
        &server,
        serde_json::json!({"experiment_id": other, "genotype_config": "{}"}),
    )
    .await
    .expect("variant")["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let unknown = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "scientific_outcome": "corroborated",
            "selected_variant_id": "var_nope"}),
    )
    .await
    .expect_err("unknown variant");
    assert_eq!(unknown.kind, McpErrorKind::NotFound);
    let elsewhere = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "scientific_outcome": "inconclusive",
            "selected_variant_id": foreign}),
    )
    .await
    .expect_err("variant of another experiment");
    assert_eq!(elsewhere.kind, McpErrorKind::InvalidArgument);
}

/// EX-07: an optional id or key is omitted or meaningful, never blank.
/// Before: `experiment_key: ""` was stored as the key "", so the next
/// blank-keyed declaration was refused as a conflict with it, and
/// `linked_goal_id: ""` was stored as a link to nothing.
#[tokio::test]
async fn continuation_round_trips_through_propose_lineage_and_population() {
    let server = make_server();
    let parent = wire_propose(&server, wire_proposal()).await;
    let child = invoke_tool!(
        server,
        experiment_propose,
        from_wire(with(
            wire_proposal(),
            serde_json::json!({"continues_experiment_id": parent})
        ))
    );
    let child_id = child["experiment"]["id"].as_str().expect("child id");
    assert_eq!(
        child["experiment"]["continues_experiment_id"],
        parent.as_str()
    );
    assert_eq!(child["experiment"]["status"], "proposed");

    let lineage = invoke_tool!(
        server,
        lineage_read,
        from_wire(serde_json::json!({"artifact_ref": child_id}))
    );
    assert_eq!(
        lineage["experiment"]["continues_experiment_id"],
        parent.as_str()
    );
    assert_eq!(lineage["variants"], serde_json::json!([]));

    let population = invoke_tool!(server, population_query, from_wire(serde_json::json!({})));
    let summary = population["experiments"]
        .as_array()
        .expect("summaries")
        .iter()
        .find(|summary| summary["id"] == child_id)
        .expect("child summary");
    assert_eq!(summary["continues_experiment_id"], parent.as_str());
    assert!(summary.get("eval_set").is_none());

    let missing = server
        .experiment_propose(Parameters(from_wire(with(
            wire_proposal(),
            serde_json::json!({"continues_experiment_id": "exp_missing"}),
        ))))
        .await
        .expect_err("missing continuation parent");
    assert_eq!(missing.kind, McpErrorKind::NotFound);
    assert!(missing.message.contains("continued experiment"));
}

#[tokio::test]
async fn measurement_stages_derive_from_seal_state_and_kind_at_the_tool_seam() {
    let server = make_server();
    let experiment = wire_propose(&server, wire_proposal()).await;
    let baseline = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "role": "baseline"}),
    )
    .await
    .expect("baseline")["variant"]["id"]
        .as_str()
        .expect("baseline id")
        .to_string();

    let early_confirmation = wire_fitness(
        &server,
        serde_json::json!({
            "experiment_id": experiment,
            "variant_id": baseline,
            "runs": ["early-confirmation"],
            "run_count": 1,
            "scores": "{}",
            "kind": "confirmation"
        }),
    )
    .await
    .expect_err("pre-seal confirmation is refused");
    assert_eq!(early_confirmation.kind, McpErrorKind::FailedPrecondition);
    assert!(early_confirmation.message.contains("confirmation"));

    let baseline_fit = wire_fitness(
        &server,
        serde_json::json!({
            "experiment_id": experiment,
            "variant_id": baseline,
            "runs": ["base-stage"],
            "run_count": 1,
            "scores": "{}"
        }),
    )
    .await
    .expect("baseline fitness");
    assert_eq!(baseline_fit["fitness"]["stage"], "baseline");

    let seal = invoke_tool!(
        server,
        experiment_seal,
        from_wire(serde_json::json!({
            "experiment_id": experiment,
            "baseline_variant_id": baseline,
            "baseline_pass_rate": 0.5
        }))
    );
    let seal_id = seal["seal"]["id"].as_str().expect("seal id").to_string();
    let challenger = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}"}),
    )
    .await
    .expect("challenger")["variant"]["id"]
        .as_str()
        .expect("challenger id")
        .to_string();
    let admission = wire_fitness(
        &server,
        serde_json::json!({
            "experiment_id": experiment,
            "variant_id": challenger,
            "runs": ["admission-stage"],
            "run_count": 1,
            "scores": "{}",
            "seal_id": seal_id
        }),
    )
    .await
    .expect("admission fitness");
    assert_eq!(admission["fitness"]["stage"], "admission");
    let confirmation = wire_fitness(
        &server,
        serde_json::json!({
            "experiment_id": experiment,
            "variant_id": challenger,
            "runs": ["confirmation-stage"],
            "run_count": 1,
            "scores": "{}",
            "seal_id": seal_id,
            "kind": "confirmation"
        }),
    )
    .await
    .expect("confirmation fitness");
    assert_eq!(confirmation["fitness"]["stage"], "confirmation");

    let final_evaluation = invoke_tool!(
        server,
        final_evaluation_record,
        from_wire(serde_json::json!({
            "experiment_id": experiment,
            "variant_id": challenger,
            "runs": ["held-out-stage"],
            "run_count": 1,
            "scores": "{}"
        }))
    );
    assert_eq!(final_evaluation["final_evaluation"]["stage"], "held_out");
    let lineage = invoke_tool!(
        server,
        lineage_read,
        from_wire(serde_json::json!({"artifact_ref": experiment}))
    );
    let stages: Vec<&str> = lineage["fitness"]
        .as_array()
        .expect("fitness records")
        .iter()
        .map(|record| record["stage"].as_str().expect("stage"))
        .collect();
    assert_eq!(stages, vec!["baseline", "admission", "confirmation"]);
    assert_eq!(lineage["final_evaluations"][0]["stage"], "held_out");
}

#[tokio::test]
async fn blank_optional_ids_and_keys_are_refused() {
    let server = make_server();
    for (field, value) in [
        ("experiment_key", ""),
        ("experiment_key", "  "),
        ("linked_goal_id", ""),
        ("continues_experiment_id", ""),
    ] {
        let error = server
            .experiment_propose(Parameters(from_wire(with(
                wire_proposal(),
                serde_json::json!({ field: value }),
            ))))
            .await
            .expect_err("blank optional");
        assert_eq!(error.kind, McpErrorKind::InvalidArgument);
        assert!(
            error.message.contains(field) && error.message.contains("omit"),
            "{error}"
        );
    }
    let experiment = wire_propose(&server, wire_proposal()).await;
    let error = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "variant_key": ""}),
    )
    .await
    .expect_err("blank variant_key");
    assert!(error.message.contains("variant_key"), "{error}");
    // JSON null is the same as an omitted field.
    wire_propose(
        &server,
        with(
            wire_proposal(),
            serde_json::json!({"experiment_key": null, "linked_goal_id": null}),
        ),
    )
    .await;
}

/// EX-08: a keyed retry returns the variant the first call registered,
/// whatever happened since. Before: retrying a keyed BASELINE registration
/// was refused as a second baseline, and a keyed retry after the experiment
/// resolved was refused as resolved — the two cases a retry exists for.
#[tokio::test]
async fn a_keyed_variant_retry_returns_the_existing_variant() {
    let server = make_server();
    let experiment = wire_propose(&server, wire_proposal()).await;
    let baseline = serde_json::json!({"experiment_id": experiment, "genotype_config": r#"{"n":0}"#,
        "role": "baseline", "variant_key": "zz-base"});
    let first = wire_variant(&server, baseline.clone())
        .await
        .expect("first");
    let retry = wire_variant(&server, baseline.clone())
        .await
        .expect("retry");
    assert_eq!(first["variant"]["id"], retry["variant"]["id"]);

    // An unkeyed second baseline is still refused, and so is a different
    // baseline under a new key.
    let second = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "role": "baseline"}),
    )
    .await
    .expect_err("second baseline");
    assert_eq!(second.kind, McpErrorKind::FailedPrecondition);
    // The same key with another payload is refused as a key conflict.
    let differs = wire_variant(
        &server,
        with(
            baseline.clone(),
            serde_json::json!({"genotype_config": r#"{"n":1}"#}),
        ),
    )
    .await
    .expect_err("different payload");
    assert_eq!(differs.kind, McpErrorKind::InvalidArgument);
    assert!(differs.message.contains("zz-base"), "{differs}");

    wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "verdict": "rejected",
            "reject_reasons": ["zz"]}),
    )
    .await
    .expect("resolve");
    let after = wire_variant(&server, baseline)
        .await
        .expect("retry after resolution");
    assert_eq!(first["variant"]["id"], after["variant"]["id"]);
    let fresh = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "variant_key": "zz-new"}),
    )
    .await
    .expect_err("a new variant on a resolved experiment");
    assert_eq!(fresh.kind, McpErrorKind::FailedPrecondition);
}

/// EX-09: held-out run references stay held out. Before: after a final
/// evaluation on `zz-held`, a fitness record reusing `zz-held` was accepted,
/// and a final evaluation listing one reference twice was accepted.
#[tokio::test]
async fn held_out_run_refs_are_not_reused_in_either_direction() {
    let server = make_server();
    let (experiment, _, challenger, seal, _) = sealed(&server, wire_proposal()).await;
    let final_evaluation = |runs: serde_json::Value| {
        serde_json::json!({"experiment_id": experiment, "variant_id": challenger,
            "runs": runs, "run_count": 1, "scores": "{}"})
    };
    let repeated = server
        .final_evaluation_record(Parameters(from_wire(final_evaluation(serde_json::json!(
            ["zz-twice", "zz-twice"]
        )))))
        .await
        .expect_err("one reference twice");
    assert_eq!(repeated.kind, McpErrorKind::InvalidArgument);
    assert!(repeated.message.contains("zz-twice"), "{repeated}");

    invoke_tool!(
        server,
        final_evaluation_record,
        from_wire(final_evaluation(serde_json::json!(["zz-held"])))
    );
    let reused = wire_fitness(
        &server,
        serde_json::json!({"experiment_id": experiment, "variant_id": challenger,
            "runs": ["zz-held", "zz-fresh"], "run_count": 1, "scores": "{}", "seal_id": seal}),
    )
    .await
    .expect_err("a fitness record may not take a held-out reference");
    assert_eq!(reused.kind, McpErrorKind::InvalidArgument);
    assert!(
        reused.message.contains("zz-held") && !reused.message.contains("zz-fresh"),
        "{reused}"
    );
    // A reference no final evaluation used is still accepted.
    wire_fitness(
        &server,
        serde_json::json!({"experiment_id": experiment, "variant_id": challenger,
            "runs": ["zz-fresh"], "run_count": 1, "scores": "{}", "seal_id": seal}),
    )
    .await
    .expect("fresh reference");
}

/// EX-10: `created_since` selects by instant, not by text. Before: an
/// instant two hours in the future written at -11:00 returned every
/// experiment, because the stored UTC text sorted after it.
#[tokio::test]
async fn created_since_compares_instants_across_offsets() {
    let server = make_server();
    wire_propose(&server, wire_proposal()).await;
    let count = |created_since: String| {
        let server = &server;
        async move {
            let body = invoke_tool!(
                server,
                population_query,
                from_wire(serde_json::json!({ "created_since": created_since }))
            );
            body["count"].as_u64().expect("count")
        }
    };
    let offset = chrono::FixedOffset::west_opt(11 * 3600).expect("offset");
    let ahead = chrono::Utc::now() + chrono::Duration::hours(2);
    let behind = chrono::Utc::now() - chrono::Duration::hours(2);
    assert_eq!(count(ahead.to_rfc3339()).await, 0);
    assert_eq!(count(ahead.with_timezone(&offset).to_rfc3339()).await, 0);
    assert_eq!(count(behind.to_rfc3339()).await, 1);
    assert_eq!(count(behind.with_timezone(&offset).to_rfc3339()).await, 1);
}

/// EX-11: `reject_reasons` may be omitted when there is nothing to reject,
/// and a blank reason is not a reason. Before: omitting the field failed
/// deserialization for every selection, and `[" "]` satisfied "at least one
/// reason".
#[tokio::test]
async fn reject_reasons_are_optional_and_never_blank() {
    let server = make_server();
    let (experiment, _, challenger, seal, _) = sealed(&server, wire_proposal()).await;
    wire_fitness(
        &server,
        serde_json::json!({"experiment_id": experiment, "variant_id": challenger,
            "runs": ["zz-chal"], "run_count": 1, "scores": "{}", "seal_id": seal}),
    )
    .await
    .expect("challenger fitness");
    let blank = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "verdict": "rejected",
            "reject_reasons": ["  "]}),
    )
    .await
    .expect_err("blank reason");
    assert_eq!(blank.kind, McpErrorKind::InvalidArgument);
    let missing = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "verdict": "rejected"}),
    )
    .await
    .expect_err("rejected with the field omitted");
    assert!(missing.message.contains("reject_reason"), "{missing}");
    let selected = wire_select(
        &server,
        serde_json::json!({"experiment_id": experiment, "verdict": "selected",
            "selected_variant_id": challenger}),
    )
    .await
    .expect("selected with reject_reasons omitted");
    assert_eq!(
        selected["selection"]["reject_reasons"],
        serde_json::json!([])
    );
}

/// EX-12: lineage_read takes either id, returns the same record sections for
/// both, and an unknown reference says so for both kinds. Before: an unknown
/// reference answered "experiment X not found" even when a variant id was
/// meant, and the variant view left out the seal.
#[tokio::test]
async fn lineage_read_returns_the_same_sections_for_either_id() {
    let server = make_server();
    let (experiment, _, challenger, seal, _) = sealed(&server, wire_proposal()).await;
    let read = |reference: String| {
        let server = &server;
        async move {
            invoke_tool!(
                server,
                lineage_read,
                from_wire(serde_json::json!({ "artifact_ref": reference }))
            )
        }
    };
    let by_experiment = read(experiment.clone()).await;
    let by_variant = read(challenger.clone()).await;
    for section in [
        "experiment",
        "seal",
        "fitness",
        "final_evaluations",
        "selections",
        "reliability",
    ] {
        assert_eq!(by_experiment[section], by_variant[section], "{section}");
    }
    assert!(
        by_experiment["reliability"]["score"].is_number(),
        "reliability is a read-only assessment block"
    );
    assert_eq!(by_variant["seal"]["id"], seal.as_str());
    assert_eq!(by_experiment["kind"], "experiment");
    assert_eq!(
        by_experiment["variants"]
            .as_array()
            .expect("variants")
            .len(),
        2
    );
    assert_eq!(by_variant["kind"], "variant");
    assert_eq!(by_variant["ancestry"][0]["id"], challenger.as_str());

    let error = server
        .lineage_read(Parameters(from_wire(
            serde_json::json!({"artifact_ref": "zz-nope"}),
        )))
        .await
        .expect_err("unknown reference");
    assert_eq!(error.kind, McpErrorKind::NotFound);
    assert!(
        error.message.contains("experiment or variant") && error.message.contains("zz-nope"),
        "{error}"
    );
}

/// EX-13: the seal fingerprint computation is pinned to the bytes the
/// installed server produces. Both constants were computed two ways on
/// 2026-11-12: by the installed binary, and by `sha256sum` over the JSON
/// text `{"eval_set":…,"fitness_fn":…,"noise_band":…,"rubrics":…,
/// "design_spec":null}` with each object in the order it was declared. The
/// same eval_set with its keys in another order seals to a different
/// fingerprint: declared order is part of what is sealed. A change that moves
/// either constant changes what every stored seal attests.
#[tokio::test]
async fn seal_fingerprint_computation_is_pinned() {
    let server = make_server();
    let (_, _, _, _, declared_order) = sealed(&server, wire_proposal()).await;
    assert_eq!(
        declared_order,
        "cf7eaf349a32e4adcc35d1cb31fefdbd275239357ad45c2d844da1d1b8516070"
    );
    let (_, _, _, _, other_order) = sealed(
        &server,
        with(
            wire_proposal(),
            serde_json::json!({"eval_set": r#"{"pins":["a"],"task_set":"zz"}"#}),
        ),
    )
    .await;
    assert_eq!(
        other_order,
        "d11ebe52c79bf2368942ac7035573b662649fab139e53e76256c6f9555a82bb8"
    );
}

/// EX-14: every refusal carries the kind the canonical contract assigns.
/// Before: both-or-neither headroom forms and a blank headroom criterion
/// were `failed_precondition`, though no change of state makes them valid.
#[tokio::test]
async fn malformed_seal_arguments_are_invalid_argument() {
    let server = make_server();
    let experiment = wire_propose(&server, wire_proposal()).await;
    let baseline = wire_variant(
        &server,
        serde_json::json!({"experiment_id": experiment, "genotype_config": "{}", "role": "baseline"}),
    )
    .await
    .expect("baseline")["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();
    let seal = |extra: serde_json::Value| {
        let server = &server;
        let arguments = with(
            serde_json::json!({"experiment_id": experiment, "baseline_variant_id": baseline}),
            extra,
        );
        async move {
            server
                .experiment_seal(Parameters(from_wire(arguments)))
                .await
                .expect_err("refused")
        }
    };
    let headroom =
        serde_json::json!({"design_family": "single_arm", "criterion": "c", "evidence": []});
    for extra in [
        serde_json::json!({}),
        serde_json::json!({"baseline_pass_rate": 0.5, "scientific_headroom": headroom}),
        serde_json::json!({"scientific_headroom":
            {"design_family": "single_arm", "criterion": " ", "evidence": []}}),
        serde_json::json!({"baseline_pass_rate": 1.2}),
    ] {
        let error = seal(extra.clone()).await;
        assert_eq!(
            error.kind,
            McpErrorKind::InvalidArgument,
            "{extra}: {error}"
        );
    }
    // State refusals stay failed_precondition: no fitness yet, and saturation.
    let unmeasured = seal(serde_json::json!({"baseline_pass_rate": 0.5})).await;
    assert_eq!(unmeasured.kind, McpErrorKind::FailedPrecondition);
    wire_fitness(
        &server,
        serde_json::json!({"experiment_id": experiment, "variant_id": baseline,
            "runs": ["zz-base"], "run_count": 1, "scores": "{}"}),
    )
    .await
    .expect("baseline fitness");
    let saturated = seal(serde_json::json!({"baseline_pass_rate": 1.0})).await;
    assert_eq!(saturated.kind, McpErrorKind::FailedPrecondition);
    assert!(
        saturated.message.contains("selection_record") && saturated.message.contains("design_void"),
        "{saturated}"
    );
}

/// S047-F01: Affirmative resolutions (`verdict: "selected"` or
/// `scientific_outcome` in `["corroborated", "evidence_of_practical_equivalence"]`)
/// require an active seal and recorded fitness/final-evaluation runs on the
/// selected arm, whereas negative/void early-termination paths stay open on
/// unsealed experiments.
#[tokio::test]
async fn affirmative_selection_requires_seal_and_recorded_runs_while_voids_stay_open() {
    let server = make_server();

    // 1) Unsealed experiment refuses corroborated / equivalence / selected.
    let unsealed_exp = wire_propose(&server, wire_proposal()).await;
    let unsealed_var = wire_variant(
        &server,
        serde_json::json!({"experiment_id": unsealed_exp, "genotype_config": "{}"}),
    )
    .await
    .expect("variant")["variant"]["id"]
        .as_str()
        .expect("id")
        .to_string();

    for payload in [
        serde_json::json!({"experiment_id": unsealed_exp, "scientific_outcome": "corroborated"}),
        serde_json::json!({"experiment_id": unsealed_exp, "scientific_outcome": "evidence_of_practical_equivalence"}),
        serde_json::json!({"experiment_id": unsealed_exp, "verdict": "selected", "selected_variant_id": unsealed_var}),
    ] {
        let err = wire_select(&server, payload.clone())
            .await
            .expect_err("unsealed affirmative selection must fail");
        assert_eq!(
            err.kind,
            McpErrorKind::FailedPrecondition,
            "{payload}: {err}"
        );
    }

    // Early-termination void / rejected paths still succeed on unsealed experiments.
    for outcome in ["design_void", "measurement_void", "inconclusive"] {
        let exp = wire_propose(&server, wire_proposal()).await;
        let ok = wire_select(
            &server,
            serde_json::json!({"experiment_id": exp, "scientific_outcome": outcome}),
        )
        .await
        .expect("unsealed void outcome remains open");
        assert_eq!(ok["status"], "resolved");
    }
    let rej_exp = wire_propose(&server, wire_proposal()).await;
    let ok_rej = wire_select(
        &server,
        serde_json::json!({
            "experiment_id": rej_exp,
            "scientific_outcome": "rejected",
            "reject_reasons": ["falsified before seal"]
        }),
    )
    .await
    .expect("unsealed scientific rejected remains open");
    assert_eq!(ok_rej["status"], "resolved");

    // 2) Sealed experiment still refuses selecting a challenger with 0 recorded runs.
    let (sealed_exp, _base, unmeasured_challenger, seal_id, _) =
        sealed(&server, wire_proposal()).await;
    let zero_runs = wire_select(
        &server,
        serde_json::json!({
            "experiment_id": sealed_exp,
            "verdict": "selected",
            "selected_variant_id": unmeasured_challenger,
        }),
    )
    .await
    .expect_err("unmeasured challenger cannot be selected");
    assert_eq!(zero_runs.kind, McpErrorKind::FailedPrecondition);

    // Once measured under the seal, selecting the challenger succeeds.
    wire_fitness(
        &server,
        serde_json::json!({
            "experiment_id": sealed_exp,
            "variant_id": unmeasured_challenger,
            "runs": ["zz-measured"],
            "run_count": 1,
            "scores": "{}",
            "seal_id": seal_id,
        }),
    )
    .await
    .expect("record challenger fitness");
    let resolved = wire_select(
        &server,
        serde_json::json!({
            "experiment_id": sealed_exp,
            "verdict": "selected",
            "selected_variant_id": unmeasured_challenger,
        }),
    )
    .await
    .expect("measured challenger on sealed experiment selects cleanly");
    assert_eq!(resolved["status"], "resolved");
}

/// A7 (`exp_a2be8e6e7445464585ad131f4519eed4`) task 4: `acn_disqualifier_void_refusal`.
///
/// expect: a disqualifier rubric with pinned authority (`deterministic`) is accepted,
/// fingerprinted into the seal, rejects unknown authority substitution, preserves
/// `declared_assumptions` on `fitness_record`, and voids selection cleanly when
/// triggered via `rejected`.
#[tokio::test]
async fn acn_disqualifier_void_refusal() {
    use hkask_experimentation::types::{
        RUBRIC_AUTHORITY_DETERMINISTIC, RUBRIC_AUTHORITY_PINNED_AI_JUDGE, RUBRIC_KIND_DISQUALIFIER,
    };

    let server = make_server();

    // Unknown authority substitution is refused before proposal.
    let mut bad = proposal("scientific_hypothesis");
    bad.rubrics.push(Rubric {
        id: "no_unattended_spend".to_string(),
        description: "Hard void if spend bypasses ApprovalPort::request_spend_approval".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::Contains {
            spec: "request_spend_approval".to_string(),
        },
        authority: Some("self_certified_agent".to_string()),
    });
    let err = server
        .experiment_propose(Parameters(bad))
        .await
        .expect_err("unknown rubric authority must be refused");
    assert!(err.to_string().contains("authority"), "{err}");

    // Valid pinned disqualifier + deterministic / pinned_ai_judge authorities succeed.
    let mut good = proposal("scientific_hypothesis");
    good.rubrics[0].authority = Some(RUBRIC_AUTHORITY_PINNED_AI_JUDGE.to_string());
    good.rubrics.push(Rubric {
        id: "no_unattended_spend".to_string(),
        description: "Hard void if spend bypasses ApprovalPort::request_spend_approval".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::Contains {
            spec: "request_spend_approval".to_string(),
        },
        authority: Some(RUBRIC_AUTHORITY_DETERMINISTIC.to_string()),
    });
    let proposed = invoke_tool!(server, experiment_propose, good);
    let exp_id = proposed["experiment"]["id"]
        .as_str()
        .expect("exp id")
        .to_string();

    let baseline =
        register_variant_with_role(&server, &exp_id, "baseline", None, Some("baseline")).await;
    let baseline_id = baseline["variant"]["id"]
        .as_str()
        .expect("variant id")
        .to_string();

    let fit = invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: exp_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["cargo_test_nostr_wallet_acn_spike:run1".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"disqualifier_triggered": true})),
            seal_id: None,
            declared_assumptions: vec![
                "loopback relay only; zero mainnet or real sats spend".to_string()
            ],
            kind: None,
        }
    );
    assert_eq!(
        fit["fitness"]["declared_assumptions"],
        serde_json::json!(["loopback relay only; zero mainnet or real sats spend"])
    );

    // Disqualifier void resolves as rejected and blocks subsequent selection.
    let rejected = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: Some("rejected".to_string()),
            scientific_outcome: None,
            selected_variant_id: None,
            reject_reasons: vec![
                "disqualifier no_unattended_spend triggered: payout voided".to_string()
            ],
            algedonic_reference: None,
            rubric_outcomes: Vec::new(),
        }
    );
    assert_eq!(rejected["status"], "resolved");

    let bypass_err = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: exp_id,
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: Some(baseline_id),
            reject_reasons: Vec::new(),
            algedonic_reference: None,
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect_err("voided experiment cannot be subsequently selected");
    assert!(
        bypass_err.to_string().contains("already resolved"),
        "{bypass_err}"
    );
}

/// Fish-papers PDCA-1 (ADOPT-2 + ADOPT-3):
/// 1) `kind: disqualifier` refuses `None` or `pinned_ai_judge` authority.
/// 2) Affirmative `selection_record` refuses omission of any declared disqualifier.
/// 3) Affirmative `selection_record` refuses any `triggered: true` disqualifier.
/// 4) Clearing all declared disqualifiers (`triggered: false`) succeeds and persists `rubric_outcomes`.
#[tokio::test]
async fn sealed_disqualifier_blocks_omission_and_trigger_and_rejects_ai_judge_authority() {
    use hkask_experimentation::types::{
        DisqualifierOutcome, RUBRIC_AUTHORITY_DETERMINISTIC, RUBRIC_AUTHORITY_PINNED_AI_JUDGE,
        RUBRIC_KIND_DISQUALIFIER,
    };

    let server = make_server();

    // ADOPT-3: disqualifier with pinned_ai_judge authority is refused.
    let mut ai_disq = proposal("skill");
    ai_disq.rubrics.push(Rubric {
        id: "no_goodhart_shortcut".to_string(),
        description: "hard void on test bypass".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::NotContains {
            spec: "BYPASS".to_string(),
        },
        authority: Some(RUBRIC_AUTHORITY_PINNED_AI_JUDGE.to_string()),
    });
    let err = server
        .experiment_propose(Parameters(ai_disq))
        .await
        .expect_err("pinned_ai_judge cannot authorize a disqualifier");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);

    // ADOPT-3: disqualifier with None authority is refused.
    let mut none_disq = proposal("skill");
    none_disq.rubrics.push(Rubric {
        id: "no_goodhart_shortcut".to_string(),
        description: "hard void on test bypass".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::NotContains {
            spec: "BYPASS".to_string(),
        },
        authority: None,
    });
    let err = server
        .experiment_propose(Parameters(none_disq))
        .await
        .expect_err("untagged disqualifier must be refused");
    assert_eq!(err.kind, McpErrorKind::InvalidArgument);

    // Valid deterministic disqualifier seals cleanly.
    let mut valid = proposal("skill");
    valid.rubrics.push(Rubric {
        id: "no_goodhart_shortcut".to_string(),
        description: "hard void on test bypass".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::NotContains {
            spec: "BYPASS".to_string(),
        },
        authority: Some(RUBRIC_AUTHORITY_DETERMINISTIC.to_string()),
    });
    let exp_id = invoke_tool!(server, experiment_propose, valid)["experiment"]["id"]
        .as_str()
        .expect("exp id")
        .to_string();
    let baseline_id = register_variant_with_role(
        &server,
        &exp_id,
        "baseline",
        None,
        Some("baseline"),
    )
    .await["variant"]["id"]
        .as_str()
        .expect("baseline id")
        .to_string();
    invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: exp_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["base-run-1".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.5})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );
    let seal_id = invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: exp_id.clone(),
            baseline_variant_id: baseline_id.clone(),
            baseline_pass_rate: Some(0.5),
            scientific_headroom: None,
        }
    )["seal"]["id"]
        .as_str()
        .expect("seal id")
        .to_string();
    let challenger_id =
        register_variant_with_role(&server, &exp_id, "challenger", None, Some("challenger")).await
            ["variant"]["id"]
            .as_str()
            .expect("challenger id")
            .to_string();
    invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: exp_id.clone(),
            variant_id: challenger_id.clone(),
            runs: vec!["chal-run-1".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.9})),
            seal_id: Some(seal_id),
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );

    // ADOPT-2: omitting rubric_outcomes refuses affirmative selection.
    let omitted_err = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: Some(challenger_id.clone()),
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic test".to_string()),
            rubric_outcomes: Vec::new(),
        }))
        .await
        .expect_err("omitted disqualifier outcome must block selection");
    assert_eq!(omitted_err.kind, McpErrorKind::FailedPrecondition);

    // ADOPT-2: triggered disqualifier refuses affirmative selection.
    let triggered_err = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: Some(challenger_id.clone()),
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic test".to_string()),
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "no_goodhart_shortcut".to_string(),
                triggered: true,
                evidence_ref: Some("chal-run-1".to_string()),
            }],
        }))
        .await
        .expect_err("triggered disqualifier must block selection");
    assert_eq!(triggered_err.kind, McpErrorKind::FailedPrecondition);

    // ADOPT-2: clearing every declared disqualifier succeeds and persists rubric_outcomes.
    let resolved = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: Some("selected".to_string()),
            scientific_outcome: None,
            selected_variant_id: Some(challenger_id),
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic 2026-11-26#1".to_string()),
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "no_goodhart_shortcut".to_string(),
                triggered: false,
                evidence_ref: Some("chal-run-1".to_string()),
            }],
        }
    );
    assert_eq!(resolved["status"], "resolved");
    assert_eq!(
        resolved["selection"]["rubric_outcomes"],
        serde_json::json!([{
            "rubric_id": "no_goodhart_shortcut",
            "triggered": false,
            "evidence_ref": "chal-run-1"
        }])
    );

    let lineage = invoke_tool!(
        server,
        lineage_read,
        LineageReadRequest {
            artifact_ref: exp_id,
        }
    );
    assert_eq!(
        lineage["selections"][0]["rubric_outcomes"][0]["rubric_id"],
        "no_goodhart_shortcut"
    );
    assert_eq!(
        lineage["selections"][0]["rubric_outcomes"][0]["triggered"],
        false
    );
}

/// Affirmative `selection_record` refuses:
/// 1) a cleared disqualifier outcome without `evidence_ref` (prevents bare self-report);
/// 2) a `named_human` disqualifier without `algedonic_reference` (binds authority to human review);
/// and succeeds once both `evidence_ref` and `algedonic_reference` are provided.
#[tokio::test]
async fn affirmative_selection_requires_disqualifier_evidence_ref_and_named_human_review() {
    use hkask_experimentation::types::{
        DisqualifierOutcome, RUBRIC_AUTHORITY_NAMED_HUMAN, RUBRIC_KIND_DISQUALIFIER,
    };

    let server = make_server();

    let mut req = proposal("scientific_hypothesis");
    req.rubrics.push(Rubric {
        id: "zero_unapproved_publishes".to_string(),
        description: "hard void if any unapproved publish occurred".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::NotContains {
            spec: "unapproved_publish".to_string(),
        },
        authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.to_string()),
    });
    let exp_id = invoke_tool!(server, experiment_propose, req)["experiment"]["id"]
        .as_str()
        .expect("exp id")
        .to_string();
    let baseline_id = register_variant_with_role(
        &server,
        &exp_id,
        "baseline",
        None,
        Some("baseline"),
    )
    .await["variant"]["id"]
        .as_str()
        .expect("baseline id")
        .to_string();
    invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: exp_id.clone(),
            variant_id: baseline_id.clone(),
            runs: vec!["probe-1".to_string()],
            run_count: 1,
            scores: AnyJsonValue(serde_json::json!({"ok": true})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );
    invoke_tool!(
        server,
        experiment_seal,
        ExperimentSealRequest {
            experiment_id: exp_id.clone(),
            baseline_variant_id: baseline_id,
            baseline_pass_rate: Some(0.5),
            scientific_headroom: None,
        }
    );

    // Bare triggered=false without evidence_ref is refused on affirmative resolution.
    let no_evidence_err = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: None,
            scientific_outcome: Some("corroborated".to_string()),
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic 2026-11-30#1".to_string()),
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "zero_unapproved_publishes".to_string(),
                triggered: false,
                evidence_ref: None,
            }],
        }))
        .await
        .expect_err("affirmative selection must refuse missing disqualifier evidence_ref");
    assert_eq!(no_evidence_err.kind, McpErrorKind::FailedPrecondition);
    assert!(
        no_evidence_err.to_string().contains("evidence_ref"),
        "{no_evidence_err}"
    );

    // Evidence provided, but named_human disqualifier without algedonic_reference is refused.
    let no_review_err = server
        .selection_record(Parameters(SelectionRecordRequest {
            experiment_id: exp_id.clone(),
            verdict: None,
            scientific_outcome: Some("corroborated".to_string()),
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: None,
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "zero_unapproved_publishes".to_string(),
                triggered: false,
                evidence_ref: Some("nostr-audit-log-2026-11-30".to_string()),
            }],
        }))
        .await
        .expect_err("named_human disqualifier must require algedonic_reference");
    assert_eq!(no_review_err.kind, McpErrorKind::FailedPrecondition);
    assert!(
        no_review_err.to_string().contains("algedonic_reference"),
        "{no_review_err}"
    );

    // Supplying both evidence_ref and algedonic_reference resolves cleanly.
    let resolved = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: exp_id,
            verdict: None,
            scientific_outcome: Some("corroborated".to_string()),
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: Some("algedonic 2026-11-30#1".to_string()),
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "zero_unapproved_publishes".to_string(),
                triggered: false,
                evidence_ref: Some("nostr-audit-log-2026-11-30".to_string()),
            }],
        }
    );
    assert_eq!(resolved["status"], "resolved");
}

/// Non-affirmative resolutions (`rejected`, `measurement_void`) on an experiment
/// with a `named_human` disqualifier remain open without `evidence_ref` or
/// `algedonic_reference`, so early/void terminations are never blocked.
#[tokio::test]
async fn non_affirmative_selection_with_named_human_disqualifier_stays_open() {
    use hkask_experimentation::types::{
        DisqualifierOutcome, RUBRIC_AUTHORITY_NAMED_HUMAN, RUBRIC_KIND_DISQUALIFIER,
    };

    let server = make_server();

    let mut req = proposal("scientific_hypothesis");
    req.rubrics.push(Rubric {
        id: "zero_unapproved_publishes".to_string(),
        description: "hard void if any unapproved publish occurred".to_string(),
        kind: RUBRIC_KIND_DISQUALIFIER.to_string(),
        verification: RubricVerification::NotContains {
            spec: "unapproved_publish".to_string(),
        },
        authority: Some(RUBRIC_AUTHORITY_NAMED_HUMAN.to_string()),
    });
    let exp_id = invoke_tool!(server, experiment_propose, req)["experiment"]["id"]
        .as_str()
        .expect("exp id")
        .to_string();

    let resolved = invoke_tool!(
        server,
        selection_record,
        SelectionRecordRequest {
            experiment_id: exp_id,
            verdict: None,
            scientific_outcome: Some("measurement_void".to_string()),
            selected_variant_id: None,
            reject_reasons: Vec::new(),
            algedonic_reference: None,
            rubric_outcomes: vec![DisqualifierOutcome {
                rubric_id: "zero_unapproved_publishes".to_string(),
                triggered: false,
                evidence_ref: None,
            }],
        }
    );
    assert_eq!(resolved["status"], "resolved");
}

#[tokio::test]
async fn dispatch_preview_binds_digest_and_scripted_replay_spends_once() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("experiment id")
        .to_string();
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let variant_id = baseline["variant"]["id"]
        .as_str()
        .expect("variant id")
        .to_string();

    let request = |dry_run: bool, approved_digest: Option<String>| ExperimentDispatchRequest {
        experiment_id: experiment_id.clone(),
        variant_id: variant_id.clone(),
        step_id: "step-1".to_string(),
        model: "OpenRouter/test-model".to_string(),
        messages: vec![DispatchMessage {
            role: "user".to_string(),
            content: "Reply with A".to_string(),
        }],
        temperature: None,
        top_p: None,
        run_count: Some(1),
        dry_run,
        approved_digest,
        scripted_reply: None,
    };

    let preview = invoke_tool!(server, experiment_dispatch, request(true, None));
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["dispatch_allowed"], true);
    assert_eq!(preview["budget"]["used_runs"], 0);
    let digest = preview["request_digest"]
        .as_str()
        .expect("digest")
        .to_string();
    // The approved envelope carries exactly the explicit inputs — no
    // workspace, memory, tools, or answer-key fields.
    let body = preview["body"].as_object().expect("body object");
    let mut keys = body.keys().map(String::as_str).collect::<Vec<_>>();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "destination",
            "messages",
            "model",
            "parameters",
            "run_count"
        ]
    );
    assert_eq!(preview["body"]["model"], "OpenRouter/test-model");
    assert_eq!(preview["body"]["messages"][0]["role"], "user");
    assert_eq!(preview["body"]["messages"][0]["content"], "Reply with A");
    let parameters = &preview["body"]["parameters"];
    assert!(
        (parameters["temperature"].as_f64().expect("temperature") - 0.6).abs() < 1e-6,
        "default temperature is the inference default: {parameters}"
    );
    assert!(
        (parameters["top_p"].as_f64().expect("top_p") - 0.85).abs() < 1e-6,
        "default top_p is the inference default: {parameters}"
    );

    let mut execute = request(false, Some(digest.clone()));
    execute.scripted_reply = Some("A".to_string());
    let dispatched = invoke_tool!(server, experiment_dispatch, execute);
    assert_eq!(dispatched["replayed"], false);
    assert_eq!(dispatched["receipt"]["status"], "success");
    assert_eq!(dispatched["receipt"]["mode"], "scripted");
    assert_eq!(dispatched["receipt"]["result_text"], "A");
    assert_eq!(dispatched["receipt"]["request_digest"], digest);
    // Scripted replies have no provider usage: the schema carries the keys,
    // and absence stays null/false rather than a fabricated zero.
    assert_eq!(
        dispatched["receipt"]["prompt_tokens"],
        serde_json::Value::Null
    );
    assert_eq!(
        dispatched["receipt"]["completion_tokens"],
        serde_json::Value::Null
    );
    assert_eq!(
        dispatched["receipt"]["total_tokens"],
        serde_json::Value::Null
    );
    assert_eq!(dispatched["receipt"]["usage_reported"], false);

    // Replaying the same step returns the existing receipt without a second spend.
    let mut replay = request(false, Some(digest.clone()));
    replay.scripted_reply = Some("A".to_string());
    let replayed = invoke_tool!(server, experiment_dispatch, replay);
    assert_eq!(replayed["replayed"], true);
    assert_eq!(replayed["receipt"]["id"], dispatched["receipt"]["id"]);

    let read = invoke_tool!(
        server,
        experiment_dispatch_receipt,
        DispatchReceiptReadRequest {
            experiment_id,
            variant_id,
            step_id: "step-1".to_string(),
        }
    );
    assert_eq!(read["receipt"]["id"], dispatched["receipt"]["id"]);
    assert_eq!(read["receipt"]["run_count"], 1);
}

#[tokio::test]
async fn lineage_review_exposes_enforcement_budget_components() {
    let server = make_server();
    let proposed = propose(&server, "skill").await;
    let experiment_id = proposed["experiment"]["id"]
        .as_str()
        .expect("experiment id")
        .to_string();
    let baseline =
        register_variant_with_role(&server, &experiment_id, "baseline", None, Some("baseline"))
            .await;
    let variant_id = baseline["variant"]["id"]
        .as_str()
        .expect("variant id")
        .to_string();

    let request = |dry_run: bool, approved_digest: Option<String>| ExperimentDispatchRequest {
        experiment_id: experiment_id.clone(),
        variant_id: variant_id.clone(),
        step_id: "budget-step".to_string(),
        model: "OpenRouter/test-model".to_string(),
        messages: vec![DispatchMessage {
            role: "user".to_string(),
            content: "Reply with A".to_string(),
        }],
        temperature: None,
        top_p: None,
        run_count: Some(2),
        dry_run,
        approved_digest,
        scripted_reply: None,
    };
    let preview = invoke_tool!(server, experiment_dispatch, request(true, None));
    let digest = preview["request_digest"]
        .as_str()
        .expect("digest")
        .to_string();
    let mut execute = request(false, Some(digest));
    execute.scripted_reply = Some("A".to_string());
    let dispatched = invoke_tool!(server, experiment_dispatch, execute);
    assert_eq!(dispatched["receipt"]["run_count"], 2);

    invoke_tool!(
        server,
        fitness_record,
        FitnessRecordRequest {
            experiment_id: experiment_id.clone(),
            variant_id: variant_id.clone(),
            runs: vec!["baseline report".to_string()],
            run_count: 3,
            scores: AnyJsonValue(serde_json::json!({"pass_rate": 0.5})),
            seal_id: None,
            declared_assumptions: Vec::new(),
            kind: None,
        }
    );

    let lineage = invoke_tool!(
        server,
        lineage_read,
        LineageReadRequest {
            artifact_ref: experiment_id.clone(),
        }
    );
    let budget = &lineage["review"]["budget"];
    assert_eq!(budget["max_runs"], 18);
    assert_eq!(budget["fitness_final_runs"], 3);
    assert_eq!(budget["dispatch_runs"], 2);
    assert_eq!(budget["recorded_runs"], 5);
    assert_eq!(budget["remaining_runs"], 13);
}
