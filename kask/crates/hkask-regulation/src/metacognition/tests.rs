use super::*;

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
            MetacognitionLoop::compute_loop_view(&health, crate::loops::SenseReading::Empty)
                .outcome_trust,
            crate::loops::OutcomeTrust::Unverified
        );
    }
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
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&met, crate::loops::SenseReading::Empty);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Producing);
    assert_eq!(view.reading, crate::loops::Reading::Homeostatic);

    let defect = RegulationHealth {
        total_cycles: 10,
        last_cycle_deviations: 1,
        last_cycle_undispositioned: 1,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&defect, crate::loops::SenseReading::Empty);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);

    let never = RegulationHealth::default();
    let view = MetacognitionLoop::compute_loop_view(&never, crate::loops::SenseReading::Idle);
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
    let view = MetacognitionLoop::compute_loop_view(&lost, crate::loops::SenseReading::Empty);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);

    // Mixed: one deviation typed-but-undelivered, another undispositioned.
    let mixed = RegulationHealth {
        total_cycles: 10,
        last_cycle_deviations: 2,
        last_cycle_undispositioned: 1,
        last_cycle_delivery_failures: 1,
    };
    let view = MetacognitionLoop::compute_loop_view(&mixed, crate::loops::SenseReading::Empty);
    assert_eq!(view.loop_model, crate::loops::LoopModel::Stalled);
    assert_eq!(view.reading, crate::loops::Reading::Broken);
}

/// expect: "A configured sensor that cannot be read makes LoopView Broken, not Homeostatic"
#[test]
fn loop_view_treats_sensor_fault_as_broken() {
    let health = RegulationHealth {
        total_cycles: 10,
        ..Default::default()
    };
    let view = MetacognitionLoop::compute_loop_view(&health, crate::loops::SenseReading::Fault);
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
        let view = MetacognitionLoop::compute_loop_view(&health, reading);
        assert_eq!(view.reading, crate::loops::Reading::Unobserved);
    }
}

/// expect: "Operator acceptance uses the emitted boolean payload and excludes malformed observations."
#[test]
fn operator_acceptance_reads_the_writer_contract() {
    let spans = [
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: "operator_feedback".to_string(),
            payload: OperatorFeedbackObservation::new(true, None).into_payload(),
        },
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: "operator_feedback".to_string(),
            payload: OperatorFeedbackObservation::new(false, None).into_payload(),
        },
        StoredSkillSpan {
            skill_id: "tdd".to_string(),
            phase: "operator_feedback".to_string(),
            payload: serde_json::json!({"note": "missing disposition"}),
        },
    ];

    let observations = operator_acceptance_observations(&spans);
    assert_eq!(observations, vec![true, false]);
    assert_eq!(acceptance_rate(&observations), 0.5);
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
                .record_skill_span("tdd", "operator_feedback", payload)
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
                    "outcome",
                    serde_json::json!({ "success": true }),
                )
                .await;
            ledger
                .record_skill_span(
                    "demo-skill",
                    "operator_feedback",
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
                    "outcome",
                    serde_json::json!({ "success": true }),
                )
                .await;
        }
        // Only 2 operator observations: below default floor (3), must stay silent.
        for _ in 0..2 {
            ledger
                .record_skill_span(
                    "gemba-skill",
                    "operator_feedback",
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
            "operator_feedback",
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
#[tokio::test]
async fn feedback_drift_reaches_board_with_condition_and_context() {
    let ledger = Arc::new(TokioRwLock::new(RegulationLedger::default()));
    {
        let ledger = ledger.read().await;
        for index in 0..10 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    "outcome",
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

    // The same persistent drift reuses the same condition and output, so the
    // board converges on one logical card rather than a new card per tick.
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
                    "outcome",
                    serde_json::json!({ "success": true }),
                )
                .await;
        }
        for _ in 0..3 {
            ledger
                .record_skill_span(
                    "demo-skill",
                    "operator_feedback",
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
