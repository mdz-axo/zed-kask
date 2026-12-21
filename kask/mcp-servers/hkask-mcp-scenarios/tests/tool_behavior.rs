//! Tool-behavior contract tests for the scenarios MCP server.
//!
//! Drives the real `#[tool]` methods through their public `Parameters<T>`
//! seam, in-process, with in-memory and temporary file-backed stores. Covers the testing
//! standard minimum (docs/reference/mcp-servers/README.md §Testing standard):
//! happy path, invalid input, boundary/edge cases, and error-specificity.
//!
//! No network: persistence regressions use temporary files and deterministic
//! filesystem failures; other tools operate on caller-supplied inputs.

#![cfg(test)]

use hkask_mcp_scenarios::eqm::ScoreRationaleRequest;
use hkask_mcp_scenarios::equity_forecast::{
    BranchSpec, EquityForecastListRequest, EquityForecastPersistRequest,
    EquityForecastRecordRequest, ScenarioRiskRequest, StoredEquityForecast,
};
use hkask_mcp_scenarios::mcda::{
    CriterionType, McdaAlternative, McdaCriterion, WeightScoreRequest,
};
use hkask_mcp_scenarios::requests::{
    AssessRequest, BrainstormRequest, BuildEventsRequest, CalibrateRequest, CalibrationRequest,
    CrossValidateRequest, DeclareRequest, FrameDocumentRequest, FrameRequest, OutcomeEntry,
    PosteriorEvidenceEntry, PosteriorsRequest, ProjectDeleteRequest, ProjectGetRequest,
    ProjectListRequest, ProjectUpdateRequest, PropagateRequest, QuantifyRequest,
    ScenarioForecastListRequest, ScoreRequest, StatusRequest, SynthesizeRequest, TriageRequest,
    UpdateRequest,
};
use hkask_mcp_scenarios::types::{
    EarlyWarningIndicator, EventDependency, IndicatorStatus, Perspective, ScenarioEvent,
    ScenarioType, SubQuestion, TimeHorizon,
};
use hkask_mcp_scenarios::{ForecastStore, JournalStore, ProjectStore, ScenariosServer};
use hkask_mcp_test_support::{invoke_tool, parse_envelope};
use hkask_types::WebID;
use rmcp::handler::server::wrapper::Parameters;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

// The equity forecast store (ported from the companies server, Phase A P1)
// is in-memory in every behavior test: no test asserts on-disk equity
// persistence yet; None keeps the clean-slate state every test starts from.
fn equity_forecast_store() -> Arc<Mutex<JournalStore<StoredEquityForecast>>> {
    Arc::new(Mutex::new(JournalStore::new(None)))
}

/// Build a server backed by an empty in-memory store and empty caches — the
/// clean-slate state every test starts from.
fn before_cutoff() -> chrono::DateTime<chrono::Utc> {
    "2026-10-20T12:00:00Z".parse().expect("clock")
}
fn at_cutoff() -> chrono::DateTime<chrono::Utc> {
    "2026-10-20T12:00:01Z".parse().expect("clock")
}
fn clocked_store(path: Option<std::path::PathBuf>) -> ForecastStore {
    let mut store = ForecastStore::new(path);
    store.set_clock(at_cutoff);
    store
}
fn cutoffs(
    events: &[ScenarioEvent],
) -> std::collections::BTreeMap<String, chrono::DateTime<chrono::Utc>> {
    events
        .iter()
        .map(|e| {
            (
                e.id.clone(),
                e.deadline
                    .and_hms_opt(12, 0, 1)
                    .expect("cutoff time")
                    .and_utc(),
            )
        })
        .collect()
}
fn set_clock(server: &ScenariosServer, clock: fn() -> chrono::DateTime<chrono::Utc>) {
    server
        .forecast_store
        .lock()
        .expect("forecast store")
        .set_clock(clock);
}

fn make_server() -> ScenariosServer {
    let forecast_store = Arc::new(Mutex::new(clocked_store(None)));
    let project_store = Mutex::new(ProjectStore::new(None));
    ScenariosServer::new(
        WebID::new(),
        forecast_store,
        equity_forecast_store(),
        project_store,
        Arc::new(hkask_mcp_test_support::fixtures::noop_inference_port::NoopInferencePort),
    )
}

fn file_backed_server(path: &std::path::Path) -> ScenariosServer {
    ScenariosServer::new(
        WebID::new(),
        Arc::new(Mutex::new(clocked_store(Some(path.to_path_buf())))),
        equity_forecast_store(),
        Mutex::new(ProjectStore::new(None)),
        Arc::new(hkask_mcp_test_support::fixtures::noop_inference_port::NoopInferencePort),
    )
}

/// A server whose project store is file-backed at `path` — the restart
/// seam for the durable tree cache (PR-07).
fn project_backed_server(path: &std::path::Path) -> ScenariosServer {
    ScenariosServer::new(
        WebID::new(),
        Arc::new(Mutex::new(clocked_store(None))),
        equity_forecast_store(),
        Mutex::new(ProjectStore::new(Some(path.to_path_buf()))),
        Arc::new(hkask_mcp_test_support::fixtures::noop_inference_port::NoopInferencePort),
    )
}

/// The store key `scenario_score` derives for this fixture's single event
/// (`"{forecast_id}:{event_id}"`).
const REGRESSION_KEY: &str = "persistence-regression:event";

async fn declare(server: &ScenariosServer, forecast_id: &str, events: Vec<ScenarioEvent>) {
    set_clock(server, before_cutoff);
    server
        .scenario_declare(Parameters(DeclareRequest {
            forecast_id: forecast_id.into(),
            reviewed_marginals: None,
            resolution_at: cutoffs(&events),
            events,
            resolver: "test-source".into(),
        }))
        .await
        .expect("prospective declaration");
    set_clock(server, at_cutoff);
}

fn persistence_score_request(occurred: bool) -> ScoreRequest {
    ScoreRequest {
        forecast_id: "persistence-regression".to_string(),
        outcomes: vec![OutcomeEntry {
            event_id: "event".to_string(),
            occurred,
        }],
    }
}

/// An `AssessRequest` with every caller metric omitted — the form the
/// derivation tests start from, so every reported metric comes only from
/// the project's stored state.
fn assess_request_all_omitted(project_id: &str) -> AssessRequest {
    AssessRequest {
        project_id: project_id.to_string(),
        perspective_count: None,
        disagreement_score: None,
        event_count: None,
        events_with_dependencies: None,
        strategies_generated: None,
        strategies_implemented: None,
        learning_events: None,
        has_early_warning_indicators: None,
    }
}

/// The framing answers fixture shared by the frame_document tests — one
/// copy, not one per test (the ratchet's duplication gate caught the
/// duplicated literal).
fn framing_answers() -> serde_json::Value {
    serde_json::json!({
        "focal_question": "Will ACME's margin hold?",
        "decision_at_stake": "hold or hedge",
        "time_horizon": "strategic",
        "action_deadline": "2027-12-31",
        "in_scope": ["margins"],
        "out_of_scope": ["M&A"],
        "stakeholders": ["board"],
        "use_case": "investment_thesis",
        "success_criteria": ["clear thesis"],
        "constraints": ["no leverage"],
        "surfaced_assumptions": ["stable demand"],
        "exploration_prompts": ["what breaks the thesis?"],
    })
}

/// Parse the journal's newline-delimited entries into (key, record) pairs.
/// Panics on malformed lines so a torn journal fails the test loudly rather
/// than being silently accepted as the expected durable state.
fn parse_journal_entries(
    bytes: &[u8],
) -> Result<Vec<(String, serde_json::Value)>, Box<dyn std::error::Error>> {
    let mut entries = Vec::new();
    for line in std::str::from_utf8(bytes)?.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let entry: serde_json::Value = serde_json::from_str(line)?;
        let records = entry["records"]
            .as_array()
            .unwrap_or_else(|| panic!("journal entry must carry records, got: {entry}"));
        for item in records {
            let pair = item
                .as_array()
                .unwrap_or_else(|| panic!("journal record must be a 2-tuple, got: {item}"));
            let key = pair[0]
                .as_str()
                .unwrap_or_else(|| panic!("journal record must carry a key, got: {item}"))
                .to_string();
            entries.push((key, pair[1].clone()));
        }
    }
    Ok(entries)
}

/// Assert the recovered store holds exactly the journal's final record:
/// one resolved forecast (probability 0.9, outcome false) with Brier
/// (0.9 - 0)^2 — never a duplicate, the stale snapshot's version, or the
/// journal's pending first entry.
fn assert_recovered_final_record(status: &serde_json::Value) {
    assert_eq!(status["pipeline"]["forecast_count"], 1);
    assert_eq!(status["pipeline"]["resolved_count"], 1);
    assert_eq!(status["pipeline"]["pending_count"], 0);
    let brier = status["pipeline"]["overall_brier"]
        .as_f64()
        .expect("recovered resolved record must be Brier-scored");
    assert!(
        (brier - 0.81).abs() < 1e-9,
        "Brier must be (0.9 - 0)^2, got {brier}"
    );
    let recent = &status["pipeline"]["recent_forecasts"][0];
    assert_eq!(recent["forecast_id"], "persistence-regression");
    assert_eq!(recent["event_id"], "event");
    assert_eq!(recent["probability"], 0.9);
    assert_eq!(recent["outcome"], false);
}

/// expect: "A failed snapshot must not erase my scored forecast." [P1]
/// pre: journal append succeeds but snapshot publication is blocked.
/// post: the journal recovers the complete resolved record after reopening.
#[tokio::test]
async fn snapshot_failure_preserves_journal_for_recovery() -> Result<(), Box<dyn std::error::Error>>
{
    let directory = tempfile::tempdir()?;
    let snapshot_path = directory.path().join("forecasts.json");
    let journal_path = snapshot_path.with_extension("json.journal");
    let server = file_backed_server(&snapshot_path);
    declare(
        &server,
        "persistence-regression",
        vec![independent_event("event", "durable event", 0.9)],
    )
    .await;
    // A directory at the destination rejects both direct writes and atomic
    // replacement, independently of the test runner's filesystem privileges.
    std::fs::create_dir(&snapshot_path)?;
    let result = server
        .scenario_score(Parameters(persistence_score_request(false)))
        .await;
    assert!(result.is_err(), "persistence failure must reach the caller");
    // The retained journal must be the complete two-entry history for the
    // scored record — the pending insert followed by the resolved update —
    // not merely a non-empty file.
    let entries = parse_journal_entries(&std::fs::read(&journal_path)?)?;
    assert_eq!(entries.len(), 2, "journal must retain insert + resolution");
    assert_eq!(entries[0].0, REGRESSION_KEY);
    assert_eq!(entries[0].1["probability"], 0.9);
    assert_eq!(entries[0].1["outcome"], serde_json::Value::Null);
    assert_eq!(entries[1].0, REGRESSION_KEY);
    assert_eq!(entries[1].1["probability"], 0.9);
    assert_eq!(entries[1].1["outcome"], false);
    assert!(
        entries[1].1["resolved_at"].is_string(),
        "the journaled resolution must carry its resolution date"
    );
    // The failed publication must clean up its temporary snapshot file.
    let residue: Vec<String> = std::fs::read_dir(directory.path())?
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(".tmp"))
        .collect();
    assert!(
        residue.is_empty(),
        "failed publication left residue: {residue:?}"
    );
    std::fs::remove_dir(&snapshot_path)?;

    // Recovery must be observable through the read seam BEFORE any retry:
    // a re-score would repair a broken replay and hide the regression.
    let recovered = file_backed_server(&snapshot_path);
    let status = parse_envelope(
        &recovered
            .scenario_status(Parameters(StatusRequest {}))
            .await?,
    );
    assert_recovered_final_record(&status);

    // With the blockage cleared, the retry must succeed, publish a snapshot,
    // and only then clear the journal.
    recovered
        .scenario_score(Parameters(persistence_score_request(false)))
        .await?;
    assert!(std::fs::read(&journal_path)?.is_empty());
    let snapshot: serde_json::Value = serde_json::from_slice(&std::fs::read(&snapshot_path)?)?;
    assert_eq!(snapshot[REGRESSION_KEY]["outcome"], false);
    assert_eq!(snapshot[REGRESSION_KEY]["probability"], 0.9);
    let reopened = file_backed_server(&snapshot_path);
    let status = parse_envelope(
        &reopened
            .scenario_status(Parameters(StatusRequest {}))
            .await?,
    );
    assert_eq!(status["pipeline"]["forecast_count"], 1);
    assert_eq!(status["pipeline"]["pending_count"], 0);
    Ok(())
}

/// expect: "A published snapshot with its uncleared journal must recover my
/// forecast exactly once, with the journal's last write winning." [P1]
/// pre: a snapshot is published and the process dies before journal
/// truncation — reproduced by restoring the pre-truncation journal bytes
/// over a published snapshot whose overlapping record carries different
/// values, so a skipped or wrong-order replay is detectable.
/// post: reopening yields exactly one record matching the journal's final
/// entry — never the stale snapshot version, the pending first entry, or a
/// duplicate.
#[tokio::test]
async fn snapshot_with_uncleared_journal_recovers_exactly_once()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let snapshot_path = directory.path().join("forecasts.json");
    let journal_path = snapshot_path.with_extension("json.journal");
    // Force a failed publication to obtain production-written journal
    // entries (probability 0.9, resolved false) that truncation would
    // otherwise discard.
    let server = file_backed_server(&snapshot_path);
    declare(
        &server,
        "persistence-regression",
        vec![independent_event("event", "durable event", 0.9)],
    )
    .await;
    std::fs::create_dir(&snapshot_path)?;
    assert!(
        server
            .scenario_score(Parameters(persistence_score_request(false)))
            .await
            .is_err()
    );
    let retained_journal = std::fs::read(&journal_path)?;
    std::fs::remove_dir(&snapshot_path)?;

    // Publish a snapshot holding a DIFFERENT version of the same record
    // (probability 0.3, resolved true). The journal is removed first so the
    // publisher starts from an empty store — `scenario_score` never rewrites
    // the probability of a record it already holds.
    std::fs::remove_file(&journal_path)?;
    let publisher = file_backed_server(&snapshot_path);
    declare(
        &publisher,
        "persistence-regression",
        vec![independent_event("event", "durable event", 0.3)],
    )
    .await;
    publisher
        .scenario_score(Parameters(persistence_score_request(true)))
        .await?;
    assert!(
        std::fs::read(&journal_path)?.is_empty(),
        "successful publication must clear the journal"
    );
    let snapshot: serde_json::Value = serde_json::from_slice(&std::fs::read(&snapshot_path)?)?;
    assert_eq!(snapshot[REGRESSION_KEY]["probability"], 0.3);
    assert_eq!(snapshot[REGRESSION_KEY]["outcome"], true);
    // Simulate the crash window: the journal from before the publication is
    // still present next to the newly published snapshot.
    std::fs::write(&journal_path, &retained_journal)?;

    // Reopen: the journal's last entry (probability 0.9, outcome false) must
    // win over the snapshot without duplicating the record.
    let reopened = file_backed_server(&snapshot_path);
    let status = parse_envelope(
        &reopened
            .scenario_status(Parameters(StatusRequest {}))
            .await?,
    );
    assert_recovered_final_record(&status);
    Ok(())
}

/// expect: "A journal failure cannot be reported as a saved forecast." [P1]
/// pre: journal append is blocked, while the snapshot destination is writable.
/// post: the tool errors without publishing or admitting an unsaved record.
#[tokio::test]
async fn journal_failure_is_surfaced_before_memory_changes()
-> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let snapshot_path = directory.path().join("forecasts.json");
    let server = file_backed_server(&snapshot_path);
    std::fs::create_dir(snapshot_path.with_extension("json.journal"))?;
    set_clock(&server, before_cutoff);
    let result = server
        .scenario_declare(Parameters(DeclareRequest {
            forecast_id: "persistence-regression".into(),
            reviewed_marginals: None,
            resolution_at: cutoffs(&[independent_event("event", "durable event", 0.9)]),
            events: vec![independent_event("event", "durable event", 0.9)],
            resolver: "test-source".into(),
        }))
        .await;
    assert!(result.is_err(), "journal failure must reach the caller");
    let status = parse_envelope(&server.scenario_status(Parameters(StatusRequest {})).await?);
    assert_eq!(status["pipeline"]["forecast_count"], 0);
    assert!(!snapshot_path.exists());
    Ok(())
}

/// A minimal valid independent event (no dependencies, no sub-questions) with a
/// caller-chosen probability. Used as the quantification input fixture.
fn independent_event(identifier: &str, name: &str, probability: f64) -> ScenarioEvent {
    ScenarioEvent {
        id: identifier.to_string(),
        name: name.to_string(),
        question: format!("Will {name} occur by 2027-12-31?"),
        deadline: before_cutoff().date_naive(),
        time_horizon: TimeHorizon::Strategic,
        scenario_type: ScenarioType::StrategicDecision,
        subject: "ACME".to_string(),
        probability,
        basis: None,
        depends_on: vec![],
        sub_questions: vec![],
        base_rate: None,
        reference_class: None,
        update_count: 0,
    }
}

// ── Happy path ───────────────────────────────────────────────────────────────

/// `scenario_status` on a fresh server reports an empty pipeline: zero
/// forecasts, no cached tree, and an empty recent-forecasts list. A non-empty
/// `ontology` anchor confirms the semantic-span wiring is intact.
#[tokio::test]
async fn scenario_status_reports_empty_state() {
    let server = make_server();
    let parsed = invoke_tool!(server, scenario_status, StatusRequest {});

    let pipeline = parsed
        .get("pipeline")
        .unwrap_or_else(|| panic!("status must carry a pipeline object, got: {parsed}"));
    assert_eq!(
        pipeline["forecast_count"].as_u64(),
        Some(0),
        "a fresh store holds no forecasts"
    );
    assert_eq!(
        pipeline["pending_count"].as_u64(),
        Some(0),
        "with no forecasts none can be pending"
    );
    assert!(
        pipeline["recent_forecasts"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "recent_forecasts must be an empty array, got: {parsed}"
    );
    assert!(
        parsed.get("event_tree").is_some_and(|tree| tree.is_null()),
        "no tree has been quantified yet, so event_tree must be null, got: {parsed}"
    );
    assert!(
        parsed.get("ontology").is_some(),
        "the ontology anchor must be present on status output"
    );
}

/// `scenario_quantify` on a single independent event resolves its marginal to
/// the intrinsic prior and sets the joint probability equal to it (a one-node
/// tree's joint is just the root's probability).
#[tokio::test]
async fn scenario_quantify_resolves_single_independent_event() {
    let server = make_server();
    let event = independent_event("evt-1", "ACME launches product X", 0.3);
    let parsed = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![event],
            project_id: None,
        }
    );

    assert_eq!(
        parsed["event_count"].as_u64(),
        Some(1),
        "a single-event tree has one node"
    );
    assert!(
        (parsed["joint_probability"].as_f64().unwrap_or(-1.0) - 0.3).abs() < 1e-9,
        "joint probability of a one-node tree equals the root prior, got: {parsed}"
    );
    let node = parsed["nodes"]
        .as_array()
        .and_then(|nodes| nodes.first())
        .unwrap_or_else(|| panic!("nodes array must be non-empty, got: {parsed}"));
    assert!(
        (node["marginal_probability"].as_f64().unwrap_or(-1.0) - 0.3).abs() < 1e-9,
        "the root's marginal equals its prior with no parents, got: {parsed}"
    );
    // Quantifying stores the tree so a subsequent status reflects it.
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert!(
        status.get("event_tree").is_some_and(|tree| !tree.is_null()),
        "scenario_quantify must store the tree scenario_status shows, got: {status}"
    );
}

/// A dependent event's certainty tier is read from its tree marginal, not
/// its standalone prior: the read models must agree with the graph widget
/// and `scenario_recompute_posteriors`, which all tier the marginal.
#[tokio::test]
async fn scenario_read_models_tier_dependent_events_by_marginal() {
    let server = make_server();
    let parent = independent_event("parent", "Parent occurs", 0.9);
    let mut child = independent_event("child", "Child occurs", 0.1);
    child.depends_on = vec![EventDependency {
        parent_event_ids: vec!["parent".to_string()],
        // P(child | not parent) = 0.1, P(child | parent) = 0.9.
        conditionals: vec![0.1, 0.9],
    }];
    let parsed = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![parent, child],
            project_id: None,
        }
    );
    // Marginal = 0.9*0.9 + 0.1*0.1 = 0.82 → proximate, while the 0.1
    // standalone prior would read as possible.
    let node = parsed["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|n| n["id"] == "child"))
        .unwrap_or_else(|| panic!("child node must be present, got: {parsed}"));
    assert_eq!(
        node["certainty_tier"].as_str(),
        Some("proximate"),
        "quantify must tier the marginal, got: {parsed}"
    );

    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    let status_node = status["event_tree"]["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|n| n["id"] == "child"))
        .unwrap_or_else(|| panic!("status tree must carry the child, got: {status}"));
    assert_eq!(
        status_node["certainty_tier"].as_str(),
        Some("proximate"),
        "status must tier the marginal, got: {status}"
    );
}

/// `scenario_triage` classifies a well-specified question (deadline, reference
/// class, clear resolution, enough words) as well_specified and forecastable —
/// the top of the Goldilocks triage band.
#[tokio::test]
async fn scenario_triage_classifies_fully_specified_question_as_well_specified() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_triage,
        TriageRequest {
            question: "Will ACME reach $10B revenue by end of 2027?".to_string(),
            has_deadline: Some(true),
            has_reference_class: Some(true),
            has_resolution_criteria: Some(true),
        }
    );

    assert_eq!(
        parsed["difficulty"].as_str(),
        Some("well_specified"),
        "a fully-specified question is well_specified, got: {parsed}"
    );
    assert_eq!(
        parsed["is_forecastable"].as_bool(),
        Some(true),
        "a well_specified question is forecastable"
    );
    assert_eq!(
        parsed["scores"]["overall"]
            .as_f64()
            .map(|score| score >= 0.7),
        Some(true),
        "overall score must clear the OVERALL_STRONG threshold, got: {parsed}"
    );
}

// ── Boundary / edge cases ────────────────────────────────────────────────────

/// `scenario_triage` with no deadline, no reference class, and a terse question
/// falls below the goldilocks floor into needs_refinement and is not
/// forecastable — the bottom of the triage band.
#[tokio::test]
async fn scenario_triage_classifies_vague_question_as_needs_refinement() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_triage,
        TriageRequest {
            question: "What about the economy?".to_string(),
            has_deadline: Some(false),
            has_reference_class: Some(false),
            has_resolution_criteria: Some(false),
        }
    );

    assert_eq!(
        parsed["difficulty"].as_str(),
        Some("needs_refinement"),
        "an under-specified question is needs_refinement, got: {parsed}"
    );
    assert_eq!(
        parsed["is_forecastable"].as_bool(),
        Some(false),
        "a needs_refinement question is not forecastable"
    );
}

// ── Slice 1 fidelity pins (PR-03/04/06/12/14) ──────

/// PR-03: the Phase-5 calibration evidence is scoped to the project's
/// subject — a multi-subject store must not leak other projects'
/// forecasts into the assessment. The projects are created by
/// `scenario_frame_document` (PR-01); their ids default to their subjects.
#[tokio::test]
async fn scenario_assess_calibration_curve_is_subject_scoped() {
    let server = make_server();
    // Two projects (one per subject), one resolved forecast each.
    for subject in ["alpha", "beta"] {
        server
            .scenario_frame_document(Parameters(FrameDocumentRequest {
                subject: subject.to_string(),
                project_id: None,
                answers: serde_json::from_value(serde_json::json!({
                    "focal_question": format!("What is next for {subject}?")
                }))
                .expect("valid framing answers"),
            }))
            .await
            .expect("frame_document ok");
        let mut event = independent_event("evt", "durable event", 0.9);
        event.subject = subject.to_string();
        let occurred = subject == "alpha";
        declare(&server, &format!("scope-{subject}"), vec![event.clone()]).await;
        server
            .scenario_score(Parameters(ScoreRequest {
                forecast_id: format!("scope-{subject}"),
                outcomes: vec![OutcomeEntry {
                    event_id: "evt".to_string(),
                    occurred,
                }],
            }))
            .await
            .expect("score ok");
    }
    let parsed = invoke_tool!(server, scenario_assess, assess_request_all_omitted("alpha"));
    assert_eq!(
        parsed["calibration"]["resolved_forecasts"].as_u64(),
        Some(1),
        "the assessment curve must count only the assessed project's subject records, got: {parsed}"
    );
}

/// PR-06: the brainstorm default research string must not instruct agents to
/// call `scenario_research` — a tool that no longer exists on the surface.
#[tokio::test]
async fn scenario_brainstorm_default_context_never_names_removed_scenario_research() {
    let server = make_server();
    let output = server
        .scenario_brainstorm(Parameters(BrainstormRequest {
            subject: "ACME".to_string(),
            time_horizon: None,
            research_context: None,
            personas: None,
            start_round: None,
        }))
        .await
        .expect("tool ok");
    assert!(
        !output.contains("scenario_research"),
        "the default research string must not name the removed scenario_research tool, got: {output}"
    );
}

/// Caller-supplied trees are valid without preceding scenario-tool calls.
#[tokio::test]
async fn scenario_quantify_called_cold_emits_no_sequence_note() {
    let server = make_server();
    let event = independent_event("evt-cold", "cold entry event", 0.4);
    let parsed = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![event],
            project_id: None,
        }
    );
    assert!(
        parsed.get("sequence_note").is_none(),
        "a cold quantify with a caller-supplied tree is a legitimate entry — no advisory, got: {parsed}"
    );
}

/// PR-14: the tree-node certainty field is named for what it measures —
/// |P − 0.5| × 2 is a certainty distance (1 = most certain). The old
/// `variance_contribution` misnomer is deleted, not aliased.
#[tokio::test]
async fn scenario_quantify_emits_certainty_distance_not_variance_contribution() {
    let server = make_server();
    let event = independent_event("evt-cd", "certainty distance event", 0.9);
    let parsed = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![event],
            project_id: None,
        }
    );
    let node = &parsed["nodes"][0];
    let distance = node["certainty_distance"]
        .as_f64()
        .unwrap_or_else(|| panic!("the node carries certainty_distance, got: {parsed}"));
    assert!(
        (distance - 0.8).abs() < 1e-9,
        "|0.9 − 0.5| × 2 = 0.8 — the value is unchanged, only the name, got {distance}"
    );
    assert!(
        node.get("variance_contribution").is_none(),
        "the old misnomer is deleted, not aliased, got: {parsed}"
    );
}

// ── Invalid input + error-specificity ────────────────────────────────────────

/// `scenario_quantify` with no events returns a structured `invalid_argument`
/// error whose message names the defect ("no events"). Error-specificity: the
/// kind distinguishes a caller-input defect from an internal failure.
#[tokio::test]
async fn scenario_quantify_rejects_empty_events_as_invalid_argument() {
    let server = make_server();
    let error = server
        .scenario_quantify(Parameters(QuantifyRequest {
            events: vec![],
            project_id: None,
        }))
        .await
        .expect_err("empty events must be rejected");
    assert!(
        matches!(error.kind, hkask_types::McpErrorKind::InvalidArgument),
        "missing input is a caller defect, not an internal error, got: {error:?}"
    );
    assert!(
        error.message.contains("no events"),
        "the error message must name the defect, got: {error:?}"
    );
}

/// `scenario_quantify` with an out-of-range probability returns an
/// `invalid_argument` error whose message identifies the offending event and
/// the bad value. This is the error-specificity check: a generic "bad input"
/// message would not let a caller locate the failing event.
#[tokio::test]
async fn scenario_quantify_rejects_out_of_range_probability_as_invalid_argument() {
    let server = make_server();
    let event = independent_event("evt-bad", "impossible event", 1.5);
    let error = server
        .scenario_quantify(Parameters(QuantifyRequest {
            events: vec![event],
            project_id: None,
        }))
        .await
        .expect_err("an out-of-range probability must be rejected");
    assert!(
        matches!(error.kind, hkask_types::McpErrorKind::InvalidArgument),
        "an invalid probability is a caller-input defect, got: {error:?}"
    );
    assert!(
        error.message.contains("impossible event"),
        "the error must name the offending event, got: {error:?}"
    );
    assert!(
        error.message.contains("not in [0, 1]"),
        "the error must state the probability constraint, got: {error:?}"
    );
}

// Historical fitting remains available in the pure math crate, but is not
// automatically applied to later forecasts without prospective evidence.
#[tokio::test]
async fn scenario_calibrate_withholds_unsupported_historical_correction() {
    let server = make_server();
    let events: Vec<_> = (0..5)
        .map(|i| independent_event(&format!("history-{i}"), "history", 0.8))
        .collect();
    let outcomes = events
        .iter()
        .map(|event| OutcomeEntry {
            event_id: event.id.clone(),
            occurred: true,
        })
        .collect();
    declare(&server, "history", events.clone()).await;
    server
        .scenario_score(Parameters(ScoreRequest {
            forecast_id: "history".into(),
            outcomes,
        }))
        .await
        .expect("resolved history");
    let body = invoke_tool!(
        server,
        scenario_calibrate,
        CalibrateRequest {
            question: "Model estimate".into(),
            sub_questions: vec![SubQuestion {
                question: "Evidence".into(),
                estimate: 0.8,
                confidence: 0.9,
            }],
            outside_view: None,
        }
    );
    assert!(
        body["adjustment_status"]
            .as_str()
            .expect("withheld reason")
            .contains("withheld")
    );
    assert!(body.get("isotonic_calibrated_probability").is_none());
    assert!(body.get("calibration_adjusted_probability").is_none());
    assert_eq!(
        body["fermi_estimate"], 0.8,
        "history does not correct the estimate"
    );
    assert!(body["outside_view"].is_null());
    assert!(body.get("calibrated_probability").is_none());
    assert!(body.get("confidence").is_none());
}

// ── scenario_assess unreported-metrics contract ─────────────────────────────

/// `scenario_assess` with every caller metric omitted must not fabricate
/// measurements: the phases whose scores depend on metrics that are
/// neither supplied nor derivable from the project record are withheld as
/// insufficient data (null score + a gap naming the missing metric), the
/// output names every such metric, and the overall score averages only the
/// reported phases. An unreported metric is not a zero. Preparation is
/// scored from the project's framing document (PR-01) — reported even
/// with every caller metric omitted.
#[tokio::test]
async fn scenario_assess_unreported_metrics_withhold_dependent_phases() {
    let server = make_server();
    // The project exists with a framing document but no quantified tree:
    // event/dependency counts are not derivable, and the framing scores
    // Preparation directly.
    server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".to_string(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "focal_question": "What should we watch at ACME over the next year?"
            }))
            .expect("valid framing answers"),
        }))
        .await
        .expect("frame_document ok");
    let parsed = invoke_tool!(server, scenario_assess, assess_request_all_omitted("ACME"));

    // Every metric that is neither supplied nor derivable is named — six
    // of the seven (perspective_count is not required: the framing
    // document scores Preparation).
    let unreported: Vec<String> = parsed["unreported_metrics"]
        .as_array()
        .unwrap_or_else(|| panic!("assessment must carry unreported_metrics, got: {parsed}"))
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    for metric in [
        "disagreement_score",
        "event_count",
        "events_with_dependencies",
        "strategies_generated",
        "strategies_implemented",
        "has_early_warning_indicators",
    ] {
        assert!(
            unreported.contains(&metric.to_string()),
            "unreported_metrics must name {metric}, got: {unreported:?}"
        );
    }
    assert_eq!(
        unreported.len(),
        6,
        "exactly the six non-derivable metrics were omitted, got: {unreported:?}"
    );

    // Preparation is scored from the framing document — reported, not
    // withheld, even with every caller metric omitted.
    assert!(
        parsed["phases"]["preparation"]["score"].is_number(),
        "preparation scores from the framing document, got: {parsed}"
    );

    // Phases 2-4 depend on the unreported metrics: their scores are
    // withheld (null), never zero-derived, and their gaps name the
    // missing metrics.
    let withheld = [
        ("exploration", &["event_count", "disagreement_score"][..]),
        (
            "development",
            &["event_count", "events_with_dependencies"][..],
        ),
        (
            "implementation",
            &[
                "strategies_generated",
                "strategies_implemented",
                "has_early_warning_indicators",
            ][..],
        ),
    ];
    for (phase, missing) in withheld {
        assert_eq!(
            parsed["phases"][phase]["score"],
            serde_json::Value::Null,
            "{phase} depends on unreported metrics — its score must be null (insufficient data), not zero-derived, got: {parsed}"
        );
        let gaps = parsed["phases"][phase]["gaps"]
            .as_array()
            .unwrap_or_else(|| panic!("{phase} must carry gaps, got: {parsed}"))
            .iter()
            .filter_map(|g| g.as_str())
            .collect::<String>();
        assert!(
            gaps.contains("insufficient data"),
            "{phase} gap must say insufficient data, got: {gaps}"
        );
        for metric in missing {
            assert!(
                gaps.contains(metric),
                "{phase} gap must name {metric}, got: {gaps}"
            );
        }
    }

    // The overall score averages only the reported phases (preparation
    // from the framing document, project_assessment from learning events
    // + calibration) — never the zero-derived average of withheld phases.
    assert!(
        parsed["overall_score"].is_number(),
        "overall must average only the reported phases, got: {parsed}"
    );
}

// ── Slice 5 posterior-tool pins (PR-08) ──────────

#[tokio::test]
async fn scenario_recompute_posteriors_matches_finite_bayes() {
    let server = make_server();
    let root = independent_event("evt-a", "root event", 0.5);
    let mut child = independent_event("evt-b", "child event", 0.5);
    child.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-a".to_owned()],
        conditionals: vec![0.2, 0.8],
    }];
    for (observed, expected) in [(Some(true), 0.8), (Some(false), 0.2), (None, 0.5)] {
        let evidence = observed
            .map(|occurred| PosteriorEvidenceEntry {
                event_id: "evt-b".to_owned(),
                occurred: Some(occurred),
                observed_probability: None,
                likelihood_ratio: None,
            })
            .into_iter()
            .collect();
        let parsed = invoke_tool!(
            server,
            scenario_recompute_posteriors,
            PosteriorsRequest {
                events: vec![root.clone(), child.clone()],
                evidence,
                persist: None,
                project_id: None,
            }
        );
        let a = parsed["nodes"]
            .as_array()
            .expect("node array")
            .iter()
            .find(|node| node["id"] == "evt-a")
            .expect("root present");
        let actual = a["posterior_probability"].as_f64().expect("numeric root");
        assert!(
            (actual - expected).abs() < 1e-12,
            "observed {observed:?}, got {parsed}"
        );
        assert_eq!(parsed["method"], "polytree_backward_inference");
        assert!(parsed["note"].is_null());
    }
}

/// F092: recompute updates node marginals; the persisted joint is derived
/// state and must be recomputed from those updated nodes, not left stale.
#[tokio::test]
async fn scenario_recompute_posteriors_saves_a_coherent_tree_to_the_named_project() {
    let server = make_server();
    for project_id in ["selected", "sibling"] {
        invoke_tool!(
            server,
            scenario_frame_document,
            FrameDocumentRequest {
                subject: "ACME".into(),
                project_id: Some(project_id.into()),
                answers: serde_json::from_value(serde_json::json!({})).expect("valid framing"),
            }
        );
    }
    let event = independent_event("evt-a", "root event", 0.5);
    let mut child = independent_event("evt-b", "child event", 0.5);
    child.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-a".into()],
        conditionals: vec![0.25, 0.75],
    }];
    let events = vec![event, child];
    let request = |persist| PosteriorsRequest {
        events: events.clone(),
        evidence: vec![PosteriorEvidenceEntry {
            event_id: "evt-a".to_owned(),
            occurred: Some(true),
            observed_probability: None,
            likelihood_ratio: None,
        }],
        persist: Some(persist),
        project_id: Some("selected".into()),
    };
    let preview = invoke_tool!(server, scenario_recompute_posteriors, request(false));
    let parsed = invoke_tool!(server, scenario_recompute_posteriors, request(true));
    assert_eq!(preview["nodes"], parsed["nodes"]);
    assert_eq!(parsed["nodes"][0]["posterior_probability"], 1.0);

    let project = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "selected".into(),
        }
    );
    let sibling = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "sibling".into()
        }
    );
    assert!(sibling["last_tree"].is_null());
    assert_eq!(parsed["nodes"][1]["posterior_probability"], 0.75);
    assert_eq!(project["last_tree"]["joint_probability"], 0.75, "{project}");
    assert_eq!(
        project["last_tree"]["nodes"][0]["marginal_probability"], 1.0,
        "{project}"
    );
}

#[tokio::test]
async fn dependent_evidence_is_inspectable_but_cannot_replace_a_project_tree() {
    let server = make_server();
    let root = independent_event("root", "root event", 0.5);
    let mut leaf = independent_event("leaf", "leaf event", 0.5);
    leaf.depends_on = vec![EventDependency {
        parent_event_ids: vec!["root".into()],
        conditionals: vec![0.2, 0.8],
    }];
    let events = vec![root, leaf];
    let request = |persist| PosteriorsRequest {
        events: events.clone(),
        evidence: vec![PosteriorEvidenceEntry {
            event_id: "leaf".into(),
            occurred: Some(true),
            observed_probability: None,
            likelihood_ratio: None,
        }],
        persist: Some(persist),
        project_id: None,
    };
    let result = invoke_tool!(server, scenario_recompute_posteriors, request(false));
    assert_eq!(result["nodes"][1]["posterior_probability"], 1.0);
    let error = server
        .scenario_recompute_posteriors(Parameters(request(true)))
        .await
        .expect_err("dependent evidence cannot replace the model");
    assert!(error.message.contains("persist=false"));
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert!(status["event_tree"].is_null());
}

#[tokio::test]
async fn scenario_recompute_posteriors_surfaces_impossible_evidence() {
    let server = make_server();
    let error = server
        .scenario_recompute_posteriors(Parameters(PosteriorsRequest {
            events: vec![independent_event("evt-a", "impossible event", 0.0)],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "evt-a".to_owned(),
                occurred: Some(true),
                observed_probability: None,
                likelihood_ratio: None,
            }],
            persist: None,
            project_id: None,
        }))
        .await
        .expect_err("zero-support observations cannot become probabilities");
    assert!(
        matches!(error.kind, hkask_types::McpErrorKind::InvalidArgument),
        "got {error:?}"
    );
    assert!(error.to_string().contains("evidence"), "got {error}");
}

/// PR-08 parity: the tool reproduces the shared engine's backward
/// inference with an independent numeric oracle. For a 0.5 → b [0.1, 0.6]
/// → c [0.2, 0.7], fixing P(c)=0.9 yields P(a)=0.64 and P(b)=0.6048.
/// One engine, two surfaces; matching direction alone is insufficient.
#[tokio::test]
async fn scenario_recompute_posteriors_updates_ancestors_on_leaf_evidence() {
    let server = make_server();
    let root = independent_event("evt-a", "root event", 0.5);
    let mut mid = independent_event("evt-b", "middle event", 0.0);
    mid.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-a".to_string()],
        conditionals: vec![0.1, 0.6],
    }];
    let mut leaf = independent_event("evt-c", "leaf event", 0.0);
    leaf.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-b".to_string()],
        conditionals: vec![0.2, 0.7],
    }];
    let parsed = invoke_tool!(
        server,
        scenario_recompute_posteriors,
        PosteriorsRequest {
            events: vec![root, mid, leaf],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "evt-c".to_string(),
                observed_probability: Some(0.9),
                occurred: None,
                likelihood_ratio: None,
            }],
            persist: None,
            project_id: None,
        }
    );
    assert_eq!(
        parsed["method"].as_str(),
        Some("polytree_backward_inference"),
        "a chain is a polytree — backward inference runs, got: {parsed}"
    );
    let node = |id: &str| {
        parsed["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("node {id} present, got: {parsed}"))
    };
    for (id, expected) in [("evt-a", 0.64), ("evt-b", 0.6048), ("evt-c", 0.9)] {
        let actual = node(id)["posterior_probability"]
            .as_f64()
            .expect("numeric posterior");
        assert!((actual - expected).abs() < 1e-12, "node {id}: got {parsed}");
    }
}

#[tokio::test]
async fn posterior_and_declaration_refuse_multiply_connected_graphs() {
    let server = make_server();
    let a = independent_event("evt-a", "root event", 0.5);
    let mut b = independent_event("evt-b", "left event", 0.0);
    b.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-a".to_string()],
        conditionals: vec![0.1, 0.6],
    }];
    let mut c = independent_event("evt-c", "right event", 0.0);
    c.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-a".to_string()],
        conditionals: vec![0.2, 0.7],
    }];
    let mut d = independent_event("evt-d", "join event", 0.0);
    d.depends_on = vec![
        EventDependency {
            parent_event_ids: vec!["evt-b".to_string()],
            conditionals: vec![0.1, 0.6],
        },
        EventDependency {
            parent_event_ids: vec!["evt-c".to_string()],
            conditionals: vec![0.2, 0.7],
        },
    ];
    let events = vec![a, b, c, d];
    let error = server
        .scenario_recompute_posteriors(Parameters(PosteriorsRequest {
            events: events.clone(),
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "evt-d".to_string(),
                occurred: Some(true),
                observed_probability: None,
                likelihood_ratio: None,
            }],
            persist: Some(true),
            project_id: None,
        }))
        .await
        .expect_err("refuse the multiply-connected graph");
    assert!(error.message.contains("multiply-connected"));
    set_clock(&server, before_cutoff);
    let error = server
        .scenario_declare(Parameters(declaration_request("diamond", events)))
        .await
        .expect_err("never freeze the incoherent marginals");
    assert!(error.message.contains("multiply-connected"));
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert_eq!(status["pipeline"]["forecast_count"], 0);
}

// ── Slice 4 marginal-scoring pin (PR-02) ─────────

/// PR-02: the scored belief is the tree's resolved MARGINAL, not the
/// caller-supplied prior. A dependent event (prior 0.5, conditionals
/// [0.2, 0.8] under a 0.6 parent → marginal 0.56) scores 0.56, and the
/// journal record carries the marginal with the v3 marker.
#[tokio::test]
async fn scenario_score_scores_the_tree_marginal_not_the_prior() {
    let directory = tempfile::tempdir().expect("tempdir");
    let snapshot_path = directory.path().join("forecasts.json");
    let server = file_backed_server(&snapshot_path);

    let root = independent_event("evt-root", "root event", 0.6);
    let mut dependent = independent_event("evt-dep", "dependent event", 0.5);
    dependent.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-root".to_string()],
        conditionals: vec![0.2, 0.8],
    }];
    declare(
        &server,
        "marginal-scoring",
        vec![root.clone(), dependent.clone()],
    )
    .await;
    // marginal(evt-dep) = 0.4·0.2 + 0.6·0.8 = 0.56 ≠ prior 0.5
    let parsed = invoke_tool!(
        server,
        scenario_score,
        ScoreRequest {
            forecast_id: "marginal-scoring".to_string(),
            outcomes: vec![OutcomeEntry {
                event_id: "evt-dep".to_string(),
                occurred: true,
            }],
        }
    );

    // The response scores the marginal: (0.56 − 1)² = 0.1936, not the
    // prior's (0.5 − 1)² = 0.25.
    let scored = &parsed["per_event"][0];
    let prob = scored["forecast_probability"]
        .as_f64()
        .unwrap_or_else(|| panic!("per_event carries forecast_probability, got: {parsed}"));
    assert!(
        (prob - 0.56).abs() < 1e-9,
        "the scored probability is the tree marginal 0.56, not the prior 0.5, got {prob}"
    );
    let brier = scored["brier_score"].as_f64().expect("brier present");
    assert!(
        (brier - 0.1936).abs() < 1e-9,
        "Brier is (0.56 − 1)² = 0.1936, not the prior-based 0.25, got {brier}"
    );
    assert_eq!(
        parsed["scored_quantity"].as_str(),
        Some("frozen_tree_marginal"),
        "the output names what was scored, got: {parsed}"
    );

    // The durable record carries the marginal with the v3 marker — the
    // calibration loop learns from the belief actually forecast. (The
    // handler's closing persist() compacts the journal into the snapshot,
    // so the post-call durable state IS the snapshot.)
    let snapshot: HashMap<String, serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(&snapshot_path).expect("snapshot readable"))
            .expect("snapshot parses");
    let resolved = snapshot
        .get("marginal-scoring:evt-dep")
        .unwrap_or_else(|| panic!("evt-dep must be recorded, got: {snapshot:?}"));
    assert_eq!(
        resolved["outcome"].as_bool(),
        Some(true),
        "the resolved entry carries the outcome, got: {resolved}"
    );
    let recorded = resolved["probability"]
        .as_f64()
        .expect("probability present");
    assert!(
        (recorded - 0.56).abs() < 1e-9,
        "the journal records the marginal 0.56, got {recorded}"
    );
    assert!(
        resolved["declaration"]["resolution_at"].is_string(),
        "eligibility rests on the stored declaration, got: {resolved}"
    );
}

// ── Slice 3 project-record pins (PR-01/PR-07) ──────

/// PR-01: the project record is the assessment's anchor — an unknown
/// project id is `not_found` naming it, never a phantom assessment.
#[tokio::test]
async fn scenario_assess_unknown_project_is_not_found() {
    let server = make_server();
    let error = server
        .scenario_assess(Parameters(assess_request_all_omitted("ghost-project")))
        .await
        .expect_err("an unknown project must be rejected");
    assert!(
        matches!(error.kind, hkask_types::McpErrorKind::NotFound),
        "an unknown project id is a missing caller-named resource, not an internal error, got: {error:?}"
    );
    assert!(
        error.to_string().contains("ghost-project"),
        "the error must name the missing project, got: {error}"
    );
}

/// PR-01: the project record derives what the caller used to recall —
/// event and dependency counts from the stored tree, Preparation from the
/// framing document. With every caller metric omitted, Development is
/// still scored (derived) and Preparation scores from the framing.
#[tokio::test]
async fn scenario_assess_derives_counts_and_preparation_from_the_project() {
    let server = make_server();
    // A complete framing document: focal question, both-side scope, two
    // stakeholders, an action deadline — Preparation's four components.
    server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".to_string(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "focal_question": "What should we watch at ACME over the next year?",
                "in_scope": ["product launches", "margin trajectory"],
                "out_of_scope": ["macro policy"],
                "stakeholders": [
                    {"role": "portfolio manager", "primary_concern": "drawdown"},
                    {"role": "analyst", "primary_concern": "thesis drift"}
                ],
                "action_deadline": "2027-01-31"
            }))
            .expect("valid framing answers"),
        }))
        .await
        .expect("frame_document ok");
    // A two-event tree with one dependency edge: derived counts 2 and 1.
    let root = independent_event("evt-root", "root event", 0.6);
    let mut dependent = independent_event("evt-dep", "dependent event", 0.5);
    dependent.depends_on = vec![EventDependency {
        parent_event_ids: vec!["evt-root".to_string()],
        conditionals: vec![0.2, 0.8],
    }];
    server
        .scenario_quantify(Parameters(QuantifyRequest {
            events: vec![root, dependent],
            project_id: None,
        }))
        .await
        .expect("quantify ok");
    let parsed = invoke_tool!(server, scenario_assess, assess_request_all_omitted("ACME"));
    // Preparation: scored from the framing document — all four components
    // present, so the full 1.0.
    assert_eq!(
        parsed["phases"]["preparation"]["score"].as_f64(),
        Some(1.0),
        "a complete framing document scores Preparation at 1.0, got: {parsed}"
    );
    // Development: derived from the stored tree — 2 events, 1 with
    // dependencies — so scored, not withheld.
    assert!(
        parsed["phases"]["development"]["score"].is_number(),
        "development derives its counts from the project's tree — reported, not withheld, got: {parsed}"
    );
    // Exploration still withholds: disagreement_score is neither
    // supplied nor derivable.
    assert_eq!(
        parsed["phases"]["exploration"]["score"],
        serde_json::Value::Null,
        "exploration needs disagreement_score — neither supplied nor derivable, got: {parsed}"
    );
}

/// PR-07: the durable tree cache — the last-quantified tree persists with
/// the project record; `ProjectStore::last_tree()` is the documented default
/// a restarted server reads when its memory cache is empty.
#[tokio::test]
async fn quantified_tree_survives_a_server_restart() {
    let directory = tempfile::tempdir().expect("tempdir");
    let projects_path = directory.path().join("projects.json");
    let events = vec![
        independent_event("evt-a", "event a", 0.6),
        independent_event("evt-b", "event b", 0.5),
    ];
    {
        let server = project_backed_server(&projects_path);
        server
            .scenario_quantify(Parameters(QuantifyRequest {
                events,
                project_id: None,
            }))
            .await
            .expect("quantify ok");
    }
    // A fresh store on the same path: the persisted tree is the documented
    // default a restarted server reads.
    let restarted_store = ProjectStore::new(Some(projects_path));
    let tree = restarted_store
        .last_tree()
        .expect("the quantified tree persists with the project record");
    assert!(
        (tree.joint_probability - 0.30).abs() < 1e-9,
        "the persisted tree's joint (0.6 × 0.5 = 0.30) survives the restart, got {}",
        tree.joint_probability
    );
}

// Approved forecast cutover: public tools must not manufacture a declaration
// from resolution-time input, and replay cannot change the proposition.
#[tokio::test]
async fn scenario_resolution_requires_frozen_identity_and_unique_outcomes() {
    let server = make_server();
    let event = independent_event("event", "durable event", 0.8);
    let mut req = persistence_score_request(true);
    assert!(
        server
            .scenario_score(Parameters(req))
            .await
            .expect_err("no declaration")
            .to_string()
            .contains("not declared")
    );
    declare(&server, "persistence-regression", vec![event]).await;
    req = persistence_score_request(true);
    req.outcomes.push(OutcomeEntry {
        event_id: "event".into(),
        occurred: true,
    });
    assert!(
        server
            .scenario_score(Parameters(req))
            .await
            .expect_err("duplicate same outcome")
            .to_string()
            .contains("duplicate")
    );
    let first = invoke_tool!(server, scenario_score, persistence_score_request(true));
    assert!((first["aggregate"]["brier_score"].as_f64().expect("score") - 0.04).abs() < 1e-12);
    assert!(first.get("calibration_note").is_none());
    assert!(first["aggregate"].get("interpretation").is_none());
    server
        .scenario_score(Parameters(persistence_score_request(true)))
        .await
        .expect("same replay");
    assert!(
        server
            .scenario_score(Parameters(persistence_score_request(false)))
            .await
            .expect_err("conflict")
            .to_string()
            .contains("conflicting")
    );
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert_eq!(
        status["pipeline"]["resolved_count"], 1,
        "replays do not add event weight"
    );
}

#[tokio::test]
async fn scenario_declaration_rejects_late_scaffolds_and_early_outcomes() {
    let server = make_server();
    let mut event = independent_event("evt", "future", 0.5);
    event.deadline = before_cutoff().date_naive() - chrono::Duration::days(1);
    assert!(
        server
            .scenario_declare(Parameters(DeclareRequest {
                forecast_id: "late".into(),
                reviewed_marginals: None,
                resolution_at: cutoffs(&[event.clone()]),
                events: vec![event.clone()],
                resolver: "source".into()
            }))
            .await
            .is_err()
    );
    event.deadline = before_cutoff().date_naive() + chrono::Duration::days(1);
    event.basis = Some("prediction_market:kalshi".into());
    assert!(
        server
            .scenario_declare(Parameters(DeclareRequest {
                forecast_id: "scaffold".into(),
                reviewed_marginals: None,
                resolution_at: cutoffs(&[event.clone()]),
                events: vec![event.clone()],
                resolver: "source".into()
            }))
            .await
            .is_err()
    );
    event.basis = None;
    declare(&server, "future", vec![event.clone()]).await;
    assert!(
        server
            .scenario_score(Parameters(ScoreRequest {
                forecast_id: "future".into(),
                outcomes: vec![OutcomeEntry {
                    event_id: "evt".into(),
                    occurred: true
                }]
            }))
            .await
            .expect_err("early outcome")
            .to_string()
            .contains("deadline")
    );
}

#[tokio::test]
async fn unmatched_outcomes_are_explicit_and_empty_bins_are_insufficient() {
    use hkask_mcp_scenarios::requests::CalibrationRequest;
    let server = make_server();
    declare(
        &server,
        "persistence-regression",
        vec![independent_event("event", "durable event", 0.8)],
    )
    .await;
    let mut req = persistence_score_request(true);
    req.outcomes.push(OutcomeEntry {
        event_id: "unrelated".into(),
        occurred: false,
    });
    let scored = invoke_tool!(server, scenario_score, req);
    assert_eq!(
        scored["unmatched_outcome_ids"],
        serde_json::json!(["unrelated"])
    );
    assert_eq!(scored["scored_count"], 1);
    let curve = invoke_tool!(
        server,
        scenario_calibration,
        CalibrationRequest { subject: None }
    );
    assert_eq!(
        curve["evidence_status"], "insufficient",
        "no bin has five observations"
    );
    assert!(curve["signed_probability_error"].is_null());
    let bins = curve["bins"].as_array().expect("bins");
    let empty = bins.iter().find(|b| b["count"] == 0).expect("empty bin");
    assert_eq!(empty["evidence_status"], "insufficient");
    for field in ["hit_rate", "expected_rate", "signed_probability_error"] {
        assert!(empty[field].is_null(), "empty {field}: {empty}");
    }
    let occupied = bins.iter().find(|b| b["count"] == 1).expect("occupied bin");
    assert_eq!(occupied["hit_rate"], 1.0);
    assert_eq!(occupied["expected_rate"], 0.8);
}

#[tokio::test]
async fn synthesis_equal_weights_do_not_invent_or_reward_historical_loss() {
    use hkask_mcp_scenarios::requests::SynthesizeRequest;
    let req: SynthesizeRequest = serde_json::from_value(serde_json::json!({
        "event_id":"event", "perspectives":[
            {"source":"a", "probability":0.2, "historical_brier":0.001},
            {"source":"b", "probability":0.8}
        ]
    }))
    .expect("request");
    let body = parse_envelope(
        &make_server()
            .scenario_synthesize(Parameters(req))
            .await
            .expect("synthesis"),
    );
    assert_eq!(body["aggregated_probability"], 0.5);
    assert!(
        body["perspective_weights"]
            .as_array()
            .expect("weights")
            .iter()
            .all(|w| w["weight"] == 0.5)
    );
    assert!(body["individual_perspectives"][1]["historical_brier"].is_null());
    assert!(
        body["methodology"]["weighting"]
            .as_str()
            .expect("policy")
            .starts_with("equal")
    );
}

#[tokio::test]
async fn signed_cancellation_is_descriptive_not_calibration_certification() {
    use hkask_mcp_scenarios::requests::CalibrationRequest;
    let server = make_server();
    let mut events = Vec::new();
    let mut outcomes = Vec::new();
    for i in 0..10 {
        let id = format!("evt-{i}");
        events.push(independent_event(
            &id,
            "cancel",
            if i < 5 { 0.2 } else { 0.8 },
        ));
        outcomes.push(OutcomeEntry {
            event_id: id,
            occurred: i < 5,
        });
    }
    declare(&server, "cancellation", events.clone()).await;
    server
        .scenario_score(Parameters(ScoreRequest {
            forecast_id: "cancellation".into(),
            outcomes,
        }))
        .await
        .expect("resolve");
    let curve = invoke_tool!(
        server,
        scenario_calibration,
        CalibrationRequest { subject: None }
    );
    assert!(
        curve["signed_probability_error"]
            .as_f64()
            .expect("signed bias")
            .abs()
            < 1e-12
    );
    assert_eq!(curve["evidence_status"], "descriptive_only");
    assert!(curve.get("interpretation").is_none());
    assert!((curve["overall_brier"].as_f64().expect("raw loss") - 0.64).abs() < 1e-12);
}

/// Review e6f64bcc: a calendar date cannot establish that declaration
/// preceded the same-day outcome; no exact cutoff means no eligible intake.
#[tokio::test]
async fn date_only_same_day_declaration_cannot_be_admitted() {
    let server = make_server();
    let request = serde_json::from_value::<DeclareRequest>(serde_json::json!({
        "forecast_id":"date-only", "events":[independent_event("event", "observed", 0.99)],
        "resolver":"test-source"
    }));
    assert!(
        request
            .expect_err("precise cutoff is required")
            .to_string()
            .contains("resolution_at")
    );
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert_eq!(status["pipeline"]["forecast_count"], 0);
}

fn immediately_before_cutoff() -> chrono::DateTime<chrono::Utc> {
    "2026-10-20T12:00:00.999999999Z".parse().expect("clock")
}
fn immediately_after_cutoff() -> chrono::DateTime<chrono::Utc> {
    "2026-10-20T12:00:01.000000001Z".parse().expect("clock")
}
fn declaration_request(id: &str, events: Vec<ScenarioEvent>) -> DeclareRequest {
    DeclareRequest {
        forecast_id: id.into(),
        reviewed_marginals: None,
        resolution_at: cutoffs(&events),
        events,
        resolver: "test-source".into(),
    }
}

#[tokio::test]
async fn declaration_requires_reviewed_marginals_to_match_before_writing() {
    let directory = tempfile::tempdir().expect("temp directory");
    let snapshot = directory.path().join("forecasts.json");
    let server = file_backed_server(&snapshot);
    set_clock(&server, before_cutoff);
    let mut leaf = independent_event("leaf", "dependent event", 0.5);
    leaf.depends_on = vec![EventDependency {
        parent_event_ids: vec!["event".into()],
        conditionals: vec![0.0, 1.0],
    }];
    let events = vec![independent_event("event", "root event", 0.75), leaf];
    for reviewed in [vec![("event", 0.75), ("leaf", 1.0)], vec![("event", 0.75)]] {
        let mut request = declaration_request("persistence-regression", events.clone());
        request.reviewed_marginals =
            Some(reviewed.into_iter().map(|(id, p)| (id.into(), p)).collect());
        let error = server
            .scenario_declare(Parameters(request))
            .await
            .expect_err("must refuse to replace probabilities the researcher reviewed");
        assert!(error.message.contains("reviewed_marginals"));
        let status = invoke_tool!(server, scenario_status, StatusRequest {});
        assert_eq!(status["pipeline"]["forecast_count"], 0);
        assert!(!snapshot.exists());
        assert!(!snapshot.with_extension("json.journal").exists());
    }
    let mut request = declaration_request("persistence-regression", events);
    request.reviewed_marginals = Some([("event".into(), 0.75), ("leaf".into(), 0.75)].into());
    server
        .scenario_declare(Parameters(request))
        .await
        .expect("matching reviewed marginals");
    set_clock(&server, at_cutoff);
    let score = invoke_tool!(
        server,
        scenario_score,
        ScoreRequest {
            forecast_id: "persistence-regression".into(),
            outcomes: vec![OutcomeEntry {
                event_id: "leaf".into(),
                occurred: true
            }],
        }
    );
    assert_eq!(score["per_event"][0]["forecast_probability"], 0.75);
    assert_eq!(score["per_event"][0]["brier_score"], 0.0625);
}

#[tokio::test]
async fn exact_cutoff_admits_short_horizon_but_not_hindsight_or_early_resolution() {
    let event = independent_event("event", "durable event", 0.8);
    for clock in [at_cutoff as fn() -> _, immediately_after_cutoff] {
        let server = make_server();
        set_clock(&server, clock);
        assert!(
            server
                .scenario_declare(Parameters(declaration_request("late", vec![event.clone()])))
                .await
                .is_err()
        );
        let status = invoke_tool!(server, scenario_status, StatusRequest {});
        assert_eq!(status["pipeline"]["forecast_count"], 0);
    }
    let server = make_server();
    set_clock(&server, immediately_before_cutoff);
    server
        .scenario_declare(Parameters(declaration_request(
            "persistence-regression",
            vec![event.clone()],
        )))
        .await
        .expect("one nanosecond is a legitimate prospective horizon");
    assert!(
        server
            .scenario_score(Parameters(persistence_score_request(true)))
            .await
            .is_err()
    );
    set_clock(&server, at_cutoff);
    let body = invoke_tool!(server, scenario_score, persistence_score_request(true));
    assert!((body["aggregate"]["brier_score"].as_f64().expect("score") - 0.04).abs() < 1e-12);
    set_clock(&server, immediately_after_cutoff);
    server
        .scenario_score(Parameters(persistence_score_request(true)))
        .await
        .expect("later replay");
    // A corrupt/hindsight history row cannot bypass the declaration-time check.
    {
        let mut store = server.forecast_store.lock().expect("store");
        let mut record = store.get(REGRESSION_KEY).expect("record").clone();
        record
            .declaration
            .as_mut()
            .expect("declaration")
            .declared_at = at_cutoff().to_rfc3339();
        store
            .insert(REGRESSION_KEY.into(), record)
            .expect("history fixture");
    }
    assert!(
        server
            .scenario_score(Parameters(persistence_score_request(true)))
            .await
            .expect_err("declared_at must be checked")
            .to_string()
            .contains("declared_at")
    );
}

#[tokio::test]
async fn compaction_fault_restarts_and_retries_the_complete_101_event_declaration() {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("forecasts.json");
    let events: Vec<_> = (0..101)
        .map(|i| {
            independent_event(
                &format!("event-{i}"),
                "batch",
                if i == 100 { 0.3 } else { 0.8 },
            )
        })
        .collect();
    let server = file_backed_server(&path);
    set_clock(&server, before_cutoff);
    // This hits the real >=100 automatic compaction path, not a mocked port.
    std::fs::create_dir(&path).expect("block snapshot publication");
    assert!(
        server
            .scenario_declare(Parameters(declaration_request("complete", events.clone())))
            .await
            .is_err()
    );
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert_eq!(
        status["pipeline"]["forecast_count"], 101,
        "the durable declaration must never expose a partial membership"
    );
    assert_eq!(status["pipeline"]["pending_count"], 101);
    let journal =
        std::fs::read_to_string(path.with_extension("json.journal")).expect("durable journal");
    assert_eq!(
        journal.lines().count(),
        1,
        "membership must be one atomic journal event, not 101 individually durable rows"
    );
    let event: serde_json::Value =
        serde_json::from_str(journal.trim()).expect("complete journal event");
    assert_eq!(
        event["records"].as_array().expect("batch membership").len(),
        101
    );
    std::fs::remove_dir(&path).expect("clear snapshot fault");
    drop(server);
    // Retry after the cutoff must retain the original admission timestamp,
    // not reject an already admitted forecast or declare it retrospectively.
    let restarted = file_backed_server(&path);
    let status = parse_envelope(
        &restarted
            .scenario_status(Parameters(StatusRequest {}))
            .await
            .expect("replayed journal"),
    );
    assert_eq!(status["pipeline"]["forecast_count"], 101);
    let retried = parse_envelope(
        &restarted
            .scenario_declare(Parameters(declaration_request("complete", events.clone())))
            .await
            .expect("identical retry completes publication"),
    );
    assert_eq!(retried["replayed"], true);
    let mut changed = events.clone();
    changed[100].probability = 0.99;
    assert!(
        restarted
            .scenario_declare(Parameters(declaration_request("complete", changed)))
            .await
            .is_err()
    );
    let mut missing = events.clone();
    missing.pop();
    assert!(
        restarted
            .scenario_declare(Parameters(declaration_request("complete", missing)))
            .await
            .is_err()
    );
    let snapshot: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).expect("snapshot published"))
            .expect("snapshot");
    assert_eq!(snapshot.as_object().expect("members").len(), 101);
    for record in snapshot.as_object().expect("records").values() {
        let declared: chrono::DateTime<chrono::Utc> = record["declaration"]["declared_at"]
            .as_str()
            .expect("timestamp")
            .parse()
            .expect("RFC3339");
        assert_eq!(
            declared,
            before_cutoff(),
            "retry must not re-time the forecast"
        );
    }
    let outcomes = events
        .iter()
        .map(|event| OutcomeEntry {
            event_id: event.id.clone(),
            occurred: false,
        })
        .collect();
    let scored = parse_envelope(
        &restarted
            .scenario_score(Parameters(ScoreRequest {
                forecast_id: "complete".into(),
                outcomes,
            }))
            .await
            .expect("score original complete set"),
    );
    assert_eq!(scored["scored_count"], 101);
    let rows = scored["per_event"].as_array().expect("per event");
    assert_eq!(rows.len(), 101);
    for event in &events {
        let row = rows
            .iter()
            .find(|r| r["event_id"] == event.id)
            .expect("every original ID");
        assert_eq!(
            row["forecast_probability"], event.probability,
            "original p is frozen"
        );
    }
    assert!(
        (scored["aggregate"]["brier_score"].as_f64().expect("score") - 64.09 / 101.0).abs() < 1e-12
    );
    let reopened = file_backed_server(&path);
    let status = parse_envelope(
        &reopened
            .scenario_status(Parameters(StatusRequest {}))
            .await
            .expect("resolved restart"),
    );
    assert_eq!(status["pipeline"]["forecast_count"], 101);
    assert_eq!(status["pipeline"]["eligible_resolved_count"], 101);
}

#[tokio::test]
async fn complementary_probabilities_report_signed_error_not_overconfidence() {
    use hkask_mcp_scenarios::requests::CalibrationRequest;
    let server = make_server();
    let events: Vec<_> = (0..10)
        .map(|i| {
            independent_event(
                &format!("complement-{i}"),
                "complement",
                if i < 5 { 0.1 } else { 0.9 },
            )
        })
        .collect();
    let outcomes = events
        .iter()
        .enumerate()
        .map(|(i, e)| OutcomeEntry {
            event_id: e.id.clone(),
            occurred: i >= 5,
        })
        .collect();
    declare(&server, "complements", events.clone()).await;
    server
        .scenario_score(Parameters(ScoreRequest {
            forecast_id: "complements".into(),
            outcomes,
        }))
        .await
        .expect("resolve");
    let body = invoke_tool!(
        server,
        scenario_calibration,
        CalibrationRequest { subject: None }
    );
    assert!(
        body["signed_probability_error"]
            .as_f64()
            .expect("named signed error")
            .abs()
            < 1e-12
    );
    assert_eq!(body["signed_probability_error_sample_count"], 10);
    assert_eq!(
        body["signed_probability_error_qualifying_bins"]
            .as_array()
            .expect("qualifying bins")
            .len(),
        2
    );
    assert!(body.get("overconfidence_score").is_none());
    let bins = body["bins"].as_array().expect("bins");
    for (probability, expected_error) in [(0.1, 0.1), (0.9, -0.1)] {
        let bin = bins
            .iter()
            .find(|b| b["expected_rate"] == probability)
            .expect("probability bin");
        assert!(
            (bin["signed_probability_error"]
                .as_f64()
                .expect("bin signed error")
                - expected_error)
                .abs()
                < 1e-12
        );
        assert!(bin.get("bias").is_none());
    }
    let status = invoke_tool!(server, scenario_status, StatusRequest {});
    assert!(status["calibration"].get("overconfidence_score").is_none());
    assert_eq!(
        status["calibration"]["signed_probability_error_sample_count"],
        10
    );
}

#[tokio::test]
async fn exact_cutoff_map_must_match_membership_and_retries_cannot_change_it() {
    let server = make_server();
    set_clock(&server, before_cutoff);
    let event = independent_event("event", "durable event", 0.8);
    let mut request = declaration_request("persistence-regression", vec![event.clone()]);
    request.resolution_at.clear();
    assert!(server.scenario_declare(Parameters(request)).await.is_err());
    let mut request = declaration_request("persistence-regression", vec![event.clone()]);
    request.resolution_at.insert("extra".into(), at_cutoff());
    assert!(server.scenario_declare(Parameters(request)).await.is_err());
    server
        .scenario_declare(Parameters(declaration_request(
            "persistence-regression",
            vec![event.clone()],
        )))
        .await
        .expect("precise declaration");
    let mut request = declaration_request("persistence-regression", vec![event.clone()]);
    request
        .resolution_at
        .insert("event".into(), immediately_after_cutoff());
    assert!(server.scenario_declare(Parameters(request)).await.is_err());
    let mut request = declaration_request("persistence-regression", vec![event.clone()]);
    request.resolver = "another-source".into();
    assert!(server.scenario_declare(Parameters(request)).await.is_err());
    set_clock(&server, immediately_after_cutoff);
    let replay = invoke_tool!(
        server,
        scenario_declare,
        declaration_request("persistence-regression", vec![event],)
    );
    assert_eq!(replay["replayed"], true);
    assert_eq!(replay["event_count"], 1);
}

// ── F4: behavior coverage for the previously unexercised tools ────────────────
// The server registers 29 tools; before this section only scenario_declare,
// scenario_score and scenario_status were exercised through their
// Parameters<T> seam. Each test below drives one unexercised tool through
// that seam (happy path, plus invalid input where the tool has a named
// error path), per docs/reference/mcp-servers/README.md §Testing standard.

#[tokio::test]
async fn scenario_triage_classifies_a_well_specified_question() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_triage,
        TriageRequest {
            question: "Will the Fed cut rates by 2027-12-31?".into(),
            has_deadline: Some(true),
            has_reference_class: Some(true),
            has_resolution_criteria: Some(true),
        }
    );
    assert!(parsed["is_forecastable"].as_bool().unwrap_or(false));
    assert_eq!(parsed["difficulty"], "well_specified");
    assert!(parsed["scores"]["overall"].as_f64().is_some());
    assert!(parsed["recommendation"].is_string());
    assert!(parsed["next_steps"].is_string());
}

#[tokio::test]
async fn scenario_triage_flags_a_vague_question_for_refinement() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_triage,
        TriageRequest {
            question: "Will things get better?".into(),
            has_deadline: None,
            has_reference_class: None,
            has_resolution_criteria: None,
        }
    );
    assert!(!parsed["is_forecastable"].as_bool().unwrap_or(true));
    assert_eq!(parsed["difficulty"], "needs_refinement");
    assert!(
        parsed["next_steps"]
            .as_str()
            .unwrap_or("")
            .contains("Refine")
    );
}

#[tokio::test]
async fn scenario_frame_returns_the_seven_turn_protocol() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_frame,
        FrameRequest {
            subject: "ACME".into(),
            prior_answers: None,
        }
    );
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(parsed["session_type"], "Conversational Scenario Framing");
    assert!(parsed["conversation_flow"].as_array().is_some());
    assert!(parsed["conversation_flow"][0]["opening"].is_string());
    assert!(parsed.get("prior_answers").is_none());
}

#[tokio::test]
async fn scenario_frame_carries_prior_answers_through() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_frame,
        FrameRequest {
            subject: "ACME".into(),
            prior_answers: Some(hkask_types::AnyJsonValue::from(
                serde_json::json!({ "focal_question": "prior" }),
            )),
        }
    );
    assert_eq!(parsed["prior_answers"]["focal_question"], "prior");
    assert!(
        parsed["note"]
            .as_str()
            .unwrap_or("")
            .contains("Prior answers")
    );
}

#[tokio::test]
async fn scenario_frame_document_persists_the_project_record() {
    let server = make_server();
    let answers = framing_answers();
    let parsed = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(answers).expect("valid framing answers"),
        }
    );
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(
        parsed["framing_document"]["focal_question"],
        "Will ACME's margin hold?"
    );
    assert_eq!(parsed["framing_document"]["time_horizon"], "strategic");

    // The project record is the assessment anchor (PR-01): a second call
    // for the same subject must find the persisted project.
    let assessed = invoke_tool!(server, scenario_assess, assess_request_all_omitted("ACME"));
    assert!(assessed["project_id"].as_str().is_some());
}

#[tokio::test]
async fn scenario_frame_document_fills_defaults_for_empty_answers() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: Default::default(),
        }
    );
    // The subject is required; the answers default rather than failing.
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(parsed["framing_document"]["focal_question"], "");
    assert_eq!(parsed["framing_document"]["time_horizon"], "strategic");
    assert_eq!(
        parsed["framing_document"]["use_case"],
        "landscape_exploration"
    );
    assert!(parsed["framing_document"]["action_deadline"].is_null());
    assert_eq!(
        parsed["framing_document"]["stakeholders"],
        serde_json::json!([])
    );
}

/// The object form of a stakeholder keeps the former parser's defaults:
/// an absent role is "unknown" and the stakeholder is a persona by default.
#[tokio::test]
async fn scenario_frame_document_applies_stakeholder_object_defaults() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "stakeholders": [{}]
            }))
            .expect("valid framing answers"),
        }
    );
    let stakeholder = &parsed["framing_document"]["stakeholders"][0];
    assert_eq!(stakeholder["role"], "unknown");
    assert_eq!(stakeholder["primary_concern"], "");
    assert_eq!(stakeholder["likely_blind_spots"], serde_json::json!([]));
    assert_eq!(stakeholder["include_as_persona"], true);
}

/// An empty action_deadline normalizes to None, and unknown answer keys
/// are ignored as they were by the former JSON-blob parser.
#[tokio::test]
async fn scenario_frame_document_normalizes_empty_deadline_and_ignores_unknown_keys() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "action_deadline": "",
                "unknown_key": "ignored"
            }))
            .expect("valid framing answers"),
        }
    );
    assert!(parsed["framing_document"]["action_deadline"].is_null());
}

#[tokio::test]
async fn scenario_frame_document_rejects_an_empty_subject() {
    let server = make_server();
    let output = server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "  ".into(),
            project_id: None,
            answers: Default::default(),
        }))
        .await;
    assert!(output.is_err(), "an empty subject must be rejected");
}

#[tokio::test]
async fn scenario_brainstorm_runs_the_protocol_rounds() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_brainstorm,
        BrainstormRequest {
            subject: "ACME".into(),
            time_horizon: Some("strategic".into()),
            research_context: Some("ACME faces margin pressure.".into()),
            personas: Some("Bull,Bear".into()),
            start_round: Some(1),
        }
    );
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(
        parsed["protocol_type"],
        "Multi-Round Collaborative Brainstorming"
    );
    assert_eq!(parsed["total_rounds"], 4);
    assert_eq!(parsed["starting_round"], 1);
    assert!(parsed["rounds"][0]["round"].as_u64().is_some());
}

#[tokio::test]
async fn scenario_brainstorm_clamps_start_round_into_range() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_brainstorm,
        BrainstormRequest {
            subject: "ACME".into(),
            time_horizon: None,
            research_context: None,
            personas: None,
            start_round: Some(9),
        }
    );
    assert_eq!(parsed["starting_round"], 4);
    assert_eq!(parsed["total_rounds"], 1);
}

#[tokio::test]
async fn scenario_build_extracts_an_event_scaffold() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_build,
        BuildEventsRequest {
            subject: "ACME".into(),
            time_horizon: Some("strategic".into()),
            scenario_type: Some("strategic_decision".into()),
            context: Some("ACME faces margin pressure from input costs.".into()),
            max_events: Some(3),
        }
    );
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(parsed["max_events"], 3);
    assert!(
        parsed["event_extraction_prompt"]
            .as_str()
            .unwrap_or("")
            .contains("extract up to 3")
    );
    assert!(parsed["time_horizon_key"].is_string());
}

#[tokio::test]
async fn scenario_calibration_reports_the_declared_forecast() {
    let server = make_server();
    let event = independent_event("evt-1", "durable event", 0.6);
    declare(&server, "calibrate-me", vec![event.clone()]).await;
    let _ = invoke_tool!(
        server,
        scenario_score,
        ScoreRequest {
            forecast_id: "calibrate-me".into(),
            outcomes: vec![OutcomeEntry {
                event_id: "evt-1".into(),
                occurred: false,
            }],
        }
    );

    let parsed = invoke_tool!(
        server,
        scenario_calibration,
        CalibrationRequest { subject: None }
    );
    assert_eq!(parsed["total_forecasts"], 1);
    assert_eq!(parsed["resolved_forecasts"], 1);
    let bins = parsed["bins"].as_array().expect("bins");
    let populated = bins
        .iter()
        .find(|bin| bin["count"] == 1)
        .expect("one populated bin");
    let interval = populated["hit_rate_ci"]
        .as_object()
        .expect("Wilson interval");
    assert_eq!(interval["low"], 0.0);
    assert!(
        interval["high"]
            .as_f64()
            .is_some_and(|high| high > 0.0 && high <= 1.0)
    );
    // Below MIN_N_FOR_HEADLINE the point-estimate headline is withheld.
    assert!(populated["hit_rate_pct"].is_null());
    assert_eq!(parsed["evidence_status"], "insufficient");
}

#[tokio::test]
async fn scenario_cross_validate_flags_divergence_above_threshold() {
    let server = make_server();
    let sub = || SubQuestion {
        question: "What is the base rate?".into(),
        estimate: 0.5,
        confidence: 0.5,
    };
    let parsed = invoke_tool!(
        server,
        scenario_cross_validate,
        CrossValidateRequest {
            event_id: "evt-1".into(),
            source_a: "superforecasting_skill".into(),
            estimate_a: 0.2,
            sub_questions_a: vec![sub()],
            source_b: "scenario_calibrate".into(),
            estimate_b: 0.8,
            sub_questions_b: vec![sub()],
            review_threshold: Some(0.15),
        }
    );
    assert!(parsed["divergence"].as_f64().unwrap_or(0.0) > 0.15);
    assert_eq!(parsed["requires_review"], true);
    assert_eq!(parsed["status"], "review_required");
    assert!(
        parsed["recommendation"]
            .as_str()
            .unwrap_or("")
            .contains("grill-me")
    );
}

#[tokio::test]
async fn scenario_cross_validate_passes_within_threshold() {
    let server = make_server();
    let sub = || SubQuestion {
        question: "What is the base rate?".into(),
        estimate: 0.5,
        confidence: 0.5,
    };
    let parsed = invoke_tool!(
        server,
        scenario_cross_validate,
        CrossValidateRequest {
            event_id: "evt-1".into(),
            source_a: "superforecasting_skill".into(),
            estimate_a: 0.50,
            sub_questions_a: vec![sub()],
            source_b: "scenario_calibrate".into(),
            estimate_b: 0.52,
            sub_questions_b: vec![sub()],
            review_threshold: Some(0.15),
        }
    );
    assert!(parsed["divergence"].as_f64().unwrap_or(1.0) <= 0.15);
    assert_eq!(parsed["requires_review"], false);
    assert_eq!(parsed["status"], "consistent");
}

#[tokio::test]
async fn scenario_quantify_resolves_a_single_independent_event() {
    let server = make_server();
    let event = independent_event("evt-1", "durable event", 0.6);
    let parsed = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![event],
            project_id: None,
        }
    );
    assert_eq!(parsed["subject"], "ACME");
    assert_eq!(parsed["nodes"][0]["id"], "evt-1");
    assert_eq!(parsed["nodes"][0]["marginal_probability"], 0.6);
    assert_eq!(parsed["joint_probability"], 0.6);
}

#[tokio::test]
async fn scenario_quantify_rejects_out_of_range_probability() {
    let server = make_server();
    let mut event = independent_event("evt-1", "durable event", 0.6);
    event.probability = 1.5;
    let output = server
        .scenario_quantify(Parameters(QuantifyRequest {
            events: vec![event],
            project_id: None,
        }))
        .await;
    assert!(
        output.is_err(),
        "a probability above 1.0 must be rejected, not clamped"
    );
}

#[tokio::test]
async fn scenario_propagate_recomputes_descendants_after_a_prior_update() {
    let server = make_server();
    let parent = independent_event("parent", "parent event", 0.5);
    let mut child = independent_event("child", "child event", 0.5);
    child.depends_on = vec![EventDependency {
        parent_event_ids: vec!["parent".into()],
        conditionals: vec![0.1, 0.9],
    }];
    let before = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![parent.clone(), child.clone()],
            project_id: None,
        }
    );
    assert_eq!(before["nodes"][1]["marginal_probability"], 0.5);

    let after = invoke_tool!(
        server,
        scenario_propagate,
        PropagateRequest {
            events: vec![parent, child],
            event_id: "parent".into(),
            new_prior: 1.0,
            project_id: None,
        }
    );
    // P(child) = P(child | parent) = 0.9 once the parent is certain.
    assert_eq!(after["tree"]["nodes"][1]["marginal_probability"], 0.9);
}

#[tokio::test]
async fn scenario_recompute_posteriors_clamps_on_observed_outcome() {
    let server = make_server();
    let event = independent_event("evt-1", "durable event", 0.5);
    let parsed = invoke_tool!(
        server,
        scenario_recompute_posteriors,
        PosteriorsRequest {
            events: vec![event],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "evt-1".into(),
                occurred: Some(false),
                observed_probability: None,
                likelihood_ratio: None,
            }],
            persist: None,
            project_id: None,
        }
    );
    assert_eq!(parsed["nodes"][0]["prior_marginal"], 0.5);
    assert_eq!(parsed["nodes"][0]["posterior_probability"], 0.0);
}

#[tokio::test]
async fn scenario_recompute_posteriors_rejects_malformed_evidence() {
    let server = make_server();
    let event = independent_event("evt-1", "durable event", 0.5);
    let output = server
        .scenario_recompute_posteriors(Parameters(PosteriorsRequest {
            events: vec![event],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "not-in-tree".into(),
                occurred: Some(true),
                observed_probability: None,
                likelihood_ratio: None,
            }],
            persist: None,
            project_id: None,
        }))
        .await;
    assert!(
        output.is_err(),
        "evidence for an event outside the tree must be rejected"
    );
}

#[tokio::test]
async fn scenario_update_applies_a_bayesian_update() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_update,
        UpdateRequest {
            forecast_id: "bayes".into(),
            event_id: "evt-1".into(),
            prior_probability: 0.5,
            evidence_likelihood: 0.9,
            evidence_base_rate: 0.5,
            evidence_description: Some("new evidence".into()),
        }
    );
    // P(H|E) = 0.9 * 0.5 / (0.9 * 0.5 + 0.1 * 0.5) = 0.9.
    assert_eq!(parsed["posterior_probability"], 0.9);
    assert_eq!(parsed["direction"], "increased");
    assert_eq!(parsed["magnitude"], "large");
}

#[tokio::test]
async fn scenario_update_rejects_an_out_of_range_prior() {
    let server = make_server();
    let output = server
        .scenario_update(Parameters(UpdateRequest {
            forecast_id: "bayes".into(),
            event_id: "evt-1".into(),
            prior_probability: 1.5,
            evidence_likelihood: 0.9,
            evidence_base_rate: 0.5,
            evidence_description: None,
        }))
        .await;
    assert!(
        output.is_err(),
        "a prior probability above 1.0 must be rejected"
    );
}

#[tokio::test]
async fn scenario_synthesize_averages_perspectives() {
    let server = make_server();
    let perspectives = vec![
        Perspective {
            source: "bull".into(),
            probability: 0.8,
            rationale: None,
            historical_brier: None,
        },
        Perspective {
            source: "bear".into(),
            probability: 0.4,
            rationale: None,
            historical_brier: None,
        },
    ];
    let parsed = invoke_tool!(
        server,
        scenario_synthesize,
        SynthesizeRequest {
            event_id: "evt-1".into(),
            perspectives,
        }
    );
    // Explicit equal-weight average: (0.8 + 0.4) / 2.
    assert!((parsed["aggregated_probability"].as_f64().unwrap_or(0.0) - 0.6).abs() < 1e-9);
    assert_eq!(
        parsed["individual_perspectives"].as_array().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn scenario_assess_scores_the_framed_project() {
    let server = make_server();
    let answers = framing_answers();
    server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(answers).expect("valid framing answers"),
        }))
        .await
        .expect("frame the project first");

    let parsed = invoke_tool!(server, scenario_assess, assess_request_all_omitted("ACME"));
    assert_eq!(parsed["project_id"], "ACME");
    assert!(parsed["phases"].as_object().is_some());
    assert!(parsed["unreported_metrics"].as_array().is_some());
}

/// SC-07: equity-forecast mutations advance the same change counter the
/// panel polls, so a persisted price target is not invisible to it.
#[tokio::test]
async fn equity_forecast_mutations_advance_the_change_counter() {
    let server = make_server();
    let before = invoke_tool!(server, scenario_status, StatusRequest {});
    let before_changes = before["changes"].as_u64().expect("changes counter");

    let _ = invoke_tool!(
        server,
        forecast_persist,
        EquityForecastPersistRequest {
            symbol: "ACME".into(),
            forecast_date: "2026-11-09".into(),
            horizon: "1yr".into(),
            forecast_price_change: Some(0.10),
            forecast_multiple: Some(12.0),
            forecast_price: None,
            current_price: None,
            forecast_probability: Some(0.8),
            revision_of: None,
            forecast_id: Some("change-counter".into()),
            scenario_project_id: None,
            scenario_tree: None,
            impact_mappings_ref: None,
            fused_volatility: None,
        }
    );

    let after = invoke_tool!(server, scenario_status, StatusRequest {});
    assert!(
        after["changes"].as_u64().expect("changes counter") > before_changes,
        "equity forecast mutation must advance changes: before={before}, after={after}"
    );
}

#[tokio::test]
async fn forecast_persist_and_list_round_trip() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        forecast_persist,
        EquityForecastPersistRequest {
            symbol: "ACME".into(),
            forecast_date: "2026-11-09".into(),
            horizon: "1yr".into(),
            forecast_price_change: Some(0.10),
            forecast_multiple: Some(12.0),
            forecast_price: None,
            current_price: None,
            forecast_probability: Some(0.8),
            revision_of: None,
            forecast_id: Some("persist-me".into()),
            scenario_project_id: None,
            scenario_tree: None,
            impact_mappings_ref: None,
            fused_volatility: None,
        }
    );
    assert_eq!(parsed["forecast_id"], "persist-me");
    assert_eq!(parsed["symbol"], "ACME");

    let parsed = invoke_tool!(
        server,
        forecast_list,
        EquityForecastListRequest {
            symbol: "ACME".into(),
        }
    );
    assert_eq!(parsed["symbol"], "ACME");
    assert!(parsed["forecasts"].as_array().is_some());
    assert!(
        parsed["forecasts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["forecast_id"] == "persist-me"),
        "the persisted forecast must be listed, got: {parsed}"
    );
}

#[tokio::test]
async fn forecast_record_scores_a_standalone_outcome() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        forecast_record,
        EquityForecastRecordRequest {
            symbol: "ACME".into(),
            forecast_date: "2026-11-09".into(),
            horizon: "1yr".into(),
            forecast_multiple: 12.0,
            forecast_price_change: 0.10,
            outcome_date: "2027-11-09".into(),
            actual_multiple: 10.0,
            actual_price_change: -0.05,
            forecast_id: None,
        }
    );
    // No forecast_id: nothing is stored, and the status says so.
    assert_eq!(parsed["status"], "computed_only");
    assert_eq!(parsed["gaps"]["narrative"], "return_drove_gap");
    // No prospectively stored probability: the raw loss is unscored, never
    // silently certified.
    assert_eq!(parsed["scoring_status"], "unscored");
    assert!(parsed["brier"]["return_accuracy"].is_null());
}

#[tokio::test]
async fn scenario_risk_measure_weights_the_branches() {
    let server = make_server();
    let parsed = invoke_tool!(
        server,
        scenario_risk_measure,
        ScenarioRiskRequest {
            branches: vec![
                BranchSpec {
                    probability: 0.5,
                    branch_return: 0.10,
                },
                BranchSpec {
                    probability: 0.5,
                    branch_return: -0.05,
                },
            ],
            realized_volatility: Some(0.20),
            scenario_weight: None,
        }
    );
    assert_eq!(parsed["status"], "measured");
    // Expected return = 0.5 * 0.10 + 0.5 * (-0.05) = 0.025.
    assert!(
        (parsed["risk_measure"]["expected_return"]
            .as_f64()
            .unwrap_or(0.0)
            - 0.025)
            .abs()
            < 1e-9
    );
    assert!(parsed["risk_measure"]["sigma_scenario"].as_f64().is_some());
    assert!(parsed["fused_volatility"].as_f64().is_some());
}

#[tokio::test]
async fn slice1_project_list_get_update_forecast_list_and_history() {
    let server = make_server();

    // Empty list starts with changes == 0.
    let initial = invoke_tool!(server, scenario_project_list, ProjectListRequest {});
    assert_eq!(initial["count"], 0);
    assert_eq!(initial["changes"], 0);

    // Frame a project -> bumps changes.
    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "focal_question": "Will ACME ship v2 by Q4?",
                "decision_at_stake": "Expand manufacturing capacity",
                "time_horizon": "tactical",
                "action_deadline": "2027-06-01"
            }))
            .expect("valid framing answers"),
        }
    );

    // Quantify an event tree for ACME -> bumps changes again.
    let mut e1 = independent_event("e1", "Supplier ready", 0.6);
    e1.subject = "ACME".into();
    let mut e2 = independent_event("e2", "v2 ships on time", 0.5);
    e2.subject = "ACME".into();
    e2.depends_on = vec![EventDependency {
        parent_event_ids: vec!["e1".into()],
        conditionals: vec![0.2, 0.8],
    }];
    let _ = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![e1.clone(), e2.clone()],
            project_id: None,
        }
    );

    // Update linked board/goal + early-warning signposts.
    let updated = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "ACME".into(),
            linked_board_id: Some("board-acme".into()),
            clear_linked_board: None,
            linked_goal_id: Some("goal-acme".into()),
            clear_linked_goal: None,
            indicators: Some(vec![EarlyWarningIndicator {
                id: "ind-1".into(),
                label: "Lead time > 16 weeks".into(),
                target_event_id: Some("e1".into()),
                status: IndicatorStatus::Watching,
                note: Some("Check monthly supplier report".into()),
                trigger: None,
                evidence: None,
            }]),
            clear_tree: None,
        }
    );
    assert_eq!(updated["persisted"], true);
    assert_eq!(updated["linked_board_id"], "board-acme");
    assert_eq!(updated["indicators"].as_array().unwrap().len(), 1);

    // Persist a posterior recomputation -> appends update_history.
    let recomputed = invoke_tool!(
        server,
        scenario_recompute_posteriors,
        PosteriorsRequest {
            events: vec![e1, e2],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "e1".into(),
                observed_probability: Some(0.9),
                occurred: None,
                likelihood_ratio: None,
            }],
            persist: Some(true),
            project_id: None,
        }
    );
    assert_eq!(recomputed["persisted"], true);

    // Project list reflects ACME with summary fields and non-zero changes.
    let listed = invoke_tool!(server, scenario_project_list, ProjectListRequest {});
    assert_eq!(listed["count"], 1);
    assert!(listed["changes"].as_u64().unwrap() >= 4);
    assert_eq!(listed["projects"][0]["project_id"], "ACME");
    assert_eq!(listed["projects"][0]["linked_board_id"], "board-acme");
    assert_eq!(listed["projects"][0]["indicator_count"], 1);
    assert_eq!(listed["projects"][0]["event_count"], 2);

    // Project get returns framing, full tree, signposts, and update_history.
    let detail = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "ACME".into(),
        }
    );
    assert_eq!(detail["project_id"], "ACME");
    assert_eq!(
        detail["framing_document"]["focal_question"],
        "Will ACME ship v2 by Q4?"
    );
    assert_eq!(detail["last_tree"]["event_count"], 2);
    assert!(!detail["update_history"].as_array().unwrap().is_empty());

    // Unknown project returns not_found.
    let missing = server
        .scenario_project_get(Parameters(ProjectGetRequest {
            project_id: "NO-SUCH-PROJECT".into(),
        }))
        .await
        .expect_err("unknown project should fail");
    assert!(matches!(missing.kind, hkask_types::McpErrorKind::NotFound));

    // Forecast list filters by project_id cleanly.
    let flist = invoke_tool!(
        server,
        scenario_forecast_list,
        ScenarioForecastListRequest {
            subject: None,
            project_id: Some("ACME".into()),
            include_resolved: Some(true),
        }
    );
    assert_eq!(flist["total"], 0);

    // Clearing the tree removes last_tree while keeping the project record.
    let cleared = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "ACME".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: None,
            clear_tree: Some(true),
        }
    );
    assert_eq!(cleared["has_tree"], false);

    // Deleting the project removes it from ProjectStore and bumps changes.
    let before_delete = cleared["changes"].as_u64().unwrap();
    let deleted = invoke_tool!(
        server,
        scenario_project_delete,
        ProjectDeleteRequest {
            project_id: "ACME".into(),
        }
    );
    assert_eq!(deleted["deleted"], true);
    assert_eq!(deleted["retained_forecasts"], 0);
    assert!(deleted["changes"].as_u64().unwrap() > before_delete);

    // Deleting again returns not_found.
    let missing_del = server
        .scenario_project_delete(Parameters(ProjectDeleteRequest {
            project_id: "ACME".into(),
        }))
        .await
        .expect_err("second delete should fail");
    assert!(matches!(
        missing_del.kind,
        hkask_types::McpErrorKind::NotFound
    ));
}

/// Sorted object keys — the literal shape oracle for the project list/get
/// wire contract. The expected key sets below come from the documented
/// `scenario_project_list` / `scenario_project_get` JSON shapes, not from the
/// serializer, so a renamed or dropped field fails before and after the M6
/// DTO refactor.
fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .unwrap_or_else(|| panic!("expected JSON object, got: {value}"))
        .keys()
        .cloned()
        .collect();
    keys.sort();
    keys
}

fn assert_key_set(value: &serde_json::Value, expected: &[&str]) {
    assert_eq!(sorted_keys(value), expected, "unexpected shape: {value}");
}

#[tokio::test]
async fn project_list_and_get_match_the_literal_wire_shape() {
    let server = make_server();

    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: None,
            answers: serde_json::from_value(serde_json::json!({
                "focal_question": "Will ACME ship v2 by Q4?",
                "decision_at_stake": "Expand manufacturing capacity",
                "time_horizon": "tactical",
                "action_deadline": "2027-06-01",
                "in_scope": ["supply chain"],
                "out_of_scope": ["M&A"],
                "stakeholders": ["board"],
                "use_case": "investment_thesis",
                "success_criteria": ["clear decision"],
                "constraints": ["budget"],
                "surfaced_assumptions": ["stable demand"],
                "exploration_prompts": ["what breaks it?"]
            }))
            .expect("valid framing answers"),
        }
    );

    let mut e1 = independent_event("e1", "Supplier ready", 0.6);
    e1.basis = Some("technical_feasibility".into());
    e1.base_rate = Some(0.5);
    e1.reference_class = Some("comparable suppliers".into());
    e1.sub_questions = vec![SubQuestion {
        question: "Can the supplier retool in time?".into(),
        estimate: 0.6,
        confidence: 0.7,
    }];
    e1.update_count = 2;
    let mut e2 = independent_event("e2", "v2 ships on time", 0.5);
    e2.depends_on = vec![EventDependency {
        parent_event_ids: vec!["e1".into()],
        conditionals: vec![0.2, 0.8],
    }];

    let _ = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![e1.clone(), e2.clone()],
            project_id: None,
        }
    );
    let _ = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "ACME".into(),
            linked_board_id: Some("board-acme".into()),
            clear_linked_board: None,
            linked_goal_id: Some("goal-acme".into()),
            clear_linked_goal: None,
            indicators: Some(vec![EarlyWarningIndicator {
                id: "ind-1".into(),
                label: "Lead time > 16 weeks".into(),
                target_event_id: Some("e1".into()),
                status: IndicatorStatus::Watching,
                note: Some("Check monthly supplier report".into()),
                trigger: None,
                evidence: None,
            }]),
            clear_tree: None,
        }
    );
    let _ = invoke_tool!(
        server,
        scenario_recompute_posteriors,
        PosteriorsRequest {
            events: vec![e1.clone(), e2.clone()],
            evidence: vec![PosteriorEvidenceEntry {
                event_id: "e1".into(),
                observed_probability: Some(0.9),
                occurred: None,
                likelihood_ratio: None,
            }],
            persist: Some(true),
            project_id: Some("ACME".into()),
        }
    );
    declare(&server, "fc-shape", vec![e1, e2]).await;
    let _ = invoke_tool!(
        server,
        scenario_score,
        ScoreRequest {
            forecast_id: "fc-shape".into(),
            outcomes: vec![
                OutcomeEntry {
                    event_id: "e1".into(),
                    occurred: true,
                },
                OutcomeEntry {
                    event_id: "e2".into(),
                    occurred: false,
                },
            ],
        }
    );

    let listed = invoke_tool!(server, scenario_project_list, ProjectListRequest {});
    assert_key_set(
        &listed,
        &[
            "changes",
            "count",
            "ontology",
            "projects",
            "provenance",
            "store_errors",
        ],
    );
    assert_eq!(listed["count"], 1);
    assert!(listed["changes"].is_u64());
    assert_eq!(listed["store_errors"], serde_json::json!([]));
    assert_key_set(&listed["provenance"], &["server", "tool", "version"]);
    assert_eq!(listed["provenance"]["tool"], "scenario_project_list");
    assert_eq!(listed["provenance"]["server"], "hkask-mcp-scenarios");
    assert_eq!(listed["provenance"]["version"], env!("CARGO_PKG_VERSION"));
    assert_key_set(&listed["ontology"], &["dc_type", "pko_procedure"]);
    assert_eq!(
        listed["ontology"]["pko_procedure"],
        "pko:ProcedureExecution"
    );
    assert_eq!(listed["ontology"]["dc_type"], "bibo:Report");

    let summary = &listed["projects"][0];
    assert_key_set(
        summary,
        &[
            "action_deadline",
            "created_at",
            "event_count",
            "focal_question",
            "has_framing",
            "indicator_count",
            "joint_probability",
            "last_tree_at",
            "linked_board_id",
            "linked_goal_id",
            "overdue_forecasts",
            "pending_forecasts",
            "project_id",
            "resolved_forecasts",
            "scenario_type",
            "subject",
            "time_horizon",
            "updated_at",
        ],
    );
    assert_eq!(summary["project_id"], "ACME");
    assert_eq!(summary["subject"], "ACME");
    assert_eq!(summary["has_framing"], true);
    assert_eq!(summary["focal_question"], "Will ACME ship v2 by Q4?");
    assert_eq!(summary["action_deadline"], "2027-06-01");
    assert_eq!(summary["time_horizon"], "tactical");
    assert_eq!(summary["scenario_type"], "strategic_decision");
    assert_eq!(summary["event_count"], 2);
    assert!(summary["joint_probability"].is_f64());
    assert_eq!(summary["linked_board_id"], "board-acme");
    assert_eq!(summary["linked_goal_id"], "goal-acme");
    assert_eq!(summary["indicator_count"], 1);
    assert_eq!(summary["pending_forecasts"], 0);
    assert_eq!(summary["overdue_forecasts"], 0);
    assert_eq!(summary["resolved_forecasts"], 2);
    assert!(summary["created_at"].is_string());
    assert!(summary["updated_at"].is_string());
    assert!(summary["last_tree_at"].is_string());

    let detail = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "ACME".into(),
        }
    );
    assert_key_set(
        &detail,
        &[
            "calibration",
            "changes",
            "created_at",
            "forecasts",
            "framing_document",
            "indicators",
            "last_tree",
            "last_tree_at",
            "linked_board_id",
            "linked_goal_id",
            "ontology",
            "project_id",
            "provenance",
            "subject",
            "update_history",
            "updated_at",
        ],
    );
    assert_eq!(detail["project_id"], "ACME");
    assert_eq!(detail["subject"], "ACME");
    assert_eq!(detail["linked_board_id"], "board-acme");
    assert_eq!(detail["linked_goal_id"], "goal-acme");
    assert!(detail["created_at"].is_string());
    assert!(detail["updated_at"].is_string());
    assert!(detail["last_tree_at"].is_string());
    assert!(detail["changes"].is_u64());
    assert_key_set(&detail["provenance"], &["server", "tool", "version"]);
    assert_eq!(detail["provenance"]["tool"], "scenario_project_get");
    assert_key_set(&detail["ontology"], &["dc_type", "pko_procedure"]);

    assert_key_set(
        &detail["framing_document"],
        &[
            "action_deadline",
            "constraints",
            "decision_at_stake",
            "exploration_prompts",
            "focal_question",
            "in_scope",
            "out_of_scope",
            "stakeholders",
            "success_criteria",
            "surfaced_assumptions",
            "time_horizon",
            "use_case",
        ],
    );
    assert_eq!(
        detail["framing_document"]["focal_question"],
        "Will ACME ship v2 by Q4?"
    );
    assert_eq!(detail["framing_document"]["time_horizon"], "tactical");
    assert_eq!(detail["framing_document"]["use_case"], "investment_thesis");
    assert_key_set(
        &detail["framing_document"]["stakeholders"][0],
        &[
            "include_as_persona",
            "likely_blind_spots",
            "primary_concern",
            "role",
        ],
    );

    let tree = &detail["last_tree"];
    assert_key_set(
        tree,
        &[
            "approximation_note",
            "event_count",
            "joint_probability",
            "nodes",
            "root_ids",
            "scenario_type",
            "subject",
            "time_horizon",
            "topo_order",
        ],
    );
    assert_eq!(tree["subject"], "ACME");
    assert_eq!(tree["time_horizon"], "strategic");
    assert_eq!(tree["scenario_type"], "strategic_decision");
    assert_eq!(tree["event_count"], 2);
    assert!(tree["joint_probability"].is_f64());
    assert!(tree["root_ids"].is_array());
    assert!(tree["topo_order"].is_array());
    assert!(tree["approximation_note"].is_null());
    let node = &tree["nodes"][0];
    assert_key_set(
        node,
        &[
            "base_rate",
            "basis",
            "certainty_distance",
            "certainty_tier",
            "deadline",
            "depends_on",
            "id",
            "marginal_probability",
            "name",
            "probability",
            "question",
            "reference_class",
            "scenario_type",
            "sub_questions",
            "subject",
            "time_horizon",
            "update_count",
        ],
    );
    assert_eq!(node["id"], "e1");
    assert_eq!(node["name"], "Supplier ready");
    assert!(node["question"].is_string());
    assert!(node["deadline"].is_string());
    assert_eq!(node["time_horizon"], "strategic");
    assert_eq!(node["scenario_type"], "strategic_decision");
    assert_eq!(node["subject"], "ACME");
    assert!(node["probability"].is_f64());
    assert!(node["marginal_probability"].is_f64());
    assert!(node["certainty_distance"].is_f64());
    assert!(node["certainty_tier"].is_string());
    assert_eq!(node["basis"], "technical_feasibility");
    assert_eq!(node["base_rate"], 0.5);
    assert_eq!(node["reference_class"], "comparable suppliers");
    assert!(node["update_count"].is_u64());
    assert_key_set(
        &node["sub_questions"][0],
        &["confidence", "estimate", "question"],
    );
    let dependent = tree["nodes"]
        .as_array()
        .expect("nodes")
        .iter()
        .find(|node| node["id"] == "e2")
        .expect("e2 node");
    assert_key_set(
        &dependent["depends_on"][0],
        &["conditionals", "parent_event_ids"],
    );

    let indicator = &detail["indicators"][0];
    assert_key_set(
        indicator,
        &["id", "label", "note", "status", "target_event_id"],
    );
    assert_eq!(indicator["id"], "ind-1");
    assert_eq!(indicator["status"], "watching");
    assert!(
        !detail["update_history"]
            .as_array()
            .expect("history")
            .is_empty()
    );
    assert_key_set(
        &detail["update_history"][0],
        &[
            "event_id",
            "method",
            "note",
            "posterior",
            "prior",
            "timestamp",
        ],
    );

    let forecasts = detail["forecasts"].as_array().expect("forecasts");
    assert_eq!(forecasts.len(), 2);
    for forecast in forecasts {
        assert_key_set(
            forecast,
            &[
                "deadline",
                "declared_at",
                "event_id",
                "event_name",
                "forecast_id",
                "is_overdue",
                "is_prospective",
                "outcome",
                "probability",
                "resolution_at",
                "resolved_at",
                "resolver",
                "subject",
            ],
        );
        assert_eq!(forecast["forecast_id"], "fc-shape");
        assert_eq!(forecast["subject"], "ACME");
        assert!(forecast["probability"].is_f64());
        assert!(forecast["deadline"].is_string());
        assert!(forecast["declared_at"].is_string());
        assert!(forecast["resolution_at"].is_string());
        assert_eq!(forecast["resolver"], "test-source");
        assert!(forecast["outcome"].is_boolean());
        assert!(forecast["resolved_at"].is_string());
        assert_eq!(forecast["is_prospective"], true);
        assert_eq!(forecast["is_overdue"], false);
    }

    let calibration = &detail["calibration"];
    assert_key_set(
        calibration,
        &[
            "evidence_status",
            "overall_brier",
            "resolved_forecasts",
            "signed_probability_error",
            "signed_probability_error_bin_min_count",
            "signed_probability_error_qualifying_bins",
            "signed_probability_error_sample_count",
            "total_forecasts",
            "unscored_resolved_forecasts",
        ],
    );
    assert_eq!(calibration["total_forecasts"], 2);
    assert_eq!(calibration["resolved_forecasts"], 2);
    assert_eq!(calibration["unscored_resolved_forecasts"], 0);
    assert!(calibration["overall_brier"].is_f64());
    assert!(calibration["signed_probability_error"].is_null());
    assert_eq!(calibration["signed_probability_error_sample_count"], 0);
    assert_eq!(
        calibration["signed_probability_error_qualifying_bins"],
        serde_json::json!([])
    );
    assert_eq!(calibration["signed_probability_error_bin_min_count"], 5);
    assert_eq!(calibration["evidence_status"], "insufficient");
}

#[tokio::test]
async fn decision_tools_refuse_invalid_inputs_through_public_seam() {
    let server = make_server();

    // S1: market_score_rationale rejects blank rationale as InvalidArgument
    let empty_rationale = server
        .market_score_rationale(Parameters(ScoreRationaleRequest {
            rationale: "   ".to_string(),
            forecast_probability: Some(0.65),
            question: Some("Will X ship?".to_string()),
        }))
        .await
        .expect_err("blank rationale must fail");
    assert_eq!(
        empty_rationale.kind,
        hkask_types::McpErrorKind::InvalidArgument,
        "{empty_rationale}"
    );

    // S1: valid rationale with NoopInferencePort / unset decision model fails visibly (never Internal)
    let unconfigured_eqm = server
        .market_score_rationale(Parameters(ScoreRationaleRequest {
            rationale: "Historical base rate is 35% over 40 comparable launches.".to_string(),
            forecast_probability: Some(0.35),
            question: Some("Will X ship?".to_string()),
        }))
        .await
        .expect_err("unconfigured decision model / noop port must fail visibly");
    assert_ne!(
        unconfigured_eqm.kind,
        hkask_types::McpErrorKind::Internal,
        "{unconfigured_eqm}"
    );

    // S2: mcda_weight_score rejects blank question, empty criteria, empty alternatives, and bad weighting_method
    let valid_criterion = || McdaCriterion {
        name: "Latency".to_string(),
        r#type: CriterionType::Cost,
        description: "p95 response time".to_string(),
    };
    let valid_alt = || McdaAlternative {
        name: "Option A".to_string(),
        description: "In-process".to_string(),
    };

    for (label, req) in [
        (
            "blank question",
            WeightScoreRequest {
                decision_question: "  ".to_string(),
                criteria: vec![valid_criterion()],
                alternatives: vec![valid_alt()],
                weighting_method: "direct".to_string(),
            },
        ),
        (
            "empty criteria",
            WeightScoreRequest {
                decision_question: "Pick runtime".to_string(),
                criteria: vec![],
                alternatives: vec![valid_alt()],
                weighting_method: "direct".to_string(),
            },
        ),
        (
            "empty alternatives",
            WeightScoreRequest {
                decision_question: "Pick runtime".to_string(),
                criteria: vec![valid_criterion()],
                alternatives: vec![],
                weighting_method: "swing".to_string(),
            },
        ),
        (
            "invalid weighting_method",
            WeightScoreRequest {
                decision_question: "Pick runtime".to_string(),
                criteria: vec![valid_criterion()],
                alternatives: vec![valid_alt()],
                weighting_method: "random".to_string(),
            },
        ),
    ] {
        let err = server
            .mcda_weight_score(Parameters(req))
            .await
            .expect_err(&format!("{label} must fail"));
        assert_eq!(
            err.kind,
            hkask_types::McpErrorKind::InvalidArgument,
            "{label}: {err}"
        );
    }
}

#[tokio::test]
async fn scenario_quantify_refuses_a_tree_for_a_different_project_subject() {
    let server = make_server();
    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("p1".into()),
            answers: Default::default(),
        }
    );

    let mut event = independent_event("evt-x", "Other event", 0.4);
    event.subject = "OTHER".to_string();
    let error = server
        .scenario_quantify(Parameters(QuantifyRequest {
            events: vec![event],
            project_id: Some("p1".into()),
        }))
        .await
        .expect_err("a tree for another subject must be refused");
    assert_eq!(
        error.kind,
        hkask_types::McpErrorKind::FailedPrecondition,
        "{error:?}"
    );
    assert!(error.message.contains("ACME"), "{error:?}");
    assert!(error.message.contains("OTHER"), "{error:?}");

    let project = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "p1".into()
        }
    );
    assert!(
        project["last_tree"].is_null(),
        "the refused tree must not be persisted: {project}"
    );
}

#[tokio::test]
async fn re_framing_a_project_clears_the_old_subjects_tree_and_history() {
    let server = make_server();
    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("p1".into()),
            answers: Default::default(),
        }
    );
    let event = independent_event("evt-1", "ACME event", 0.3);
    let _ = invoke_tool!(
        server,
        scenario_quantify,
        QuantifyRequest {
            events: vec![event],
            project_id: Some("p1".into()),
        }
    );

    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "OTHER".into(),
            project_id: Some("p1".into()),
            answers: Default::default(),
        }
    );

    let project = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "p1".into()
        }
    );
    assert_eq!(project["subject"].as_str(), Some("OTHER"), "{project}");
    assert!(
        project["last_tree"].is_null(),
        "the old subject's tree must be cleared: {project}"
    );
    assert_eq!(
        project["update_history"].as_array().map(Vec::len),
        Some(0),
        "the old subject's belief history must be cleared: {project}"
    );
}

#[tokio::test]
async fn scenario_project_update_rejects_blank_indicator_label() {
    let server = make_server();
    let indicator: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-blank",
        "label": " "
    }))
    .expect("the legacy indicator shape deserializes with defaults");
    let error = server
        .scenario_project_update(Parameters(ProjectUpdateRequest {
            project_id: "missing".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![indicator]),
            clear_tree: None,
        }))
        .await
        .expect_err("a blank indicator label must be rejected before project lookup");
    assert!(
        matches!(error.kind, hkask_types::McpErrorKind::InvalidArgument),
        "a blank label is a caller-input defect, got: {error:?}"
    );
    assert!(
        error.message.contains("label must be non-empty"),
        "the error must name the defect, got: {error:?}"
    );
}

#[tokio::test]
async fn framing_evidence_ledger_is_additive_and_round_trips_through_public_tools() {
    let server = make_server();

    let legacy = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("legacy-framing".into()),
            answers: serde_json::from_value(framing_answers()).expect("legacy answers"),
        }
    );
    assert!(
        legacy["framing_document"].get("evidence_ledger").is_none(),
        "an empty ledger must not change the legacy wire shape: {legacy}"
    );

    let entry = serde_json::json!({
        "claim": "Supplier lead times are rising",
        "source_refs": ["supplier-report-2026-12"],
        "population_protocol": "all active suppliers, monthly",
        "observed_at": "2026-12-01T00:00:00Z",
        "basis": "observed",
        "uncertainty": "one reporting period only",
        "confidence": "low",
        "conflicts": ["expediting requests may be selective"]
    });
    let parsed = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("ledger-framing".into()),
            answers: serde_json::from_value(serde_json::json!({
                "focal_question": "Will lead times disrupt ACME?",
                "evidence_ledger": [entry.clone()]
            }))
            .expect("ledger answers deserialize"),
        }
    );
    assert_eq!(
        parsed["framing_document"]["evidence_ledger"],
        serde_json::json!([entry.clone()]),
        "the frame response must carry evidence strength, not event likelihood: {parsed}"
    );

    let detail = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "ledger-framing".into(),
        }
    );
    assert_eq!(
        detail["framing_document"]["evidence_ledger"],
        serde_json::json!([entry]),
        "the persisted project must round-trip the same ledger: {detail}"
    );
}

#[tokio::test]
async fn complete_indicator_trigger_and_evidence_round_trip_without_changing_legacy_keys() {
    let legacy: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-legacy",
        "label": "Lead time > 16 weeks",
        "target_event_id": "evt-1",
        "status": "watching",
        "note": "Check monthly"
    }))
    .expect("legacy indicator deserializes");
    let legacy_wire = serde_json::to_value(&legacy).expect("legacy indicator serializes");
    assert_eq!(
        legacy_wire,
        serde_json::json!({
            "id": "ind-legacy",
            "label": "Lead time > 16 weeks",
            "target_event_id": "evt-1",
            "status": "watching",
            "note": "Check monthly"
        }),
        "old records must keep their exact wire keys: {legacy_wire}"
    );

    let trigger = serde_json::json!({
        "measure": "median supplier lead time",
        "threshold": "> 16 weeks for two consecutive months",
        "review_at": "2027-01-15T12:00:00Z",
        "owner": "procurement lead",
        "action": "convene the contingent sourcing review"
    });
    let evidence = serde_json::json!({
        "confidence": "unknown",
        "basis": "assumed",
        "source_refs": ["supplier-report-2026-12"],
        "discriminating_observation": "two monthly reports above threshold",
        "residual_risk": "reports may lag the actual disruption"
    });
    let complete: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-complete",
        "label": "Sustained lead-time breach",
        "trigger": trigger.clone(),
        "evidence": evidence.clone()
    }))
    .expect("complete trigger and evidence deserialize");
    let complete_wire = serde_json::to_value(&complete).expect("complete indicator serializes");
    assert_eq!(complete_wire["trigger"], trigger);
    assert_eq!(
        complete_wire["evidence"], evidence,
        "unknown confidence is retained as unverified, not rejected or checked: {complete_wire}"
    );

    let server = make_server();
    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("indicator-project".into()),
            answers: Default::default(),
        }
    );
    let updated = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "indicator-project".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![complete]),
            clear_tree: None,
        }
    );
    assert_eq!(
        updated["indicators"][0]["trigger"],
        complete_wire["trigger"]
    );
    assert_eq!(
        updated["indicators"][0]["evidence"],
        complete_wire["evidence"]
    );
}

#[test]
fn incomplete_trigger_and_evidence_objects_are_refused_by_serde() {
    let incomplete_trigger = serde_json::from_value::<EarlyWarningIndicator>(serde_json::json!({
        "id": "ind-incomplete-trigger",
        "label": "Incomplete trigger",
        "trigger": {
            "measure": "lead time",
            "threshold": "> 16 weeks",
            "review_at": "2027-01-15T12:00:00Z",
            "owner": "procurement lead"
        }
    }));
    assert!(
        incomplete_trigger.is_err(),
        "a trigger missing action must not deserialize: {incomplete_trigger:?}"
    );

    let incomplete_evidence = serde_json::from_value::<EarlyWarningIndicator>(serde_json::json!({
        "id": "ind-incomplete-evidence",
        "label": "Incomplete evidence",
        "evidence": {
            "confidence": "unknown",
            "basis": "assumed",
            "source_refs": [],
            "discriminating_observation": "two reports above threshold"
        }
    }));
    assert!(
        incomplete_evidence.is_err(),
        "evidence missing residual_risk must not deserialize: {incomplete_evidence:?}"
    );
}

#[tokio::test]
async fn scenario_project_update_rejects_invalid_trigger_review_at() {
    let server = make_server();
    let indicator: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-bad-review",
        "label": "Bad review timestamp",
        "trigger": {
            "measure": "lead time",
            "threshold": "> 16 weeks",
            "review_at": "next month",
            "owner": "procurement lead",
            "action": "review sourcing"
        }
    }))
    .expect("the timestamp's format is validated by the tool, not serde");
    let error = server
        .scenario_project_update(Parameters(ProjectUpdateRequest {
            project_id: "missing".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![indicator]),
            clear_tree: None,
        }))
        .await
        .expect_err("an invalid review_at must be rejected before project lookup");
    assert_eq!(
        error.kind,
        hkask_types::McpErrorKind::InvalidArgument,
        "{error:?}"
    );
    assert!(error.message.contains("review_at"), "{error:?}");
    assert!(error.message.contains("RFC 3339"), "{error:?}");
}

#[tokio::test]
async fn scenario_project_update_rejects_blank_trigger_required_strings() {
    let server = make_server();
    let indicator: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-blank-owner",
        "label": "Blank owner",
        "trigger": {
            "measure": "lead time",
            "threshold": "> 16 weeks",
            "review_at": "2027-01-15T12:00:00Z",
            "owner": " ",
            "action": "review sourcing"
        }
    }))
    .expect("blank strings are validated by the tool, not serde");
    let error = server
        .scenario_project_update(Parameters(ProjectUpdateRequest {
            project_id: "missing".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![indicator]),
            clear_tree: None,
        }))
        .await
        .expect_err("a blank trigger owner must be rejected before project lookup");
    assert_eq!(
        error.kind,
        hkask_types::McpErrorKind::InvalidArgument,
        "{error:?}"
    );
    assert!(error.message.contains("owner"), "{error:?}");
    assert!(error.message.contains("non-empty"), "{error:?}");
}

#[tokio::test]
async fn scenario_frame_document_rejects_blank_evidence_claim() {
    let server = make_server();
    let error = server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("blank-evidence-claim".into()),
            answers: serde_json::from_value(serde_json::json!({
                "evidence_ledger": [{
                    "claim": " ",
                    "source_refs": ["report"],
                    "population_protocol": "monthly",
                    "observed_at": "2026-12-01T00:00:00Z",
                    "basis": "observed",
                    "uncertainty": "one period",
                    "confidence": "low",
                    "conflicts": []
                }]
            }))
            .expect("blank claim deserializes before validation"),
        }))
        .await
        .expect_err("a blank evidence claim must be rejected");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(error.message.contains("claim"), "{error:?}");
}

#[tokio::test]
async fn scenario_frame_document_rejects_empty_evidence_source_refs() {
    let server = make_server();
    let error = server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("empty-evidence-sources".into()),
            answers: serde_json::from_value(serde_json::json!({
                "evidence_ledger": [{
                    "claim": "Supplier lead times are rising",
                    "source_refs": [],
                    "population_protocol": "monthly",
                    "observed_at": "2026-12-01T00:00:00Z",
                    "basis": "observed",
                    "uncertainty": "one period",
                    "confidence": "low",
                    "conflicts": []
                }]
            }))
            .expect("empty source refs deserialize before validation"),
        }))
        .await
        .expect_err("empty evidence source refs must be rejected");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(error.message.contains("source_refs"), "{error:?}");
}

#[tokio::test]
async fn scenario_frame_document_rejects_invalid_evidence_observed_at() {
    let server = make_server();
    let error = server
        .scenario_frame_document(Parameters(FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("invalid-evidence-time".into()),
            answers: serde_json::from_value(serde_json::json!({
                "evidence_ledger": [{
                    "claim": "Supplier lead times are rising",
                    "source_refs": ["report"],
                    "population_protocol": "monthly",
                    "observed_at": "yesterday",
                    "basis": "observed",
                    "uncertainty": "one period",
                    "confidence": "low",
                    "conflicts": []
                }]
            }))
            .expect("invalid observed_at deserializes before validation"),
        }))
        .await
        .expect_err("an invalid evidence observed_at must be rejected");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(error.message.contains("observed_at"), "{error:?}");
    assert!(error.message.contains("RFC 3339"), "{error:?}");
}

#[tokio::test]
async fn scenario_project_update_rejects_empty_trigger_source_refs() {
    let server = make_server();
    let indicator: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-empty-sources",
        "label": "Empty evidence sources",
        "trigger": {
            "measure": "lead time",
            "threshold": "> 16 weeks",
            "review_at": "2027-01-15T12:00:00Z",
            "owner": "procurement lead",
            "action": "review sourcing"
        },
        "evidence": {
            "confidence": "unknown",
            "basis": "assumed",
            "source_refs": [],
            "discriminating_observation": "two reports",
            "residual_risk": "reporting lag"
        }
    }))
    .expect("empty source refs deserialize before tool validation");
    let error = server
        .scenario_project_update(Parameters(ProjectUpdateRequest {
            project_id: "missing".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![indicator]),
            clear_tree: None,
        }))
        .await
        .expect_err("empty trigger source refs must be rejected before project lookup");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
    assert!(error.message.contains("source_refs"), "{error:?}");
}

#[tokio::test]
async fn rendered_indicator_shape_merges_with_legacy_and_round_trips() {
    let server = make_server();
    let _ = invoke_tool!(
        server,
        scenario_frame_document,
        FrameDocumentRequest {
            subject: "ACME".into(),
            project_id: Some("merge-indicators".into()),
            answers: Default::default(),
        }
    );
    let keep: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-keep",
        "label": "Keep legacy",
        "note": "retain this signpost"
    }))
    .expect("legacy indicator deserializes");
    let old_shared: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-shared",
        "label": "Old shared label"
    }))
    .expect("shared legacy indicator deserializes");
    let _ = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "merge-indicators".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![keep.clone(), old_shared]),
            clear_tree: None,
        }
    );

    let rendered_shared: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-shared",
        "label": "New shared label",
        "target_event_id": "evt-1",
        "status": "watching",
        "note": "rendered note",
        "trigger": {
            "measure": "lead time",
            "threshold": "> 16 weeks",
            "review_at": "2027-01-15T12:00:00Z",
            "owner": "procurement",
            "action": "review sourcing"
        },
        "evidence": {
            "confidence": "unknown",
            "basis": "assumed",
            "source_refs": ["report"],
            "discriminating_observation": "two reports",
            "residual_risk": "reporting lag"
        }
    }))
    .expect("the rendered wire shape deserializes without a mapping shim");
    let rendered_new: EarlyWarningIndicator = serde_json::from_value(serde_json::json!({
        "id": "ind-new",
        "label": "New indicator"
    }))
    .expect("a new rendered indicator deserializes");

    let updated = invoke_tool!(
        server,
        scenario_project_update,
        ProjectUpdateRequest {
            project_id: "merge-indicators".into(),
            linked_board_id: None,
            clear_linked_board: None,
            linked_goal_id: None,
            clear_linked_goal: None,
            indicators: Some(vec![keep, rendered_shared, rendered_new]),
            clear_tree: None,
        }
    );
    let indicators = updated["indicators"]
        .as_array()
        .expect("updated indicators are an array");
    assert_eq!(indicators.len(), 3, "legacy keep + replaced shared + new");
    assert!(
        indicators
            .iter()
            .any(|row| row["id"].as_str() == Some("ind-keep")),
        "the unrelated legacy signpost must survive the merge: {updated}"
    );
    let shared = indicators
        .iter()
        .find(|row| row["id"].as_str() == Some("ind-shared"))
        .expect("the shared indicator remains present");
    assert_eq!(shared["label"], serde_json::json!("New shared label"));
    assert_eq!(shared["target_event_id"], serde_json::json!("evt-1"));
    assert_eq!(shared["trigger"]["measure"], serde_json::json!("lead time"));
    assert!(
        indicators
            .iter()
            .any(|row| row["id"].as_str() == Some("ind-new")),
        "the new rendered indicator must persist: {updated}"
    );

    let detail = invoke_tool!(
        server,
        scenario_project_get,
        ProjectGetRequest {
            project_id: "merge-indicators".into(),
        }
    );
    assert_eq!(
        detail["indicators"], updated["indicators"],
        "the public read-back must return the same merged wire objects"
    );
}
