use super::*;
use crate::sensor_provider::SensorOutcome;

async fn success_rate(ledger: &RegulationLedger, domain: &str) -> Option<f64> {
    ledger
        .outcome_breakdown()
        .await
        .into_iter()
        .find(|snapshot| snapshot.domain == domain)
        .and_then(|snapshot| snapshot.success_rate)
}

/// Idle domain keys are evicted so a long-running ledger does not keep every
/// domain or skill it has ever seen. A returning key is recreated on write.
#[test]
fn idle_domain_and_skill_keys_are_evicted() {
    let mut monitor = VarietyMonitor::new();
    monitor.counter("idle-domain").increment("state");
    monitor
        .counters
        .get_mut("idle-domain")
        .expect("tracked")
        .window_start = Instant::now() - idle_key_ttl() - Duration::from_secs(1);
    monitor.prune_idle();
    assert!(monitor.counters.is_empty());

    let mut outcome = OutcomeTracker::new();
    outcome.record_success();
    outcome.window_start = Instant::now() - idle_key_ttl() - Duration::from_secs(1);
    assert!(outcome.is_idle());

    let mut spans = SkillSpanStore::with_capacity(4);
    spans.record(StoredSkillSpan {
        skill_id: "idle-skill".to_string(),
        phase: SkillPhase::Outcome,
        payload: serde_json::json!({"success": true}),
    });
    let key = SkillSpanStore::key("idle-skill", SkillPhase::Outcome);
    spans.last_seen.insert(
        key.clone(),
        Instant::now() - idle_key_ttl() - Duration::from_secs(1),
    );
    spans.record(StoredSkillSpan {
        skill_id: "active-skill".to_string(),
        phase: SkillPhase::Outcome,
        payload: serde_json::json!({"success": true}),
    });
    assert!(!spans.spans.contains_key(&key));
    assert!(
        spans
            .spans
            .contains_key(&SkillSpanStore::key("active-skill", SkillPhase::Outcome))
    );
}

/// `record_skill_feedback` is model-mediated: its payload must say so and
/// carry an optional verdict reference, while the legacy constructor keeps
/// the original `{accepted, note}` shape.
#[test]
fn feedback_payload_labels_model_reported_provenance() {
    let legacy = OperatorFeedbackObservation::new(true, None).into_payload();
    assert_eq!(legacy, serde_json::json!({"accepted": true, "note": null}));
    assert!(legacy.get("provenance").is_none());

    let reported = OperatorFeedbackObservation::model_reported(
        false,
        Some("rank too small".to_string()),
        Some("review-card-42".to_string()),
    )
    .into_payload();
    assert_eq!(reported["accepted"], false);
    assert_eq!(reported["note"], "rank too small");
    assert_eq!(reported["provenance"], "model_reported");
    assert_eq!(reported["verdict_ref"], "review-card-42");

    let round_tripped = OperatorFeedbackObservation::from_payload(&reported)
        .expect("a model-reported payload parses");
    assert_eq!(
        round_tripped.provenance,
        Some(FeedbackProvenance::ModelReported)
    );
    assert_eq!(round_tripped.verdict_ref.as_deref(), Some("review-card-42"));
}

/// expect: "Quiet domains stop contributing stale deficits or outcome samples" [P9]
#[tokio::test]
async fn observations_expire_without_another_write() {
    use crate::sensor_provider::{Sensor, ToolReliabilitySensor};
    let shared = Arc::new(tokio::sync::RwLock::new(RegulationLedger::default()));
    let sensor = ToolReliabilitySensor::new(shared.clone(), 0.8);
    let ledger = shared.read().await;
    ledger.increment_variety("quiet", "one-tool").await;
    ledger
        .record_outcome("quiet", false, Some("internal"))
        .await;
    assert_eq!(success_rate(&ledger, "quiet").await, Some(0.0));
    // A second domain meeting the sensor's minimum-sample floor, so the
    // observe-level assertions exercise the sensor's real aggregation
    // path — the 1-sample "quiet" domain is below the floor, where
    // observe is None by design and would make the expiry assertions
    // vacuous.
    for _ in 0..crate::sensor_provider::TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES {
        ledger
            .record_outcome("sampled", false, Some("internal"))
            .await;
    }
    let SensorOutcome::Signal(signal) = sensor.observe().await else {
        panic!("expected an active observation");
    };
    assert_eq!(signal.value, 0.0);
    assert!(ledger.health().await.overall_deficit > 0);
    {
        let mut state = ledger.state.write().await;
        let old = Instant::now() - Duration::from_secs(OBSERVATION_WINDOW_SECS + 1);
        state.tracker.counter("quiet").window_start = old;
        for domain in ["quiet", "sampled"] {
            state
                .outcome
                .get_mut(domain)
                .expect("tracked domain")
                .window_start = old;
        }
    }
    assert_eq!(success_rate(&ledger, "quiet").await, None);
    assert!(
        matches!(sensor.observe().await, SensorOutcome::NoData(_)),
        "idle is no sample, not healthy"
    );
    assert!(ledger.check_outcome("quiet").await.is_none());
    assert_eq!(ledger.health().await.overall_deficit, 0);
    for _ in 0..crate::sensor_provider::TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES {
        ledger.record_outcome("active", true, None).await;
    }
    let mut rates = Vec::new();
    for snapshot in ledger.outcome_breakdown().await {
        if let Some(rate) = snapshot.success_rate {
            rates.push(rate);
        }
    }
    assert_eq!(rates, vec![1.0]);
    let SensorOutcome::Signal(signal) = sensor.observe().await else {
        panic!("expected a new active sample");
    };
    assert_eq!(signal.value, 1.0);
}

/// expect: "My configured outcome thresholds control alerts from startup" [P9]
#[tokio::test]
async fn configured_outcome_thresholds_apply_at_construction() -> anyhow::Result<()> {
    let configuration: crate::set_points::SetPointsConfig = serde_yaml_ng::from_str(
        "outcome_warning_threshold: 0.95\noutcome_critical_threshold: 0.90\n",
    )?;
    let points = crate::set_points::SetPoints::from_config(&configuration);
    points.validate()?;
    let ledger = RegulationLedger::with_set_points(100, &points);
    let default_ledger =
        RegulationLedger::with_set_points(100, &crate::set_points::SetPoints::default());
    for ledger in [&ledger, &default_ledger] {
        for _ in 0..9 {
            ledger.record_outcome("review", true, None).await;
        }
        ledger
            .record_outcome("review", false, Some("internal"))
            .await;
    }
    let alert = ledger.check_outcome("review").await.expect("90% must warn");
    assert_eq!(alert.severity, hkask_types::EscalationSeverity::Warning);
    assert!(default_ledger.check_outcome("review").await.is_none());
    ledger
        .record_outcome("review", false, Some("internal"))
        .await;
    let alert = ledger
        .check_outcome("review")
        .await
        .expect("below 90% must escalate");
    assert_eq!(alert.severity, hkask_types::EscalationSeverity::Critical);
    Ok(())
}

/// `variety()` must include server-name domains — the tool-dispatch feed
/// taxonomy. The previous `SpanNamespace::parse` filter hid every
/// server-named domain, making the query useless against the live feed.
#[tokio::test]
async fn variety_query_includes_server_name_domains() {
    let ledger = RegulationLedger::default();
    ledger
        .increment_variety("hkask-mcp-media", "gallery_search")
        .await;
    ledger
        .increment_variety("hkask-mcp-media", "gallery_add_media")
        .await;
    let variety = ledger.variety().await;
    assert_eq!(
        variety.get("hkask-mcp-media"),
        Some(&2),
        "server-name domains must appear with their distinct-tool count"
    );
}

/// Config-gap failures (missing binary / credential) must not degrade a
/// domain's success rate — they are operator-actionable environment
/// signals, not tool unreliability. Before this exclusion, a media
/// server without yt-dlp read as a failing media domain and fired
/// false `ToolReliabilityDegraded` alerts.
#[tokio::test]
async fn config_gap_failures_do_not_degrade_success_rate() {
    let ledger = RegulationLedger::default();
    ledger.record_outcome("media", true, None).await;
    ledger
        .record_outcome("media", false, Some("unavailable"))
        .await;
    ledger
        .record_outcome("media", false, Some("permission_denied"))
        .await;
    let rate = success_rate(&ledger, "media")
        .await
        .expect("media domain tracked");
    assert_eq!(
        rate, 1.0,
        "config-gap errors must not read as unreliability — the operator, \
         not the tool, must act"
    );

    // A real failure still degrades the rate.
    ledger
        .record_outcome("media", false, Some("internal"))
        .await;
    let rate = success_rate(&ledger, "media")
        .await
        .expect("media domain tracked");
    assert_eq!(rate, 0.5, "one real failure of two counted ops");
}

/// Caller-caused argument rejections (`invalid_argument`) must not
/// degrade a domain's success rate — the tool behaved as designed by
/// rejecting malformed arguments; the failure is the caller's (the
/// model-caused classes: truncated tool-call JSON, dropped parameters),
/// not the tool's. The kind stays in the per-kind breakdown (see
/// `outcome_breakdown_names_domains_and_kinds`).
#[tokio::test]
async fn invalid_argument_failures_do_not_degrade_success_rate() {
    let ledger = RegulationLedger::default();
    ledger.record_outcome("media", true, None).await;
    ledger
        .record_outcome("media", false, Some("invalid_argument"))
        .await;
    let rate = success_rate(&ledger, "media")
        .await
        .expect("media domain tracked");
    assert_eq!(
        rate, 1.0,
        "a caller-caused rejection is not tool unreliability — the tool \
         correctly rejected malformed input"
    );
}

/// The per-domain breakdown is the diagnosis surface that names the
/// failing domain — the aggregate the sensor reports cannot. It must
/// carry per-domain rates, operation counts, and per-kind tallies, and
/// keep not-tool-fault kinds visible even when they are the domain's
/// only in-window calls (the rate excludes them; the breakdown must not).
#[tokio::test]
async fn outcome_breakdown_names_domains_and_kinds() {
    let ledger = RegulationLedger::default();
    // "media": 2 successes, 1 internal failure → rate 2/3.
    ledger.record_outcome("media", true, None).await;
    ledger.record_outcome("media", true, None).await;
    ledger
        .record_outcome("media", false, Some("internal"))
        .await;
    // "companies": only caller-caused rejections → total 0 (excluded
    // from the rate math) but the breakdown must show the kinds.
    ledger
        .record_outcome("companies", false, Some("invalid_argument"))
        .await;
    ledger
        .record_outcome("companies", false, Some("invalid_argument"))
        .await;
    ledger
        .record_outcome("companies", false, Some("invalid_argument"))
        .await;

    let breakdown = ledger.outcome_breakdown().await;
    assert_eq!(breakdown.len(), 2, "both tracked domains appear");
    let companies = breakdown
        .iter()
        .find(|snapshot| snapshot.domain == "companies")
        .expect("companies snapshot");
    let media = breakdown
        .iter()
        .find(|snapshot| snapshot.domain == "media")
        .expect("media snapshot");
    assert_eq!(media.successes, 2);
    assert_eq!(media.failures, 1);
    assert_eq!(media.total_operations, 3);
    assert_eq!(media.success_rate, Some(2.0 / 3.0));
    assert_eq!(media.error_kinds, vec![("internal".to_string(), 1)]);
    assert_eq!(
        companies.total_operations, 0,
        "invalid_argument rejections are excluded from the rate math"
    );
    assert_eq!(companies.success_rate, None);
    assert_eq!(
        companies.error_kinds,
        vec![("invalid_argument".to_string(), 3)],
        "the breakdown keeps excluded kinds visible for diagnosis"
    );
}

/// Pins S210-F01: `NoopEventSink` drops records and therefore must NOT return `Ok(())`
/// claiming durable `RegulationArchive` retention (which would falsely mark
/// archive retention in the `CyberneticsLoop` pending-alert ledger before
/// `curator.db` opens).
#[test]
fn noop_event_sink_reports_unconfigured_instead_of_false_persistence() {
    let event = RegulationRecord::new(
        hkask_types::WebID::from_persona(b"regulation"),
        hkask_types::event::Span::from_kind(hkask_types::event::SpanKind::VarietyAlgedonicAlert),
        hkask_types::event::CyclePhase::Act,
        serde_json::json!({"domain": "startup_probe"}),
        0,
    );
    assert!(
        NoopEventSink.persist(&event).is_err(),
        "NoopEventSink drops records and must not report confirmed durable persistence"
    );
}

/// expect: "Delivery failure is a distinct cycle-health fact; it never rewrites the undispositioned count"
#[tokio::test]
async fn record_cycle_keeps_delivery_failures_distinct_from_undispositioned() {
    let ledger = RegulationLedger::default();

    let metrics = crate::loops::LoopMetrics {
        delivery_failures: 1,
        ..Default::default()
    };
    ledger.record_cycle(2, 1, &metrics).await;

    let health = ledger.regulation_health().await;
    assert_eq!(health.total_cycles, 1);
    assert_eq!(health.last_cycle_deviations, 2);
    assert_eq!(health.last_cycle_undispositioned, 1);
    assert_eq!(health.last_cycle_delivery_failures, 1);
    assert_eq!(health.last_cycle_delivery_coverage, Some(1.0));
    assert_eq!(health.last_cycle_outcome_coverage, None);
    assert_eq!(health.last_cycle_outcome_pending, 0);
    assert_eq!(health.last_cycle_outcome_not_applicable, 0);
    assert_eq!(health.last_cycle_outcome_unknown, 0);
    assert!(
        health.last_cycle_completed_at.is_some(),
        "a completed cycle carries its liveness timestamp"
    );
}

/// expect: "Neuro-symbolic receipts track regions, pass/fail, translation gaps, and shortcut risks separately"
#[tokio::test]
async fn neurosymbolic_receipts_track_regions_and_failure_signals() {
    let ledger = RegulationLedger::default();
    assert_eq!(ledger.neurosymbolic_summary().await.total, 0);

    ledger
        .record_neurosymbolic_receipt(NeurosymbolicReceipt {
            region: RoutingRegion::SemD,
            oracle: NeurosymbolicOracle::OntoAnchor,
            passed: true,
            translation_gap: false,
            shortcut_risk: false,
            note: None,
        })
        .await;
    ledger
        .record_neurosymbolic_receipt(NeurosymbolicReceipt {
            region: RoutingRegion::Sp,
            oracle: NeurosymbolicOracle::LispEval,
            passed: true,
            translation_gap: false,
            shortcut_risk: true,
            note: Some("structural membership passed without semantic citation check".into()),
        })
        .await;
    ledger
        .record_neurosymbolic_receipt(NeurosymbolicReceipt {
            region: RoutingRegion::Sd,
            oracle: NeurosymbolicOracle::LeanCheck,
            passed: false,
            translation_gap: true,
            shortcut_risk: false,
            note: Some("formalized wrong lemma statement".into()),
        })
        .await;
    ledger
        .record_neurosymbolic_receipt(NeurosymbolicReceipt {
            region: RoutingRegion::SemP,
            oracle: NeurosymbolicOracle::RenderTemplate,
            passed: true,
            translation_gap: false,
            shortcut_risk: false,
            note: None,
        })
        .await;

    let summary = ledger.neurosymbolic_summary().await;
    assert_eq!(summary.total, 4);
    assert_eq!(summary.passed, 3);
    assert_eq!(summary.failed, 1);
    assert_eq!(summary.translation_gaps, 1);
    assert_eq!(summary.shortcut_risks, 1);
    assert_eq!(summary.sd, 1);
    assert_eq!(summary.sp, 1);
    assert_eq!(summary.sem_d, 1);
    assert_eq!(summary.sem_p, 1);
}

/// expect: "Neuro-symbolic receipt window evicts oldest receipts at capacity so memory stays bounded"
#[tokio::test]
async fn neurosymbolic_receipt_window_is_bounded() {
    let ledger = RegulationLedger::default();
    for i in 0..300usize {
        ledger
            .record_neurosymbolic_receipt(NeurosymbolicReceipt {
                region: RoutingRegion::Sd,
                oracle: NeurosymbolicOracle::LispEval,
                passed: i >= 100,
                translation_gap: false,
                shortcut_risk: false,
                note: None,
            })
            .await;
    }
    let summary = ledger.neurosymbolic_summary().await;
    assert_eq!(summary.total, NEUROSYMBOLIC_RECEIPT_WINDOW_CAP);
    assert_eq!(summary.passed, 200);
    assert_eq!(summary.failed, 56);
}

#[tokio::test]
async fn turn_cost_summary_handles_empty_unreported_and_baseline_ratios() {
    let ledger = RegulationLedger::default();
    let empty = ledger.turn_cost_summary().await;
    assert_eq!(empty.turns_recorded, 0);
    assert_eq!(empty.median_tokens, None);
    assert_eq!(empty.median_duration_ms, None);
    assert_eq!(empty.latest_baseline_ratios, None);

    // Turn 1: unreported cloud turn
    let cloud_turn = |input: u64,
                      output: u64,
                      reported: bool,
                      duration_ms: u64,
                      failed: u64,
                      warnings: u64,
                      end_state: TurnEndOutcome| TurnCostRecord {
        agent_id: "curator".into(),
        model_id: Some("openrouter/model-a".into()),
        is_local_model: false,
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: 0,
        cache_creation_tokens: 0,
        usage_reported: reported,
        duration_ms,
        tool_calls_total: 2,
        tool_calls_failed: failed,
        retry_warnings: warnings,
        retry_refusals: 0,
        end_state,
    };

    ledger
        .record_turn_cost(cloud_turn(
            999_999,
            999_999,
            false,
            1000,
            0,
            0,
            TurnEndOutcome::Completed,
        ))
        .await;
    ledger
        .record_turn_cost(cloud_turn(
            1000,
            200,
            true,
            2000,
            0,
            0,
            TurnEndOutcome::Completed,
        ))
        .await;
    let two = ledger.turn_cost_summary().await;
    assert_eq!(two.turns_recorded, 2);
    assert_eq!(two.usage_reported_turns, 1);
    assert_eq!(
        two.total_input_tokens, 1000,
        "unreported turn must not pollute token totals"
    );
    assert_eq!(
        two.latest_baseline_ratios, None,
        "fewer than 2 prior cohort turns must not fabricate baseline ratios"
    );

    // Turn 3: 2 prior cohort turns (1 unreported, 1 reported) ->
    // tokens_ratio stays None (only 1 prior reported sample),
    // duration_ratio = 3000 / median([1000, 2000]) = 2.0,
    // zero prior rework + 3 latest rework -> rework_above_zero_baseline = Some(3).
    ledger
        .record_turn_cost(cloud_turn(
            2000,
            400,
            true,
            3000,
            2,
            1,
            TurnEndOutcome::Failed,
        ))
        .await;
    let three = ledger.turn_cost_summary().await;
    let r3 = three
        .latest_baseline_ratios
        .expect("2 prior cohort turns yield baseline ratios");
    assert_eq!(r3.cohort_prior_turns, 2);
    assert_eq!(
        r3.tokens_ratio, None,
        "only 1 prior reported token turn must stay None, never 1.0x"
    );
    assert!((r3.duration_ratio.unwrap() - 2.0).abs() < 1e-9);
    assert_eq!(r3.rework_ratio, None);
    assert_eq!(r3.rework_above_zero_baseline, Some(3));
    assert_eq!(r3.action_dimensions, 1);

    // Turn 4: 3 prior cohort turns (2 reported token samples [1200, 2400], median 1800)
    ledger
        .record_turn_cost(cloud_turn(
            3000,
            600,
            true,
            4000,
            0,
            0,
            TurnEndOutcome::Completed,
        ))
        .await;
    let four = ledger.turn_cost_summary().await;
    let r4 = four.latest_baseline_ratios.expect("3 prior cohort turns");
    assert_eq!(r4.cohort_prior_turns, 3);
    assert!((r4.tokens_ratio.unwrap() - (3600.0 / 1800.0)).abs() < 1e-9);
    assert!((r4.duration_ratio.unwrap() - 2.0).abs() < 1e-9);
    assert_eq!(r4.rework_above_zero_baseline, None);
    assert_eq!(r4.action_dimensions, 2);
    assert!((r4.equal_weight_action.unwrap() - 2.0).abs() < 1e-9);

    // Turn 5: local model switch must not compare against cloud cohort baseline
    ledger
        .record_turn_cost(TurnCostRecord {
            agent_id: "curator".into(),
            model_id: Some("ollama/local".into()),
            is_local_model: true,
            input_tokens: 500,
            output_tokens: 100,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            usage_reported: true,
            duration_ms: 400,
            tool_calls_total: 1,
            tool_calls_failed: 0,
            retry_warnings: 0,
            retry_refusals: 0,
            end_state: TurnEndOutcome::Cancelled,
        })
        .await;
    let five = ledger.turn_cost_summary().await;
    assert_eq!(
        five.latest_baseline_ratios, None,
        "local model cohort with 0 prior turns must not compare against cloud baseline"
    );
}

#[tokio::test]
async fn turn_cost_window_is_bounded() {
    let ledger = RegulationLedger::default();
    for i in 0..250u64 {
        ledger
            .record_turn_cost(TurnCostRecord {
                agent_id: "zed".into(),
                model_id: None,
                is_local_model: false,
                input_tokens: i,
                output_tokens: 1,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                usage_reported: true,
                duration_ms: 100,
                tool_calls_total: 1,
                tool_calls_failed: 0,
                retry_warnings: 0,
                retry_refusals: 0,
                end_state: TurnEndOutcome::Completed,
            })
            .await;
    }
    let summary = ledger.turn_cost_summary().await;
    assert_eq!(summary.turns_recorded, TURN_COST_WINDOW_CAP);
}
