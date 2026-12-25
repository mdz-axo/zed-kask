use super::*;

use crate::loops::SenseReading;
use crate::runtime::RegulationLedger;

/// The window is capped and keeps recency: the oldest records drop out, so
/// the rate reflects recent behavior, not the whole session.
#[tokio::test]
async fn native_first_window_caps_and_keeps_recency() {
    let ledger = RegulationLedger::default();
    // First 5 turns instrumented; then 200 native-first. The window cap is
    // 200, so the 5 instrumented records drop out and the rate reads 1.0 —
    // recency, not history.
    for _ in 0..5 {
        ledger.record_agent_turn(true, false).await;
    }
    for _ in 0..200 {
        ledger.record_agent_turn(true, true).await;
    }
    let (rate, samples) = ledger.native_first_rate().await.expect("window non-empty");
    assert_eq!(samples, 200, "the window is capped at 200 records");
    assert!(
        (rate - 1.0).abs() < 1e-9,
        "the 5 oldest instrumented turns dropped out"
    );
}

fn snapshot(
    domain: &str,
    live_ops: u64,
    live_rate: Option<f64>,
    estimate: Option<f64>,
    estimate_samples: f64,
) -> crate::runtime::DomainOutcomeSnapshot {
    crate::runtime::DomainOutcomeSnapshot {
        domain: domain.to_string(),
        successes: 0,
        failures: 0,
        total_operations: live_ops,
        success_rate: live_rate,
        error_kinds: Vec::new(),
        reliability_estimate: estimate,
        reliability_samples: estimate_samples,
    }
}

/// Before 2026-12-24 the sensor had one horizon: a 60-second window. Because
/// consumers review at a cadence of hours, it read `no data` for most of any
/// working day. These tests pin the two-horizon contract.
#[test]
fn live_window_wins_over_the_surviving_estimate() {
    let breakdown = vec![
        snapshot("kata-kanban", 8, Some(0.25), Some(1.0), 64.0),
        // No live window, and its surviving estimate must not join a live read.
        snapshot("research", 0, None, Some(0.0), 10.0),
    ];
    let aggregate = aggregate_tool_reliability(&breakdown).expect("a live domain reports");
    assert!(
        (aggregate - 0.25).abs() < 1e-9,
        "the live window decides when it has anything to say: {aggregate}"
    );
}

#[test]
fn expired_window_falls_back_to_the_surviving_estimate() {
    let breakdown = vec![
        snapshot("curator", 0, None, Some(0.5), 10.0),
        snapshot("research", 0, None, Some(0.75), 20.0),
    ];
    let aggregate =
        aggregate_tool_reliability(&breakdown).expect("the estimate survives the reset");
    assert!(
        (aggregate - 0.625).abs() < 1e-9,
        "equal-weighted mean of the surviving estimates: {aggregate}"
    );
}

#[test]
fn nothing_recorded_is_still_no_data_not_a_healthy_rate() {
    let breakdown = vec![snapshot("curator", 0, None, None, 0.0)];
    assert!(
        aggregate_tool_reliability(&breakdown).is_none(),
        "a cold domain must never read as 1.0 — the unwrap_or(0) trap"
    );
    assert!(aggregate_tool_reliability(&[]).is_none());
}

#[test]
fn decayed_sample_count_below_the_floor_is_no_data() {
    let breakdown = vec![snapshot(
        "curator",
        0,
        None,
        Some(0.5),
        TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES as f64 - 0.1,
    )];
    assert!(
        aggregate_tool_reliability(&breakdown).is_none(),
        "the same floor retires stale estimates as retires small samples"
    );
}

#[test]
fn no_data_reason_separates_a_cold_window_from_a_thin_one() {
    let cold = vec![snapshot("curator", 0, None, None, 0.0)];
    assert!(aggregate_tool_reliability(&cold).is_none());
    assert_eq!(
        tool_reliability_no_data_reason(&cold),
        crate::loops::NoDataReason::NoObservationsAvailable,
        "a window that saw no operations is not the same fact as a thin one"
    );

    let thin = vec![snapshot("curator", 2, None, None, 0.0)];
    assert!(aggregate_tool_reliability(&thin).is_none());
    assert_eq!(
        tool_reliability_no_data_reason(&thin),
        crate::loops::NoDataReason::BelowSampleFloor,
        "operations existed but none cleared the floor"
    );
}

#[test]
fn a_small_live_sample_does_not_suppress_a_sufficient_estimate() {
    let breakdown = vec![snapshot("media", 3, Some(0.0), Some(0.9), 30.0)];
    let aggregate = aggregate_tool_reliability(&breakdown).expect("the estimate clears the floor");
    assert!(
        (aggregate - 0.9).abs() < 1e-9,
        "three live calls are noise by the tuned rule, so the estimate answers: {aggregate}"
    );
}

struct FixedSensor(f64);

#[async_trait::async_trait]
impl Sensor for FixedSensor {
    async fn observe(&self) -> SensorOutcome {
        SensorOutcome::Signal(Signal::new(
            LoopId::Cybernetics,
            SignalMetric::CircuitBreakerState,
            self.0,
            1.0,
        ))
    }
}

/// expect: "Rewiring inference replaces stale observations instead of duplicating them"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: two providers are wired successively for the same metric
/// post: one signal remains and it comes from the latest provider
#[tokio::test]
async fn sensor_bus_replaces_late_wired_metric_source() {
    let bus = SensorBus::new();
    bus.register(
        SignalMetric::CircuitBreakerState,
        Arc::new(FixedSensor(0.0)),
    );
    bus.register(
        SignalMetric::CircuitBreakerState,
        Arc::new(FixedSensor(1.0)),
    );

    let report = bus.sense_all(LoopId::Cybernetics).await;
    assert_eq!(report.signals.len(), 1);
    assert_eq!(report.signals.first().map(|signal| signal.value), Some(1.0));
    assert_eq!(report.coverage.reading(), SenseReading::Empty);
}

struct NoDataSensor;

#[async_trait::async_trait]
impl Sensor for NoDataSensor {
    async fn observe(&self) -> SensorOutcome {
        SensorOutcome::NoData(crate::loops::NoDataReason::NoObservationsAvailable)
    }
}

struct UnavailableSensor;

#[async_trait::async_trait]
impl Sensor for UnavailableSensor {
    async fn observe(&self) -> SensorOutcome {
        SensorOutcome::Unavailable
    }
}

#[tokio::test]
async fn sensor_bus_keeps_no_data_distinct_from_unavailable() {
    let idle = SensorBus::new();
    idle.register(SignalMetric::ToolReliability, Arc::new(NoDataSensor));
    assert_eq!(
        idle.sense_all(LoopId::Cybernetics).await.coverage.reading(),
        SenseReading::Idle
    );

    let faulted = SensorBus::new();
    faulted.register(SignalMetric::TripleCount, Arc::new(UnavailableSensor));
    let report = faulted.sense_all(LoopId::Cybernetics).await;
    assert_eq!(report.coverage.reading(), SenseReading::Fault);
    assert!(report.signals.is_empty());
    assert_eq!(report.coverage.unavailable, vec![SignalMetric::TripleCount]);

    let mixed = SensorBus::new();
    mixed.register(SignalMetric::TripleCount, Arc::new(UnavailableSensor));
    mixed.register(SignalMetric::ToolReliability, Arc::new(FixedSensor(0.0)));
    let report = mixed.sense_all(LoopId::Cybernetics).await;
    assert_eq!(report.coverage.reading(), SenseReading::Fault);
    assert_eq!(report.signals.len(), 1, "a real measurement is retained");
    assert_eq!(
        report.coverage.measured,
        vec![SignalMetric::ToolReliability]
    );
    assert_eq!(report.coverage.unavailable, vec![SignalMetric::TripleCount]);

    let no_data = SensorBus::new();
    no_data.register(SignalMetric::ToolReliability, Arc::new(NoDataSensor));
    no_data.register(SignalMetric::VarietyDeficit, Arc::new(FixedSensor(0.0)));
    let report = no_data.sense_all(LoopId::Cybernetics).await;
    assert_eq!(
        report.coverage.reading(),
        SenseReading::Partial,
        "mixed coverage is partial observation, not total non-observation"
    );
    assert_eq!(report.signals.len(), 1, "the real measurement is retained");
    assert_eq!(report.coverage.measured, vec![SignalMetric::VarietyDeficit]);
    assert_eq!(
        report.coverage.no_data,
        vec![crate::loops::UnobservedMetric {
            metric: SignalMetric::ToolReliability,
            reason: crate::loops::NoDataReason::NoObservationsAvailable,
        }]
    );
}

/// The variety feed is the tool-dispatch twin of the outcome feed: one
/// increment per governed tool call, tool name as the observed state. An
/// active domain exercising fewer distinct tools than expected emits a
/// signal whose value is the live summed gap (a level — it can clear
/// when the agent broadens its tool use). This is the rut detector.
#[tokio::test]
async fn variety_sensor_emits_live_deficit_for_active_rut() {
    let ledger = RegulationLedger::default();
    // One distinct tool on each of two active domains: per-domain gap
    // 3 − 1 = 2 (DEFAULT_EXPECTED_VARIETY is 3), summed to 4.
    ledger
        .increment_variety("hkask-mcp-media", "gallery_search")
        .await;
    ledger
        .increment_variety("hkask-mcp-scenarios", "scenario_quantify")
        .await;
    let sensor = VarietySensor::new(Arc::new(tokio::sync::RwLock::new(ledger)), 1.0);
    let signal = sensor.sense().await.expect("active rut must emit a signal");
    assert_eq!(signal.value, 4.0, "deficit is the summed live gap");
    assert_eq!(signal.set_point, 1.0);
}

/// Pins Fix 1: VarietySensor must return None when variety deficit is
/// healthy (deficit <= set_point). Without the gate the sensor emits
/// BelowSetPoint deviations for healthy variety levels, which no policy
/// rule matches, leaving the loop open.
#[tokio::test]
async fn variety_sensor_returns_none_when_healthy() {
    let ledger = Arc::new(tokio::sync::RwLock::new(RegulationLedger::default()));
    let sensor = VarietySensor::new(ledger, 100.0);
    assert!(
        sensor.sense().await.is_none(),
        "healthy variety (deficit=0 <= set_point=100) returns None"
    );
}

// ── ToolReliabilitySensor: pins the boundary semantics behind the
// live-observed "tool_reliability_degraded — value 0 exceeds threshold 0"
// escalation ──────────────────────────────────────────────────────────
//
// Three properties must hold for the alert to be trustworthy:
// 1. A zero set-point disables the sensor (no alert can carry threshold 0
//    from a configured floor) — and `SetPoints::validate` now rejects 0.0
//    outright, so this is defense in depth.
// 2. No tracked domains = no data, not 0% success — the alert can only
//    fire after real tool calls, so the live alert was a TRUE positive
//    (0% success in a real domain), not a startup false positive.
// 3. When it does fire at 0% success against the 0.80 floor, the
//    extracted (value, threshold) pair preserves the floor's magnitude —
//    (0, 80) percent, never the truncated (0, 0).

/// Property 1: a 0.0 set-point stays silent even with failing domains.
#[tokio::test]
async fn tool_reliability_sensor_returns_none_when_set_point_zero() {
    let ledger = RegulationLedger::default();
    // Enough failures to meet the minimum-sample floor, so it is the
    // set-point (not the floor) that silences the sensor here.
    for _ in 0..TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES {
        ledger.record_outcome("media", false, None).await;
    }
    let sensor = ToolReliabilitySensor::new(Arc::new(tokio::sync::RwLock::new(ledger)), 0.0);
    assert!(
        sensor.sense().await.is_none(),
        "set_point=0.0 makes every aggregate >= set_point — silent, not a (0, 0) alert"
    );
}

/// Property 2: no tracked outcomes is the legitimate no-data state.
#[tokio::test]
async fn tool_reliability_sensor_returns_none_with_no_tracked_domains() {
    let sensor = ToolReliabilitySensor::new(
        Arc::new(tokio::sync::RwLock::new(RegulationLedger::default())),
        0.80,
    );
    assert!(
        sensor.sense().await.is_none(),
        "no tracked domains = no data — None, not a 0%-success signal"
    );
}

/// Property 3: end-to-end — 0% success vs the 0.80 floor fires, and the
/// extracted pair preserves the threshold's magnitude.
#[tokio::test]
async fn tool_reliability_alert_pair_preserves_threshold_magnitude() {
    let ledger = RegulationLedger::default();
    // Five failures: the sensor's minimum-sample floor. A single failure
    // is the small-sample noise class the floor excludes, so the 0%
    // reading must come from a sample the floor admits.
    for _ in 0..TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES {
        ledger.record_outcome("media", false, None).await;
    }
    let sensor = ToolReliabilitySensor::new(Arc::new(tokio::sync::RwLock::new(ledger)), 0.80);
    let signal = sensor
        .sense()
        .await
        .expect("0% aggregate success must emit a signal");
    assert_eq!(signal.value, 0.0);
    assert_eq!(signal.set_point, 0.80);
    let data = crate::loops::RegulationData::ToolReliabilityDegraded {
        reliability: signal.value,
        threshold: signal.set_point,
    };
    assert_eq!(
        crate::regulation_policy::extract_deficit_threshold(&data),
        Some((0, 80)),
        "0% reliability vs the 0.80 floor must extract as (0, 80) percent — \
         the truncated (0, 0) is the live-observed false-positive appearance"
    );
}

/// The minimum-sample floor: a quiet window where one or two failures
/// are the entire sample produces NO signal — the live-observed
/// 0.5/0.6667/0.75 deviations that fired `tool_reliability` escalations
/// during idle periods. This is the small-sample noise class the floor
/// eliminates.
#[tokio::test]
async fn tool_reliability_sensor_excludes_small_sample_domains() {
    let ledger = RegulationLedger::default();
    ledger.record_outcome("media", true, None).await;
    ledger
        .record_outcome("media", false, Some("internal"))
        .await;
    let sensor = ToolReliabilitySensor::new(Arc::new(tokio::sync::RwLock::new(ledger)), 0.80);
    assert!(
        sensor.sense().await.is_none(),
        "a 2-call domain (1 success, 1 failure) is below the 5-sample floor — \
         no signal, not a 0.5 deviation"
    );
}

/// Domains below the floor are excluded from the aggregate, not merged
/// into it: a healthy-volume domain's rate must not be dragged by a
/// quiet neighbor's small sample.
#[tokio::test]
async fn tool_reliability_sensor_aggregates_only_domains_meeting_the_floor() {
    let ledger = RegulationLedger::default();
    // Domain "busy": 5 operations, 3 successes → 0.6 (meets the floor).
    for outcome in [true, true, true, false, false] {
        ledger.record_outcome("busy", outcome, None).await;
    }
    // Domain "quiet": 2 operations, 1 success → 0.5, below the floor —
    // must not dilute the aggregate.
    ledger.record_outcome("quiet", true, None).await;
    ledger
        .record_outcome("quiet", false, Some("internal"))
        .await;
    let sensor = ToolReliabilitySensor::new(Arc::new(tokio::sync::RwLock::new(ledger)), 0.80);
    let signal = sensor
        .sense()
        .await
        .expect("busy domain meets the floor — signal required");
    assert_eq!(
        signal.value, 0.6,
        "only the busy domain's rate aggregates; the quiet domain is excluded"
    );
}

// ── OcrHealthSensor: closes the subprocess-tracing blind-feedback gap ──

struct MockOcrHealth {
    recent_count: u64,
    broken: bool,
}

#[async_trait::async_trait]
impl OcrHealthSource for MockOcrHealth {
    async fn recent_silent_failures(&self) -> Result<u64, OcrHealthError> {
        if self.broken {
            Err(OcrHealthError::Unreadable {
                path: std::path::PathBuf::from("mock-health.json"),
                source: std::io::Error::new(std::io::ErrorKind::Other, "health file unreadable"),
            })
        } else {
            Ok(self.recent_count)
        }
    }
}

#[tokio::test]
async fn ocr_health_sensor_filters_healthy_from_deviation_helper() {
    let sensor = OcrHealthSensor::new(Arc::new(MockOcrHealth {
        recent_count: 0,
        broken: false,
    }));
    assert!(
        sensor.sense().await.is_none(),
        "zero silent failures is healthy"
    );
}

#[tokio::test]
async fn ocr_health_sensor_emits_on_silent_failure_storm() {
    let sensor = OcrHealthSensor::new(Arc::new(MockOcrHealth {
        recent_count: 14,
        broken: false,
    }));
    let signal = sensor
        .sense()
        .await
        .expect("a silent-failure storm must emit a signal");
    assert_eq!(signal.metric, SignalMetric::OcrSilentFailures);
    assert_eq!(signal.value, 14.0);
    assert_eq!(signal.set_point, 0.0);
}

/// A broken source (unreadable health file) must produce NO signal —
/// never a fabricated 0, which would read as "no deviation" (the
/// `.rules` `unwrap_or(0)` trap on sense inputs).
#[tokio::test]
async fn ocr_health_sensor_returns_none_on_broken_source() {
    let sensor = OcrHealthSensor::new(Arc::new(MockOcrHealth {
        recent_count: 14,
        broken: true,
    }));
    assert!(sensor.sense().await.is_none());
}

struct MockExperimentationSource {
    stuck: Result<Vec<String>, ExperimentationHealthError>,
}

#[async_trait::async_trait]
impl ExperimentationHealthSource for MockExperimentationSource {
    async fn stuck_running_experiments(
        &self,
        _stale_days: u32,
    ) -> Result<Vec<String>, ExperimentationHealthError> {
        self.stuck.clone()
    }
}

/// §P8.9 step 1: stuck experiments (stale past the D-3 set point, or
/// budget spent with no verdict) surface as a count signal above the
/// zero set-point; the deviation derives downstream.
#[tokio::test]
async fn evolution_sensor_signals_stuck_experiments() {
    let sensor = ExperimentationHealthSensor::new(
        Arc::new(MockExperimentationSource {
            stuck: Ok(vec!["exp_stale".to_string(), "exp_spent".to_string()]),
        }),
        DEFAULT_EXPERIMENTATION_STALE_DAYS,
    );
    let SensorOutcome::Signal(signal) = sensor.observe().await else {
        panic!("expected a measured signal");
    };
    assert_eq!(signal.metric, SignalMetric::ExperimentationStuckExperiments);
    assert_eq!(signal.value, 2.0);
    assert_eq!(signal.set_point, 0.0);
    let deviation = crate::loops::Deviation::from_signal(&signal);
    assert!(deviation.is_some(), "a positive stuck count is a deviation");
}

#[tokio::test]
async fn evolution_sensor_zero_when_healthy() {
    let sensor = ExperimentationHealthSensor::new(
        Arc::new(MockExperimentationSource {
            stuck: Ok(Vec::new()),
        }),
        DEFAULT_EXPERIMENTATION_STALE_DAYS,
    );
    let SensorOutcome::Signal(signal) = sensor.observe().await else {
        panic!("expected a measured zero");
    };
    assert_eq!(signal.value, 0.0);
    assert!(
        crate::loops::Deviation::from_signal(&signal).is_none(),
        "zero stuck at set-point zero is the homeostatic state"
    );
}

#[tokio::test]
async fn experimentation_sensor_reports_unavailable_on_broken_source() {
    let sensor = ExperimentationHealthSensor::new(
        Arc::new(MockExperimentationSource {
            stuck: Err(ExperimentationHealthError::Snapshot(
                "registry unreadable".to_string(),
            )),
        }),
        DEFAULT_EXPERIMENTATION_STALE_DAYS,
    );
    assert!(matches!(sensor.observe().await, SensorOutcome::Unavailable));
}
