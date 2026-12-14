use super::*;

fn fully_measured_coverage() -> crate::loops::SensorCoverage {
    crate::loops::SensorCoverage {
        measured: vec![crate::loops::SignalMetric::ToolReliability],
        ..Default::default()
    }
}

/// Records board deliveries so the skill-feedback routing contract can be
/// asserted without a real kanban server.
struct RecordingEscalationSink {
    calls: std::sync::Mutex<Vec<(String, f64, String)>>,
}

impl RecordingEscalationSink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: std::sync::Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<(String, f64, String)> {
        self.calls.lock().expect("calls").clone()
    }
}

struct FailingEscalationSink {
    calls: std::sync::atomic::AtomicUsize,
}

impl FailingEscalationSink {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            calls: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for FailingEscalationSink {
    async fn try_persist_alert(
        &self,
        _output: &str,
        _confidence: f64,
        _error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(crate::AlertPersistError::BoardWrite(
            "board unavailable".to_string(),
        ))
    }
}

async fn seed_label_validity(ledger: &Arc<TokioRwLock<RegulationLedger>>) {
    let ledger = ledger.read().await;
    for _ in 0..5 {
        ledger
            .record_skill_span(
                "demo-skill",
                crate::runtime::SkillPhase::Outcome,
                serde_json::json!({ "success": true }),
            )
            .await;
    }
    for _ in 0..3 {
        ledger
            .record_skill_span(
                "demo-skill",
                crate::runtime::SkillPhase::OperatorFeedback,
                serde_json::json!({ "accepted": false, "note": "missed intent" }),
            )
            .await;
    }
    ledger
        .record_cycle(0, 0, &crate::loops::LoopMetrics::default())
        .await;
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for RecordingEscalationSink {
    async fn try_persist_alert(
        &self,
        output: &str,
        confidence: f64,
        error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        self.calls.lock().expect("calls").push((
            output.to_string(),
            confidence,
            error_context.to_string(),
        ));
        Ok(crate::AlertDeliveryOutcome::Confirmed(Some(
            "card-1".to_string(),
        )))
    }
}

/// expect: "Cycle activity without causal verification stays OutcomeTrust::Unverified" [P9]
#[test]
fn loop_cycles_stay_outcome_unverified() {
    let empty = RegulationHealth::default();
    let active = RegulationHealth {
        total_cycles: 10,
        ..Default::default()
    };
    for health in [empty, active] {
        assert_eq!(
            MetacognitionLoop::compute_loop_view(&health, crate::loops::SenseReading::Empty, 0)
                .outcome_trust,
            crate::loops::OutcomeTrust::Unverified
        );
    }
}

/// The health snapshot carries the delivery/outcome split from the latest
/// recorded cycle, with unknown outcome coverage preserved as `None`.
#[tokio::test]
async fn snapshot_carries_delivery_and_outcome_metrics() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    let metrics = crate::loops::LoopMetrics {
        delivery_coverage: 0.75,
        outcome_coverage: Some(0.5),
        outcome_pending: 1,
        outcome_not_applicable: 2,
        outcome_unknown: 3,
        ..Default::default()
    };
    ledger.read().await.record_cycle(2, 0, &metrics).await;

    let loop_ = MetacognitionLoop::new(ledger);
    loop_.tick().await;
    let snapshot = loop_.last_snapshot_blocking().expect("ticked snapshot");

    assert_eq!(snapshot.delivery_coverage, Some(0.75));
    assert_eq!(snapshot.outcome_coverage, Some(0.5));
    assert_eq!(snapshot.outcome_pending, 1);
    assert_eq!(snapshot.outcome_not_applicable, 2);
    assert_eq!(snapshot.outcome_unknown, 3);
}

/// expect: "MetacognitionLoop::with_set_points adopts SetPoints::variety_max_deficit (REF-03)" [P0]
#[test]
fn with_set_points_syncs_variety_deficit_threshold() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::with_threshold(100)));
    let sp = crate::set_points::SetPoints {
        variety_max_deficit: 42.0,
        ..Default::default()
    };
    let loop_ = MetacognitionLoop::new(ledger).with_set_points(&sp);
    assert_eq!(loop_.config.variety_deficit_threshold, 42);
}

/// The LoopView reads the live cycle demand: cycles with all deviations
/// dispositioned (or none) read Producing/Homeostatic; cycles with
/// undispositioned deviations read Stalled/Broken — the sensed-but-dropped
/// class surfaces as a defect, never as "unobserved" (observed live
/// 2026-11-02: weeks of `deviations: 1, advisories_computed: 0` read
/// `unobserved` while a below-threshold native-first rate was silently
/// dropped by the policy).
#[test]
fn loop_view_reads_the_live_cycle_demand() {
    let met = RegulationHealth {
        total_cycles: 10,
        last_cycle_completed_at: Some(chrono::Utc::now()),
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&met, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Producing);
    assert_eq!(view.reading, crate::loops::Reading::Homeostatic);

    let strained = RegulationHealth {
        total_cycles: 10,
        last_cycle_deviations: 1,
        last_cycle_completed_at: Some(chrono::Utc::now()),
        ..Default::default()
    };
    let view =
        MetacognitionLoop::compute_loop_view(&strained, crate::loops::SenseReading::Partial, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Escalating);
    assert_eq!(view.reading, crate::loops::Reading::Strained);

    let defect = RegulationHealth {
        total_cycles: 10,
        last_cycle_deviations: 1,
        last_cycle_undispositioned: 1,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&defect, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);

    let never = RegulationHealth::default();
    let view = MetacognitionLoop::compute_loop_view(&never, crate::loops::SenseReading::Idle, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::NotProducing);
    assert_eq!(view.reading, crate::loops::Reading::WiringClosed);
}

/// expect: "A typed disposition whose delivery was not retained reads Stalled/Broken, even with zero undispositioned deviations"
#[test]
fn loop_view_treats_delivery_failure_as_broken() {
    let lost = RegulationHealth {
        total_cycles: 10,
        last_cycle_delivery_failures: 1,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&lost, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);

    // Mixed: one deviation typed-but-undelivered, another undispositioned.
    let mixed = RegulationHealth {
        total_cycles: 10,
        last_cycle_deviations: 2,
        last_cycle_undispositioned: 1,
        last_cycle_delivery_failures: 1,
        last_cycle_completed_at: Some(chrono::Utc::now()),
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&mixed, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);
}

/// expect: "A cycle that stopped ticking cannot keep a Homeostatic reading"
#[test]
fn loop_view_treats_stalled_cycle_as_wiring_closed() {
    let stale = RegulationHealth {
        total_cycles: 10,
        last_cycle_completed_at: Some(chrono::Utc::now() - chrono::Duration::seconds(60)),
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&stale, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.liveness_trust, crate::loops::LivenessTrust::Stale);
    assert_eq!(view.reading, crate::loops::Reading::WiringClosed);
}

/// expect: "A legacy health record without a cycle timestamp is not proof of a live loop"
#[test]
fn loop_view_treats_missing_cycle_timestamp_as_wiring_closed() {
    let legacy = RegulationHealth {
        total_cycles: 10,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&legacy, crate::loops::SenseReading::Empty, 0);
    assert_eq!(view.liveness_trust, crate::loops::LivenessTrust::Stale);
    assert_eq!(view.reading, crate::loops::Reading::WiringClosed);
}

/// expect: "A configured sensor that cannot be read makes LoopView Broken, not Homeostatic"
#[test]
fn loop_view_treats_sensor_fault_as_broken() {
    let health = RegulationHealth {
        total_cycles: 10,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&health, crate::loops::SenseReading::Fault, 0);
    assert_eq!(view.reading, crate::loops::Reading::Broken);
    assert_eq!(view.panel_absence, crate::loops::SenseReading::Fault);
}

/// expect: "No data yet is Unobserved, never a fabricated healthy zero"
#[test]
fn loop_view_treats_no_data_and_unknown_as_unobserved() {
    let health = RegulationHealth {
        total_cycles: 10,
        ..Default::default()
    };
    for reading in [
        crate::loops::SenseReading::Idle,
        crate::loops::SenseReading::Unknown,
    ] {
        let view = MetacognitionLoop::compute_loop_view(&health, reading, 0);
        assert_eq!(view.reading, crate::loops::Reading::Unobserved);
    }
}

/// Mixed coverage must preserve both sides of the feedback contract: a
/// measured homeostatic cycle remains an observation, and a measured defect
/// remains Broken even when a sibling sensor is quiet.
#[test]
fn loop_view_partial_coverage_keeps_demand_visible() {
    let met = RegulationHealth {
        total_cycles: 10,
        last_cycle_completed_at: Some(chrono::Utc::now()),
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&met, crate::loops::SenseReading::Partial, 0);
    assert_eq!(view.reading, crate::loops::Reading::Homeostatic);

    let defect = RegulationHealth {
        total_cycles: 10,
        last_cycle_completed_at: Some(chrono::Utc::now()),
        last_cycle_undispositioned: 1,
        ..Default::default()
    };
    let view =
        MetacognitionLoop::compute_loop_view(&defect, crate::loops::SenseReading::Partial, 0);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);
}

/// expect: "Operator acceptance uses the emitted boolean payload and excludes malformed observations."
#[test]
fn operator_acceptance_reads_the_writer_contract() {
    let spans = [
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: crate::runtime::SkillPhase::OperatorFeedback,
            payload: OperatorFeedbackObservation::new(true, None).into_payload(),
        },
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: crate::runtime::SkillPhase::OperatorFeedback,
            payload: OperatorFeedbackObservation::new(false, None).into_payload(),
        },
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: crate::runtime::SkillPhase::OperatorFeedback,
            payload: serde_json::json!({"note": "missing disposition"}),
        },
    ];

    let observations = operator_acceptance_observations(&spans);
    assert_eq!(observations, vec![true, false]);
    assert_eq!(observed_rate(&observations), 0.5);
    assert!(operator_acceptance_observations(&spans[2..]).is_empty());
}

/// expect: "Malformed feedback cannot satisfy the drift loop's minimum-sample gate."
#[tokio::test]
async fn malformed_feedback_does_not_create_a_false_drift_window() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for index in 0..10 {
            let payload = match index {
                0 => OperatorFeedbackObservation::new(true, None).into_payload(),
                5 => OperatorFeedbackObservation::new(false, None).into_payload(),
                _ => serde_json::json!({"note": "missing accepted field"}),
            };
            ledger
                .record_skill_span("tdd", crate::runtime::SkillPhase::OperatorFeedback, payload)
                .await;
        }
    }
    let loop_ = MetacognitionLoop::with_config(
        ledger,
        MetacognitionConfig {
            feedback_drift_min_samples: 10,
            feedback_drift_window: 5,
            ..Default::default()
        },
    );

    loop_.tick().await;

    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("tick stores a snapshot")
            .escalation_count,
        0,
        "two valid observations cannot become a ten-sample drift window"
    );
}

/// Malformed outcome payloads are unavailable observations: they neither
/// satisfy the sample gate nor become failed work in a valid success window.
#[tokio::test]
async fn malformed_outcomes_are_unavailable_to_drift_sensing() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for index in 0..10 {
            let payload = match index {
                0 => serde_json::json!({"success": true}),
                5 => serde_json::json!({"success": false}),
                _ => serde_json::json!({"note": "missing success field"}),
            };
            ledger
                .record_skill_span("sparse-skill", crate::runtime::SkillPhase::Outcome, payload)
                .await;
        }
        for index in 0..14 {
            let payload = if index < 11 {
                serde_json::json!({"success": true})
            } else {
                serde_json::json!({"note": "missing success field"})
            };
            ledger
                .record_skill_span(
                    "denominator-skill",
                    crate::runtime::SkillPhase::Outcome,
                    payload,
                )
                .await;
        }
    }
    let loop_ = MetacognitionLoop::with_config(
        ledger,
        MetacognitionConfig {
            feedback_drift_min_samples: 10,
            feedback_drift_window: 5,
            ..Default::default()
        },
    );

    loop_.tick().await;

    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("tick stores a snapshot")
            .escalation_count,
        0,
        "malformed outcomes create neither a false window nor a false decline"
    );
}

/// The health snapshot carries the native-first drift reading from the
/// ledger's rolling window — the reading the curator status surface
/// renders — and an empty window stays `None`, never a fabricated rate
/// (an unmeasured window read as perfect instrument compliance).
#[tokio::test]
async fn snapshot_carries_the_native_first_drift_reading() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        ledger.record_agent_turn(true, true).await; // substantive, native-first
        ledger.record_agent_turn(true, false).await; // substantive, instrumented
        ledger.record_agent_turn(false, true).await; // non-substantive: not recorded
    }
    let loop_ = MetacognitionLoop::with_config(ledger, MetacognitionConfig::default());
    loop_.tick().await;
    let snapshot = loop_
        .last_snapshot_blocking()
        .expect("tick stores a snapshot");
    assert_eq!(snapshot.native_first_rate, Some((0.5, 2)));

    let empty = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    let loop_ = MetacognitionLoop::with_config(empty, MetacognitionConfig::default());
    loop_.tick().await;
    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("tick stores a snapshot")
            .native_first_rate,
        None,
        "an empty window is no data, never a fabricated 0.0"
    );
}

#[tokio::test]
async fn label_validity_divergence_alerts_when_outcome_high_and_operator_low() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for _ in 0..5 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    crate::runtime::SkillPhase::Outcome,
                    serde_json::json!({ "success": true }),
                )
                .await;
            ledger
                .record_skill_span(
                    "demo-skill",
                    crate::runtime::SkillPhase::OperatorFeedback,
                    serde_json::json!({ "accepted": false, "note": "rubric missed intent" }),
                )
                .await;
        }
    }
    let config = MetacognitionConfig {
        feedback_drift_min_samples: 5,
        feedback_drift_window: 5,
        ..MetacognitionConfig::default()
    };
    let loop_ = MetacognitionLoop::with_config(ledger, config);
    loop_.tick().await;
    let snapshot = loop_
        .last_snapshot_blocking()
        .expect("tick stores a snapshot");
    assert_eq!(
        snapshot.escalation_count, 1,
        "100% outcome vs 0% operator acceptance must fire a label-validity divergence alert"
    );
}

#[tokio::test]
async fn label_validity_divergence_fires_under_default_config_at_gemba_cadence() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for _ in 0..5 {
            ledger
                .record_skill_span(
                    "gemba-skill",
                    crate::runtime::SkillPhase::Outcome,
                    serde_json::json!({ "success": true }),
                )
                .await;
        }
        // Only 2 operator observations: below default floor (3), must stay silent.
        for _ in 0..2 {
            ledger
                .record_skill_span(
                    "gemba-skill",
                    crate::runtime::SkillPhase::OperatorFeedback,
                    serde_json::json!({ "accepted": false, "note": "missed intent" }),
                )
                .await;
        }
    }
    let loop_ = MetacognitionLoop::with_config(Arc::clone(&ledger), MetacognitionConfig::default());
    loop_.tick().await;
    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("snapshot")
            .escalation_count,
        0,
        "2 operator observations must stay below default label_validity_min_operator_samples=3"
    );

    // Third operator observation crosses the floor (1/3 accepted = 33% <= 50% vs 100% outcome).
    ledger
        .read()
        .await
        .record_skill_span(
            "gemba-skill",
            crate::runtime::SkillPhase::OperatorFeedback,
            serde_json::json!({ "accepted": true, "note": "worked once" }),
        )
        .await;
    loop_.tick().await;
    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("snapshot")
            .escalation_count,
        1,
        "default config must fire label-validity divergence at 5 outcomes + 3 operator reviews"
    );
}

#[tokio::test]
async fn snapshot_carries_advisory_forecast() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    let forecast = crate::InferenceHealthForecast {
        horizon_secs: 60,
        timeout_probability: 0.2,
        saturation_probability: 0.4,
        confidence: 0.5,
        basis: crate::ForecastBasis {
            sample_count: 5,
            timeout_event_ewma: 0.2,
            saturation_event_ewma: 0.4,
            timeout_level: 1.0,
            saturation_utilization: 0.5,
            calibrated: false,
        },
    };
    let slot = Arc::new(parking_lot::RwLock::new(Some(forecast.clone())));
    let loop_ = MetacognitionLoop::new(ledger).with_inference_forecast_source(slot);
    loop_.tick().await;
    assert_eq!(
        loop_
            .last_snapshot_blocking()
            .expect("snapshot")
            .inference_forecast,
        Some(forecast)
    );
}

/// expect: "A skill feedback drift reaches the review board with its condition, rates, and next action"
#[tokio::test(start_paused = true)]
async fn feedback_drift_reaches_board_with_condition_and_context() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for index in 0..10 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    crate::runtime::SkillPhase::Outcome,
                    serde_json::json!({ "success": index < 5 }),
                )
                .await;
        }
    }
    let sink = RecordingEscalationSink::new();
    let loop_ = MetacognitionLoop::with_config(
        ledger,
        MetacognitionConfig {
            feedback_drift_min_samples: 5,
            feedback_drift_window: 5,
            ..MetacognitionConfig::default()
        },
    );
    loop_.set_alert_escalation_sink(Some(sink.clone()));
    loop_.tick().await;

    let calls = sink.calls();
    assert_eq!(calls.len(), 1, "one drift condition: {calls:?}");
    let (output, confidence, context) = &calls[0];
    assert!(
        output.starts_with("skill_feedback_drift:demo-skill — "),
        "the condition key is the output prefix: {output}"
    );
    assert!(
        output.contains("review the skill's feedback trend and rubric"),
        "the card names the next action: {output}"
    );
    assert_eq!(*confidence, 0.5);
    let context: serde_json::Value = serde_json::from_str(context).expect("context JSON");
    assert_eq!(context["kind"], "skill_feedback_drift");
    assert_eq!(context["channel"], "outcome");
    assert_eq!(context["prior_rate"], 1.0);
    assert_eq!(context["current_rate"], 0.0);
    assert_eq!(context["prior_samples"], 5);
    assert_eq!(context["current_samples"], 5);
    assert_eq!(context["condition"], "skill_feedback_drift:demo-skill");
    assert!(
        context.get("recovery_signal").is_none(),
        "skill feedback is manual-review-only: no self-recovery signal"
    );

    // The same persistent drift is delivered again on the next tick: the
    // board's condition dedupe, not a metacognition-side suppression, owns
    // card identity. Suppressing the call would hide Review→In Progress
    // re-degradation, which the board detects only when called.
    loop_.tick().await;
    let calls = sink.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, calls[1].0);
}

/// expect: "A label-validity divergence reaches the review board under its own condition"
#[tokio::test]
async fn label_validity_reaches_board_with_distinct_condition() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for _ in 0..5 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    crate::runtime::SkillPhase::Outcome,
                    serde_json::json!({ "success": true }),
                )
                .await;
        }
        for _ in 0..3 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    crate::runtime::SkillPhase::OperatorFeedback,
                    serde_json::json!({ "accepted": false, "note": "missed intent" }),
                )
                .await;
        }
    }
    let sink = RecordingEscalationSink::new();
    let loop_ = MetacognitionLoop::with_config(ledger, MetacognitionConfig::default());
    loop_.set_alert_escalation_sink(Some(sink.clone()));
    loop_.tick().await;

    let calls = sink.calls();
    assert_eq!(calls.len(), 1, "one label-validity condition: {calls:?}");
    let (output, _, context) = &calls[0];
    assert!(
        output.starts_with("skill_label_validity:demo-skill — "),
        "the condition key is the output prefix: {output}"
    );
    assert!(
        output.contains("audit rubric/label validity"),
        "the card names the next action: {output}"
    );
    let context: serde_json::Value = serde_json::from_str(context).expect("context JSON");
    assert_eq!(context["kind"], "skill_label_validity");
    assert_eq!(context["outcome_rate"], 1.0);
    assert_eq!(context["operator_acceptance_rate"], 0.0);
    assert_eq!(context["outcome_samples"], 5);
    assert_eq!(context["operator_samples"], 3);
    assert_eq!(context["condition"], "skill_label_validity:demo-skill");
    assert!(
        context.get("recovery_signal").is_none(),
        "label validity is manual-review-only: no self-recovery signal"
    );
}

/// expect: "A skill-feedback alert whose board write fails reads Broken, not healthy"
#[tokio::test]
async fn failed_skill_feedback_delivery_reads_broken() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    seed_label_validity(&ledger).await;
    let loop_ = MetacognitionLoop::with_config(ledger, MetacognitionConfig::default())
        .with_sensor_coverage_source(Arc::new(
            parking_lot::RwLock::new(fully_measured_coverage()),
        ));
    loop_.set_alert_escalation_sink(Some(FailingEscalationSink::new()));
    loop_.tick().await;

    let snapshot = loop_.last_snapshot_blocking().expect("snapshot");
    assert_eq!(snapshot.metacognition_delivery_failures, 1);
    assert_eq!(
        snapshot.loop_view.loop_model,
        crate::loops::LoopModel::Stalled
    );
    assert_eq!(snapshot.loop_view.reading, crate::loops::Reading::Broken);
}

/// expect: "Changed skill-feedback output is delivered immediately"
#[tokio::test(start_paused = true)]
async fn changed_skill_alert_output_delivers_immediately() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    seed_label_validity(&ledger).await;
    let sink = RecordingEscalationSink::new();
    let loop_ = MetacognitionLoop::with_config(Arc::clone(&ledger), MetacognitionConfig::default())
        .with_sensor_coverage_source(Arc::new(
            parking_lot::RwLock::new(fully_measured_coverage()),
        ));
    loop_.set_alert_escalation_sink(Some(sink.clone()));
    loop_.tick().await;
    assert_eq!(sink.calls().len(), 1);

    ledger
        .read()
        .await
        .record_skill_span(
            "demo-skill",
            crate::runtime::SkillPhase::OperatorFeedback,
            serde_json::json!({ "accepted": true, "note": "one accepted" }),
        )
        .await;
    tokio::time::advance(std::time::Duration::from_secs(30)).await;
    loop_.tick().await;

    let calls = sink.calls();
    assert_eq!(calls.len(), 2, "changed output must deliver immediately");
    assert_ne!(calls[0].0, calls[1].0, "the output must have changed");
}

/// expect: "A failed skill-feedback delivery is retried on the next tick"
#[tokio::test(start_paused = true)]
async fn failed_skill_feedback_delivery_is_retried() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    seed_label_validity(&ledger).await;
    let sink = FailingEscalationSink::new();
    let loop_ = MetacognitionLoop::with_config(ledger, MetacognitionConfig::default())
        .with_sensor_coverage_source(Arc::new(
            parking_lot::RwLock::new(fully_measured_coverage()),
        ));
    loop_.set_alert_escalation_sink(Some(sink.clone()));
    loop_.tick().await;
    assert_eq!(sink.calls(), 1);

    tokio::time::advance(std::time::Duration::from_secs(30)).await;
    loop_.tick().await;
    assert_eq!(sink.calls(), 2, "an unconfirmed delivery is not coalesced");
}

/// expect: "A confirmed skill-feedback delivery keeps the loop's normal reading"
#[tokio::test]
async fn confirmed_skill_feedback_delivery_reads_homeostatic() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    seed_label_validity(&ledger).await;
    let sink = RecordingEscalationSink::new();
    let loop_ = MetacognitionLoop::with_config(ledger, MetacognitionConfig::default())
        .with_sensor_coverage_source(Arc::new(
            parking_lot::RwLock::new(fully_measured_coverage()),
        ));
    loop_.set_alert_escalation_sink(Some(sink));
    loop_.tick().await;

    let snapshot = loop_.last_snapshot_blocking().expect("snapshot");
    assert_eq!(snapshot.metacognition_delivery_failures, 0);
    assert_eq!(
        snapshot.loop_view.loop_model,
        crate::loops::LoopModel::Producing
    );
    assert_eq!(
        snapshot.loop_view.reading,
        crate::loops::Reading::Homeostatic
    );
}
