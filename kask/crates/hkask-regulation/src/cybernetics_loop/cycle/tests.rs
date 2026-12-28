use crate::CyberneticsLoop;
use crate::cybernetics_loop::test_support::CapturingSink;
use crate::loops::{
    ActionType, Deviation, DeviationDirection, LoopId, RegulationData, RegulatoryAction,
    RegulatoryActionParams, Signal, SignalMetric,
};
use crate::regulation_policy::RegulationPolicy;
use crate::runtime::RegulationLedger;
use hkask_types::WebID;
use std::sync::{Arc, Mutex};
use tokio::sync::RwLock;

struct FakeForecastSnapshotSource;

#[async_trait::async_trait]
impl crate::InferenceSnapshotSource for FakeForecastSnapshotSource {
    async fn snapshot(&self) -> Result<crate::InferenceSnapshot, crate::InferenceObservationError> {
        Ok(crate::InferenceSnapshot {
            observed_at: chrono::Utc::now(),
            in_flight: 9,
            max_concurrency: 10,
            recent_timeout_count: 3,
            circuit_state: crate::InferenceCircuitState::Closed,
        })
    }
}

#[tokio::test]
async fn forecast_sensor_registers_only_when_enabled() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));

    let mut disabled = CyberneticsLoop::new(Arc::clone(&ledger));
    disabled.set_inference_snapshot_source(Arc::new(FakeForecastSnapshotSource));
    let signals = disabled.sense().await;
    assert!(
        !signals
            .iter()
            .any(|signal| signal.metric == SignalMetric::InferenceHealthForecast),
        "default-off must not register the forecast sensor"
    );

    let mut enabled = CyberneticsLoop::with_set_points(
        ledger,
        crate::set_points::SetPoints {
            inference_forecast_enabled: true,
            ..crate::set_points::SetPoints::default()
        },
    );
    enabled.set_inference_snapshot_source(Arc::new(FakeForecastSnapshotSource));
    let mut forecast = None;
    for _ in 0..crate::forecast::DEFAULT_MIN_SAMPLES {
        let signals = enabled.sense().await;
        forecast = signals
            .iter()
            .find(|signal| signal.metric == SignalMetric::InferenceHealthForecast)
            .cloned();
    }
    let forecast = forecast.expect("enabled forecast sensor emits after min_samples");
    // The fake source repeats one healthy snapshot: no timeout increase and
    // no saturation event ever enters the trailing horizon window.
    assert_eq!(forecast.value, 0.0);
    assert!(enabled.inference_forecast_latest().is_some());
}

#[derive(Default)]
struct CapturingBaselineSink {
    snapshots: Mutex<Vec<crate::InferenceSnapshot>>,
    fail: bool,
}

impl crate::BaselineSnapshotSink for CapturingBaselineSink {
    fn append(
        &self,
        snapshot: &crate::InferenceSnapshot,
    ) -> Result<(), crate::BaselineSnapshotError> {
        if self.fail {
            return Err(crate::BaselineSnapshotError("injected".to_string()));
        }
        self.snapshots.lock().unwrap().push(snapshot.clone());
        Ok(())
    }

    fn summary(&self) -> Result<crate::BaselineWindowSummary, crate::BaselineSnapshotError> {
        let snapshots = self.snapshots.lock().unwrap();
        Ok(crate::BaselineWindowSummary {
            snapshot_count: snapshots.len() as u64,
            first_observed_at: snapshots.first().map(|snapshot| snapshot.observed_at),
            last_observed_at: snapshots.last().map(|snapshot| snapshot.observed_at),
        })
    }

    fn snapshots(&self) -> Result<Vec<crate::InferenceSnapshot>, crate::BaselineSnapshotError> {
        Ok(self.snapshots.lock().unwrap().clone())
    }
}

#[tokio::test]
async fn baseline_snapshots_accrue_while_the_forecast_sensor_stays_off() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    regulation_loop.set_inference_snapshot_source(Arc::new(FakeForecastSnapshotSource));
    let sink = Arc::new(CapturingBaselineSink::default());
    regulation_loop.set_baseline_snapshot_sink(sink.clone());

    regulation_loop.sense().await;
    regulation_loop.sense().await;

    assert_eq!(
        sink.snapshots.lock().unwrap().len(),
        2,
        "one snapshot per sense cycle"
    );
    assert!(
        regulation_loop.inference_forecast_latest().is_none(),
        "the Notify sensor remains unregistered"
    );
}

#[tokio::test]
async fn baseline_sink_failure_does_not_break_sensing() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    regulation_loop.set_inference_snapshot_source(Arc::new(FakeForecastSnapshotSource));
    regulation_loop.set_baseline_snapshot_sink(Arc::new(CapturingBaselineSink {
        snapshots: Mutex::new(Vec::new()),
        fail: true,
    }));

    let signals = regulation_loop.sense().await;
    assert!(
        signals
            .iter()
            .any(|signal| signal.metric == SignalMetric::AlgedonicEvents),
        "sensing continues after a baseline sink failure"
    );
}

/// expect: "Unbound files cannot claim my code is healthy; real tool outcomes still inform regulation." [P1]
#[test]
fn unbound_metrics_cannot_become_quality_observations() {
    const CHILD: &str = "HKASK_UNBOUND_METRICS_TEST_CHILD";
    const COMPLETE: &str = "unbound-metrics-contract-exercised";
    if std::env::var_os(CHILD).is_some() {
        let trace =
            std::path::PathBuf::from(std::env::var_os("HKASK_TRACE_DIR").expect("fixture path"));
        let fixture: serde_json::Value = serde_json::from_slice(
            &std::fs::read(trace.join("unrelated-run/metrics.json"))
                .expect("forged metrics fixture"),
        )
        .expect("fixture JSON");
        assert_eq!(fixture["coverage_pct"], 1.0);
        assert_eq!(fixture["mutation_score"], 1.0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("test runtime");
        runtime.block_on(async {
            let regulation =
                CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
            for _ in 0..5 {
                regulation
                    .record_outcome("evidence-control", true, None)
                    .await;
            }
            let signals = regulation.sense().await;
            assert!(
                signals.iter().any(|signal| {
                    signal.metric.as_str() == "tool_reliability" && signal.value == 1.0
                }),
                "genuine outcomes must remain observable"
            );
            assert!(
                signals.iter().all(|signal| {
                    !matches!(signal.metric.as_str(), "test_coverage" | "mutation_score")
                }),
                "unbound file became a quality observation: {signals:?}"
            );
        });
        println!("{COMPLETE}");
        return;
    }

    let directory = std::env::temp_dir().join(format!("hkask-unbound-{}", WebID::new()));
    let run = directory.join("unrelated-run");
    std::fs::create_dir_all(&run).expect("isolated trace directory");
    std::fs::write(
        run.join("metrics.json"),
        r#"{"coverage_pct":1.0,"mutation_score":1.0}"#,
    )
    .expect("unbound metrics fixture");
    // Process-local environment avoids races with other tests/runtime workers.
    let mut child = tokio::process::Command::new(std::env::current_exe().expect("test executable"));
    child
        .args([
            "--exact",
            "cybernetics_loop::cycle::tests::unbound_metrics_cannot_become_quality_observations",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .env("HKASK_TRACE_DIR", &directory)
        .kill_on_drop(true);
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("parent test runtime")
        .block_on(async {
            tokio::time::timeout(std::time::Duration::from_secs(10), child.output()).await
        });
    std::fs::remove_dir_all(&directory).expect("remove isolated fixture");
    let output = result
        .expect("child deadline")
        .expect("child test execution");
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.contains(COMPLETE)),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

struct ChangingOcrHealthSource {
    reads: std::sync::atomic::AtomicUsize,
}

#[async_trait::async_trait]
impl crate::OcrHealthSource for ChangingOcrHealthSource {
    async fn recent_silent_failures(&self) -> Result<u64, crate::OcrHealthError> {
        let read = self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(if read == 0 { 1 } else { 2 })
    }
}

/// A recording `AlertEscalationSink` — captures the exact strings the
/// loop persisted and auto-resolved so the two message-format sites
/// can be asserted byte-identical.
struct RecordingEscalationSink {
    persisted: Mutex<Vec<String>>,
    /// The error_context JSON each persist carried — the breakdown test
    /// asserts on its contents.
    contexts: Mutex<Vec<String>>,
}

impl RecordingEscalationSink {
    fn new() -> Self {
        Self {
            persisted: Mutex::new(Vec::new()),
            contexts: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for RecordingEscalationSink {
    async fn try_persist_alert(
        &self,
        output: &str,
        _confidence: f64,
        error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        self.persisted
            .lock()
            .expect("persisted lock")
            .push(output.to_string());
        self.contexts
            .lock()
            .expect("contexts lock")
            .push(error_context.to_string());
        Ok(crate::AlertDeliveryOutcome::Attempted)
    }
}

/// Records the first card id and reports later deliveries as repeat
/// comments, so repeated conditions do not replay live/archive alerts.
struct ConfirmingEscalationSink {
    persisted: Mutex<Vec<String>>,
}

impl ConfirmingEscalationSink {
    fn new() -> Self {
        Self {
            persisted: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for ConfirmingEscalationSink {
    async fn try_persist_alert(
        &self,
        output: &str,
        _confidence: f64,
        _error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        let mut persisted = self.persisted.lock().expect("persisted lock");
        let id = persisted.is_empty().then(|| "test-escalation".to_string());
        persisted.push(output.to_string());
        Ok(crate::AlertDeliveryOutcome::Confirmed(id))
    }
}

/// A computed action is advice until an operator applies it. Routing that
/// advice must not immediately re-read the metric and attribute concurrent
/// movement to an intervention that did not occur.
#[tokio::test]
async fn tick_does_not_verify_unapplied_ocr_advice() {
    let ocr = Arc::new(ChangingOcrHealthSource {
        reads: std::sync::atomic::AtomicUsize::new(0),
    });
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_ocr_health_source(ocr.clone())
        .with_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_alert_escalation_sink(Some(escalation.clone()));

    regulation.tick().await;

    assert_eq!(
        ocr.reads.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "the tick may sense the condition once but must not re-sense advice as intervention"
    );
    assert!(
        escalation
            .persisted
            .lock()
            .expect("persisted lock")
            .iter()
            .any(|message| message.starts_with("ocr_silent_failures_exceeded")),
        "the detected OCR condition must still produce an actionable advisory"
    );
    let spans = archive.0.lock().expect("archive lock");
    assert!(
        !spans.iter().any(|(path, _)| path == "impact_verified"),
        "unapplied advice has no impact verdict"
    );
    assert!(
        !spans.iter().any(|(path, _)| path == "action_blocked"),
        "unapplied advice cannot be classified as harmful"
    );
}

/// expect: "Exhaustion remains observable after the cap's own window refills it" [P9]
#[tokio::test(start_paused = true)]
async fn cap_exhaustion_is_observed_after_window_refill() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let cyber = CyberneticsLoop::new(ledger).with_alerts_channel(tx);
    let agent = WebID::from_persona(b"window-refill-agent");
    {
        let manager = cyber.call_cap_manager.read().await;
        manager.register_call_cap(agent, 1).await;
        assert_eq!(
            manager.charge_metered(&agent).await,
            crate::CallMeterOutcome::Charged
        );
    }

    tokio::time::advance(std::time::Duration::from_secs(10)).await;
    assert_eq!(
        cyber.charge_call_metered(&agent).await,
        crate::CallMeterOutcome::Charged,
        "the cap refills without a tick"
    );

    cyber.tick().await;
    let alert = rx.try_recv().expect("exhaustion alert");
    assert!(alert.message.contains("exhausted"));
    assert!(
        rx.try_recv().is_err(),
        "the same exhaustion must not be reported twice"
    );
}

/// Call-cap exhaustion is observed once without a tick reset: the cap's
/// own window refills it, the event flag survives until the tick drains it,
/// and a second act() does not re-alert. The alert remains board-reviewable.
#[tokio::test(start_paused = true)]
async fn cap_exhaustion_is_observed_once_without_tick_reset() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation_loop.set_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
    regulation_loop.set_alert_escalation_sink(Some(escalation.clone()));

    let agent = WebID::from_persona(b"agent-x");
    {
        let cap_manager = regulation_loop.call_cap_manager.read().await;
        cap_manager.register_call_cap(agent, 2).await;
        // Exhaust between ticks, as metered dispatches would.
        cap_manager.charge_metered(&agent).await;
        cap_manager.charge_metered(&agent).await;
    }

    // No live alerts channel wired — the alert falls to the archive, which
    // is durable retention: the cap alert is typed and retained.
    let tally = regulation_loop.act(&[]).await;
    assert_eq!(
        tally.delivery,
        crate::cybernetics_loop::DeliveryTally {
            typed: 1,
            retained: 1,
            lost: 0,
        }
    );
    assert_eq!(
        tally.outcome.pending, 1,
        "a retained cap-exhaustion escalation awaits an outcome"
    );

    {
        let records = archive.0.lock().unwrap_or_else(|e| e.into_inner());
        let exhaustion_records: Vec<_> = records
            .iter()
            .filter(|(path, observation)| {
                path.contains("algedonic")
                    && observation
                        .get("message")
                        .and_then(|m| m.as_str())
                        .is_some_and(|m| m.contains("exhausted"))
            })
            .collect();
        assert_eq!(
            exhaustion_records.len(),
            1,
            "the exhausted agent must produce exactly one alert: {records:#?}"
        );
        assert!(
            exhaustion_records[0]
                .1
                .get("message")
                .and_then(|m| m.as_str())
                .is_some_and(|m| m.contains(&agent.to_string())),
            "the alert must name the exhausted agent"
        );
    }

    // The tick no longer resets the cap; only the cap's window does.
    let statuses = regulation_loop
        .call_cap_manager
        .read()
        .await
        .all_agent_statuses()
        .await;
    let status = statuses
        .iter()
        .find(|(id, _)| *id == agent)
        .expect("registered");
    assert_eq!((status.1.ceiling, status.1.remaining), (2, 0));

    // Control: a second act() with no new charges does not re-alert or
    // contribute another typed disposition.
    assert_eq!(
        regulation_loop.act(&[]).await.delivery,
        crate::cybernetics_loop::DeliveryTally::default()
    );
    tokio::time::advance(std::time::Duration::from_secs(10)).await;
    assert_eq!(
        regulation_loop
            .call_cap_manager
            .read()
            .await
            .charge_metered(&agent)
            .await,
        crate::CallMeterOutcome::Charged
    );
    let records = archive.0.lock().unwrap_or_else(|e| e.into_inner());
    assert_eq!(
        records
            .iter()
            .filter(|(path, observation)| {
                path.contains("algedonic")
                    && observation
                        .get("message")
                        .and_then(|m| m.as_str())
                        .is_some_and(|m| m.contains("exhausted"))
            })
            .count(),
        1,
        "a replenished agent must not re-alert"
    );

    // The exhaustion alert IS board-reviewable (T3 ruling): the fresh
    // post-charge exhaustion persisted exactly one review delivery — and
    // the replenished control cycle above produced no second one.
    let persisted = escalation.persisted.lock().expect("persisted");
    assert_eq!(
        persisted.len(),
        1,
        "fresh cap exhaustion creates exactly one review delivery"
    );
    assert!(
        persisted[0].contains(&agent.to_string()),
        "the review delivery names the exhausted agent"
    );
}

/// expect: "Cap-exhaustion delivery with no board, archive, or live channel reaches cycle health as a delivery failure"
#[tokio::test(start_paused = true)]
async fn cap_exhaustion_without_sinks_records_delivery_failure() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    let agent = WebID::from_persona(b"sinkless-agent");
    {
        let manager = regulation_loop.call_cap_manager.read().await;
        manager.register_call_cap(agent, 2).await;
        manager.charge_metered(&agent).await;
        manager.charge_metered(&agent).await;
    }

    regulation_loop.tick().await;

    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_delivery_failures, 1);
}

/// expect: "Routing advice does not prove that an alert cleared" [P9]
#[tokio::test]
async fn routing_advice_does_not_resolve_alert() {
    let sink = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation_loop.set_alert_escalation_sink(Some(sink.clone()));
    let action = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("test_escalation"),
    );
    regulation_loop.route_action_as_alert(&action).await;
    assert_eq!(sink.persisted.lock().expect("persisted").len(), 1);
}

/// expect: "Notify is a handled observation and a board-confirmed Escalate is retained"
#[tokio::test]
async fn delivery_tally_counts_notify_and_confirmed_escalation_as_retained() {
    let escalation = Arc::new(ConfirmingEscalationSink::new());
    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation_loop.set_alert_escalation_sink(Some(escalation));
    let notify = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Notify,
        RegulatoryActionParams::reason("informational_observation"),
    );

    let tally = regulation_loop
        .act(&[notify, fallback_alert_action()])
        .await;

    assert_eq!(
        tally.delivery,
        crate::cybernetics_loop::DeliveryTally {
            typed: 2,
            retained: 2,
            lost: 0,
        }
    );
    assert_eq!(
        tally.outcome.not_applicable, 1,
        "Notify has no outcome path"
    );
    assert_eq!(tally.outcome.pending, 1, "retained Escalate is pending");
}

/// A sink that confirms card delivery and replays scripted outcome
/// observations on reconcile.
struct OutcomeScriptSink {
    observations: Mutex<Vec<crate::OutcomeObservation>>,
    open_cards: Mutex<Vec<crate::OpenConditionCard>>,
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for OutcomeScriptSink {
    async fn reconcile(
        &self,
        _observations: &[Signal],
        _pending: &[crate::OutcomeProbe],
    ) -> Result<crate::Reconciliation, crate::AlertPersistError> {
        Ok(crate::Reconciliation {
            outcomes: std::mem::take(&mut *self.observations.lock().expect("observations lock")),
            open_cards: std::mem::take(&mut *self.open_cards.lock().expect("open cards lock")),
        })
    }

    async fn try_persist_alert(
        &self,
        _output: &str,
        _confidence: f64,
        _error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        Ok(crate::AlertDeliveryOutcome::Confirmed(Some(
            "card-1".to_string(),
        )))
    }
}

fn outcome_observation(id: u64, outcome: crate::ObservedOutcome) -> crate::OutcomeObservation {
    crate::OutcomeObservation {
        intervention_id: id,
        outcome: Some(outcome),
        card_task_id: Some("card-1".to_string()),
        evidence: crate::OutcomeEvidence {
            source: "test".to_string(),
            card_task_id: Some("card-1".to_string()),
            card_status: Some("done".to_string()),
            observed_at: chrono::Utc::now(),
            detail: "test evidence".to_string(),
        },
    }
}

fn open_card(condition: &str, task_id: &str, status: &str) -> crate::OpenConditionCard {
    crate::OpenConditionCard {
        condition: condition.to_string(),
        task_id: task_id.to_string(),
        status: status.to_string(),
    }
}

fn scripted_outcome_sink(
    observations: Vec<crate::OutcomeObservation>,
    open_cards: Vec<crate::OpenConditionCard>,
) -> Arc<OutcomeScriptSink> {
    Arc::new(OutcomeScriptSink {
        observations: Mutex::new(observations),
        open_cards: Mutex::new(open_cards),
    })
}

fn loop_with_sink(
    ledger: &Arc<RwLock<RegulationLedger>>,
    archive: Option<&Arc<CapturingSink>>,
    sink: Arc<dyn crate::AlertEscalationSink>,
) -> CyberneticsLoop {
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(ledger));
    if let Some(archive) = archive {
        regulation_loop = regulation_loop
            .with_event_sink(Arc::clone(archive) as Arc<dyn hkask_types::RegulationSink>);
    }
    regulation_loop.set_alert_escalation_sink(Some(sink));
    regulation_loop
}

async fn assert_verified_outcome(ledger: &Arc<RwLock<RegulationLedger>>, expected_pending: u64) {
    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_coverage, Some(1.0));
    assert_eq!(health.last_cycle_outcome_pending, expected_pending);
    assert_eq!(health.last_cycle_outcome_unknown, 0);
}

fn assert_intervention_spans(archive: &Arc<CapturingSink>, expected: usize, message: &str) {
    let spans = archive.0.lock().expect("archive lock");
    assert_eq!(
        spans
            .iter()
            .filter(|(path, _)| path == "reg.outcome.intervention")
            .count(),
        expected,
        "{message}"
    );
}

/// expect: "A verified outcome moves coverage from unknown to computed and pending decrements once"
#[tokio::test]
async fn verified_outcome_moves_coverage_and_decrements_pending_once() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = scripted_outcome_sink(Vec::new(), Vec::new());
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = loop_with_sink(&ledger, Some(&archive), escalation.clone());

    let first = regulation_loop.act(&[fallback_alert_action()]).await;
    assert_eq!(first.outcome.pending, 1);
    assert_eq!(first.outcome.verified, 0);
    let second = regulation_loop.act(&[fallback_alert_action()]).await;
    assert_eq!(
        second.outcome.pending, 1,
        "a repeat disposition must not inflate the pending stock"
    );

    regulation_loop.tick().await;
    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_coverage, None);
    assert_eq!(health.last_cycle_outcome_pending, 1);

    // The same evidence twice in one batch resolves exactly once.
    {
        let mut observations = escalation.observations.lock().expect("observations lock");
        observations.push(outcome_observation(1, crate::ObservedOutcome::Verified));
        observations.push(outcome_observation(1, crate::ObservedOutcome::Verified));
    }
    regulation_loop.tick().await;
    assert_verified_outcome(&ledger, 0).await;
    assert_intervention_spans(&archive, 1, "duplicate evidence must not double-count");
}

/// expect: "A sink whose board delivery failed can still report open cards"
struct ArchiveOnlySink {
    open_cards: Mutex<Vec<crate::OpenConditionCard>>,
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for ArchiveOnlySink {
    async fn reconcile(
        &self,
        _observations: &[Signal],
        _pending: &[crate::OutcomeProbe],
    ) -> Result<crate::Reconciliation, crate::AlertPersistError> {
        Ok(crate::Reconciliation {
            outcomes: Vec::new(),
            open_cards: std::mem::take(&mut *self.open_cards.lock().expect("open cards lock")),
        })
    }

    async fn try_persist_alert(
        &self,
        _output: &str,
        _confidence: f64,
        _error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        Err(crate::AlertPersistError::BoardWrite(
            "board unavailable".to_string(),
        ))
    }
}

/// expect: "A restart adopts pre-existing open condition cards once"
#[tokio::test]
async fn restart_adopts_open_condition_cards_once() {
    let cards = vec![
        open_card("memory_store_growth", "card-1", "ready"),
        open_card("tool_reliability_degraded", "card-2", "review"),
    ];
    let escalation = scripted_outcome_sink(Vec::new(), cards.clone());
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = loop_with_sink(&ledger, None, escalation.clone());

    regulation_loop.tick().await;
    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_coverage, None);
    assert_eq!(health.last_cycle_outcome_pending, 2);
    assert_eq!(health.last_cycle_outcome_unknown, 0);

    // The next successful reconcile sees the same open cards; adoption is
    // idempotent through the condition key.
    *escalation.open_cards.lock().expect("open cards lock") = cards;
    regulation_loop.tick().await;
    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_pending, 2);
    assert_eq!(health.last_cycle_outcome_coverage, None);
}

/// expect: "An adopted card verified Done resolves once with coverage and one span"
#[tokio::test]
async fn adopted_card_verified_done_resolves_once() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = scripted_outcome_sink(
        Vec::new(),
        vec![open_card("memory_store_growth", "card-1", "ready")],
    );
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = loop_with_sink(&ledger, Some(&archive), escalation.clone());

    regulation_loop.tick().await;
    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_pending, 1);
    assert_eq!(health.last_cycle_outcome_coverage, None);

    escalation
        .observations
        .lock()
        .expect("observations lock")
        .push(outcome_observation(1, crate::ObservedOutcome::Verified));
    regulation_loop.tick().await;

    assert_verified_outcome(&ledger, 0).await;
    assert_intervention_spans(&archive, 1, "an adopted intervention resolves exactly once");
}

/// expect: "Archive-only pending interventions survive adoption unchanged"
#[tokio::test]
async fn archive_only_pending_is_unaffected_by_adoption() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = Arc::new(ArchiveOnlySink {
        open_cards: Mutex::new(Vec::new()),
    });
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = loop_with_sink(&ledger, Some(&archive), escalation.clone());

    let archived = regulation_loop.act(&[fallback_alert_action()]).await;
    assert_eq!(archived.outcome.pending, 1, "archive retained the Escalate");

    *escalation.open_cards.lock().expect("open cards lock") =
        vec![open_card("tool_reliability_degraded", "card-2", "ready")];
    regulation_loop.tick().await;

    let health = ledger.read().await.regulation_health().await;
    assert_eq!(
        health.last_cycle_outcome_pending, 2,
        "the archive-only condition and the adopted card are distinct obligations"
    );
    assert_eq!(health.last_cycle_outcome_coverage, None);
}

/// expect: "An unobservable outcome is terminal, separate, and never coverage evidence"
#[tokio::test]
async fn unknown_outcome_is_terminal_and_not_coverage_evidence() {
    let escalation = scripted_outcome_sink(Vec::new(), Vec::new());
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let regulation_loop = loop_with_sink(&ledger, None, escalation.clone());

    regulation_loop.act(&[fallback_alert_action()]).await;
    escalation
        .observations
        .lock()
        .expect("observations lock")
        .push(outcome_observation(1, crate::ObservedOutcome::Unknown));
    regulation_loop.tick().await;

    let health = ledger.read().await.regulation_health().await;
    assert_eq!(health.last_cycle_outcome_coverage, None);
    assert_eq!(health.last_cycle_outcome_pending, 0);
    assert_eq!(health.last_cycle_outcome_unknown, 1);
}

/// expect: "A computed escalation with no board, archive, or live channel is lost, not handled"
#[tokio::test]
async fn delivery_tally_marks_sinkless_escalation_lost() {
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));

    let tally = regulation_loop.act(&[fallback_alert_action()]).await;

    assert_eq!(
        tally.delivery,
        crate::cybernetics_loop::DeliveryTally {
            typed: 1,
            retained: 0,
            lost: 1,
        }
    );
    assert_eq!(
        tally.outcome.pending, 0,
        "a lost escalation has no outcome path"
    );
}

/// expect: "One retained and one lost escalation is a delivery failure"
#[tokio::test]
async fn delivery_tally_separates_retained_from_lost() {
    struct SelectiveEscalationSink;

    #[async_trait::async_trait]
    impl crate::AlertEscalationSink for SelectiveEscalationSink {
        async fn try_persist_alert(
            &self,
            output: &str,
            _confidence: f64,
            _error_context: &str,
        ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
            if output.contains("persistent_fallback_condition") {
                Ok(crate::AlertDeliveryOutcome::Confirmed(Some(
                    "card-1".to_string(),
                )))
            } else {
                Err(crate::AlertPersistError::BoardWrite(
                    "board unavailable".to_string(),
                ))
            }
        }
    }

    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation_loop.set_alert_escalation_sink(Some(Arc::new(SelectiveEscalationSink)));
    let lost = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("unconfirmed_condition"),
    );

    let tally = regulation_loop.act(&[fallback_alert_action(), lost]).await;

    assert_eq!(
        tally.delivery,
        crate::cybernetics_loop::DeliveryTally {
            typed: 2,
            retained: 1,
            lost: 1,
        }
    );
    assert_eq!(tally.outcome.pending, 1);
}

/// expect: "A repeat is written once to its open card and does not replay the live alert" [P9]
#[tokio::test]
async fn repeat_uses_the_delivery_result_without_a_second_board_read() {
    struct SingleDeliveryRecorder(std::sync::atomic::AtomicUsize);
    #[async_trait::async_trait]
    impl crate::AlertEscalationSink for SingleDeliveryRecorder {
        async fn try_persist_alert(
            &self,
            _output: &str,
            _confidence: f64,
            _context: &str,
        ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
            let call = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::AlertDeliveryOutcome::Confirmed(if call == 0 {
                Some("card-1".to_string())
            } else {
                None
            }))
        }
    }
    let recorder = Arc::new(SingleDeliveryRecorder(std::sync::atomic::AtomicUsize::new(
        0,
    )));
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(archive.clone() as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_alert_escalation_sink(Some(recorder.clone()));
    let action = RegulatoryAction::new(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("repeat_delivery_contract"),
    );
    assert!(regulation.route_action_as_alert(&action).await);
    // A confirmed repeat is delivered on the repeat cadence, not every cycle.
    for _ in 0..crate::cybernetics_loop::alert_ledger::BOARD_REPEAT_INTERVAL_CYCLES {
        regulation
            .pending_alerts
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .end_cycle();
    }
    assert!(regulation.route_action_as_alert(&action).await);
    assert_eq!(recorder.0.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(
        archive.0.lock().expect("archive").len(),
        1,
        "a repeat comment must not re-emit the archive alert"
    );
}

/// Experimentation-stuck escalations carry the stuck experiment ids in the
/// board card's context — the count in the message cannot name WHICH
/// experiments to unstick (the L25 identity impedance, repaired at the
/// delivery boundary exactly like the tool-reliability breakdown
/// above).
#[tokio::test]
async fn experimentation_alert_carries_stuck_experiment_ids() {
    struct StuckSource(Vec<String>);
    #[async_trait::async_trait]
    impl crate::sensor_provider::ExperimentationHealthSource for StuckSource {
        async fn stuck_running_experiments(
            &self,
            _stale_days: u32,
        ) -> Result<Vec<String>, crate::sensor_provider::ExperimentationHealthError> {
            Ok(self.0.clone())
        }
    }
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    regulation_loop.set_alert_escalation_sink(Some(escalation.clone()));
    regulation_loop.set_experimentation_health_source(Arc::new(StuckSource(vec![
        "exp_stale".to_string(),
        "exp_spent".to_string(),
    ])));
    // The sense phase's observation the alert routing looks up; seed it
    // directly so the test exercises the routing, not the bus.
    regulation_loop.observations.lock().insert(
        SignalMetric::ExperimentationStuckExperiments,
        Signal::new(
            LoopId::Cybernetics,
            SignalMetric::ExperimentationStuckExperiments,
            2.0,
            0.0,
        ),
    );

    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::with_data(
            "experimentation_stuck_experiments_exceeded",
            RegulationData::ExperimentationStuckExperimentsExceeded {
                count: 2.0,
                threshold: 0.0,
            },
        ),
        SignalMetric::ExperimentationStuckExperiments,
    );
    regulation_loop.route_action_as_alert(&action).await;

    let contexts = escalation.contexts.lock().expect("contexts");
    assert_eq!(
        contexts.len(),
        1,
        "the stuck-experiment alert persists once"
    );
    let context: serde_json::Value =
        serde_json::from_str(&contexts[0]).expect("error_context is JSON");
    let stuck = context
        .get("stuck_experiments")
        .expect("evolution-stuck alerts carry the stuck ids");
    assert!(
        stuck.to_string().contains("exp_stale") && stuck.to_string().contains("exp_spent"),
        "the context names both stuck experiments: {stuck}"
    );
    assert!(
        context.get("blocked_experiments").is_none(),
        "empty blocked queue omits blocked_experiments"
    );
}

#[tokio::test]
async fn experimentation_alert_surfaces_blocked_queue_separately() {
    struct MixedSource;
    #[async_trait::async_trait]
    impl crate::sensor_provider::ExperimentationHealthSource for MixedSource {
        async fn stuck_running_experiments(
            &self,
            _stale_days: u32,
        ) -> Result<Vec<String>, crate::sensor_provider::ExperimentationHealthError> {
            Ok(vec!["exp_stale".to_string()])
        }

        async fn blocked_running_experiments(
            &self,
        ) -> Result<Vec<(String, String)>, crate::sensor_provider::ExperimentationHealthError>
        {
            Ok(vec![(
                "exp_budget_wait".to_string(),
                "resource_budget".to_string(),
            )])
        }
    }
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    regulation_loop.set_alert_escalation_sink(Some(escalation.clone()));
    regulation_loop.set_experimentation_health_source(Arc::new(MixedSource));
    regulation_loop.observations.lock().insert(
        SignalMetric::ExperimentationStuckExperiments,
        Signal::new(
            LoopId::Cybernetics,
            SignalMetric::ExperimentationStuckExperiments,
            1.0,
            0.0,
        ),
    );
    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::with_data(
            "experimentation_stuck_experiments_exceeded",
            RegulationData::ExperimentationStuckExperimentsExceeded {
                count: 1.0,
                threshold: 0.0,
            },
        ),
        SignalMetric::ExperimentationStuckExperiments,
    );
    regulation_loop.route_action_as_alert(&action).await;

    let contexts = escalation.contexts.lock().expect("contexts");
    let context: serde_json::Value =
        serde_json::from_str(&contexts[0]).expect("error_context is JSON");
    assert_eq!(
        context["stuck_experiments"],
        serde_json::json!(["exp_stale"])
    );
    assert_eq!(
        context["blocked_experiments"],
        serde_json::json!([{"id": "exp_budget_wait", "block_reason": "resource_budget"}])
    );
}

/// Tool-reliability alerts carry the per-domain outcome breakdown in
/// the board card's context and the `reg.outcome.tool_domains` span
/// (what the algedonic log serves via
/// `curator_algedonic_log`). Before this, the escalation carried only
/// the aggregate success rate — triage could see THAT tools were
/// failing but never WHICH domain or with what error kinds.
#[tokio::test]
async fn tool_reliability_alert_carries_outcome_breakdown() {
    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    {
        let ledger_guard = ledger.read().await;
        for _ in 0..crate::sensor_provider::TOOL_RELIABILITY_MIN_DOMAIN_SAMPLES {
            ledger_guard
                .record_outcome("media", false, Some("internal"))
                .await;
        }
    }
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
    regulation_loop.set_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
    regulation_loop.set_alert_escalation_sink(Some(escalation.clone()));
    // The sense phase records the observation the alert routing looks
    // up; seed it directly so the test exercises the routing, not the bus.
    regulation_loop.observations.lock().insert(
        SignalMetric::ToolReliability,
        Signal::new(
            LoopId::Cybernetics,
            SignalMetric::ToolReliability,
            0.0,
            0.80,
        ),
    );

    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::with_data(
            "tool_reliability_degraded",
            RegulationData::ToolReliabilityDegraded {
                reliability: 0.0,
                threshold: 0.8,
            },
        ),
        SignalMetric::ToolReliability,
    );
    regulation_loop.route_action_as_alert(&action).await;

    let contexts = escalation.contexts.lock().expect("contexts");
    assert_eq!(contexts.len(), 1, "the degradation alert persists once");
    let context: serde_json::Value =
        serde_json::from_str(&contexts[0]).expect("error_context is JSON");
    let breakdown = context
        .get("outcome_breakdown")
        .expect("tool-reliability alerts carry the breakdown");
    assert!(
        breakdown.to_string().contains("media"),
        "the breakdown names the failing domain: {breakdown}"
    );
    assert!(
        breakdown.to_string().contains("internal"),
        "the breakdown carries the error kind: {breakdown}"
    );

    let spans = archive.0.lock().unwrap_or_else(|e| e.into_inner());
    let tool_domains: Vec<_> = spans
        .iter()
        .filter(|(path, _)| path == "reg.outcome.tool_domains")
        .collect();
    assert_eq!(tool_domains.len(), 1, "one breakdown span at alert time");
    assert!(
        tool_domains[0]
            .1
            .get("domains")
            .expect("domains field")
            .to_string()
            .contains("media"),
        "the span names the failing domain"
    );
}

/// dropping actions and leaving the loop open for those metrics. The
/// match is now exhaustive (no `_ =>` arm), so the compiler enforces
/// closure at compile time. This test verifies the behavioral side:
/// each newly-handled arm actually returns Some(action).
#[test]
fn build_regulation_action_produces_action_for_all_new_reasons() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let regulation_loop =
            CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
        let policy = RegulationPolicy::default();

        // (metric, direction, value, set_point) for each newly-handled rule.
        // AboveSetPoint: value > set_point. BelowSetPoint: value < set_point.
        use DeviationDirection::*;
        use SignalMetric::*;
        let cases: &[(SignalMetric, DeviationDirection, f64, f64)] = &[
            // Memory-store growth (Escalate, AboveSetPoint — algedonic card
            // c148d75d: the forgetting-valve breach reaches the board)
            (TripleCount, AboveSetPoint, 1.0, 0.0),
            // Category A: Observational (Notify, AboveSetPoint)
            (LowConfidenceCount, AboveSetPoint, 1.0, 0.0),
            (ConsolidationCandidates, AboveSetPoint, 1.0, 0.0),
            (PendingEscalations, AboveSetPoint, 1.0, 0.0),
            // Category B: Meta-regulatory (Escalate, AboveSetPoint)
            (AlgedonicEvents, AboveSetPoint, 1.0, 0.0),
            (AlgedonicLogApproachingCap, AboveSetPoint, 1.0, 0.0),
            (MetacognitionCriticalAlerts, AboveSetPoint, 1.0, 0.0),
            // Category C: Domain-specific
            (MemoryLife, BelowSetPoint, 0.0, 1.0),
            (CircuitBreakerState, AboveSetPoint, 1.0, 0.0),
            (InferenceModelAvailable, BelowSetPoint, 0.0, 1.0),
            (ContextServerHealth, BelowSetPoint, 0.0, 1.0),
            (OcrSilentFailures, AboveSetPoint, 14.0, 0.0),
            (ExperimentationStuckExperiments, AboveSetPoint, 2.0, 0.0),
        ];

        for &(metric, direction, value, set_point) in cases {
            let signal = Signal::new(LoopId::Cybernetics, metric, value, set_point);
            let deviation = Deviation::from_signal(&signal)
                .unwrap_or_else(|| panic!("{metric:?} should deviate from set_point"));
            assert_eq!(
                deviation.direction, direction,
                "{metric:?} deviation direction mismatch"
            );
            let proposed = policy.decide(&deviation);
            assert!(
                !proposed.is_empty(),
                "{metric:?} {:?} must have a policy rule",
                direction
            );
            for p in proposed {
                let action = regulation_loop.build_regulation_action(&deviation, p).await;
                assert!(
                    action.is_some(),
                    "{metric:?} {:?} build_regulation_action returned None for reason {:?}",
                    direction,
                    p.reason
                );
            }
        }
    });
}

/// Notify is a truthful handled disposition and contributes to response coverage.
#[test]
fn compute_includes_notify_dispositions() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let regulation_loop =
            CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
        // LowConfidenceCount AboveSetPoint triggers a Notify rule. (The
        // original fixture was TripleCount; it escalates since algedonic
        // card c148d75d — see
        // growth_breach_escalates_to_the_board_and_recovery_does_not.)
        let signal = Signal::new(
            LoopId::Cybernetics,
            SignalMetric::LowConfidenceCount,
            1.0,
            0.0,
        );
        let deviation = Deviation::from_signal(&signal)
            .expect("LowConfidenceCount 1.0 vs set_point 0.0 should deviate");
        let actions = regulation_loop.compute(&[deviation]).await;
        assert_eq!(actions.len(), 1);
        assert!(
            actions
                .first()
                .is_some_and(|action| action.action_type == ActionType::Notify),
            "the observation must be represented as a handled Notify disposition"
        );
    });
}

/// algedonic card c148d75d (cadence decision on card 1c02ef3c, metric (a)):
/// the memory-store growth breach escalates through the standard algedonic
/// path — the board card class is `memory_store_growth` (the reason string
/// the delivery path carries into the card) — and a store under the ceiling
/// fires nothing. The sensor reads state (sheddable-tier h_mem count vs
/// `triple_count_max`), never events, so the therapy session that reduces
/// the count is the response, not a new breach: the under-ceiling case is
/// exactly the post-therapy state.
#[tokio::test]
async fn growth_breach_escalates_to_the_board_and_recovery_does_not() {
    let (source, regulation) = loop_with_memory_observations();

    // Over the ceiling (fixture sheddable-tier count 1_000_000 vs the 4_000 default).
    let over = regulation.sense().await;
    let growth_signal = over
        .iter()
        .find(|signal| signal.metric == SignalMetric::TripleCount)
        .expect("an over-ceiling store must be sensed on TripleCount");
    let growth = Deviation::from_signal(growth_signal)
        .expect("an over-ceiling TripleCount signal must deviate");
    assert_eq!(growth.direction, DeviationDirection::AboveSetPoint);
    let actions = regulation.compute(&[growth]).await;
    let escalation = actions
        .iter()
        .find(|action| action.metric == Some(SignalMetric::TripleCount))
        .expect("the growth breach must produce an action");
    assert_eq!(
        escalation.action_type,
        ActionType::Escalate,
        "the growth breach must escalate (algedonic card class memory_store_growth), not Notify"
    );

    // Under the ceiling (fixture h_mem_count 0) — the post-therapy state.
    source.0.store(1, std::sync::atomic::Ordering::SeqCst);
    let under = regulation.sense().await;
    assert!(
        under
            .iter()
            .all(|signal| signal.metric != SignalMetric::TripleCount
                || Deviation::from_signal(signal).is_none()),
        "an under-ceiling store must not deviate on TripleCount"
    );
}

/// The re-scope boundary (operator ruling on algedonic card 33b0eebb,
/// option (A), 2026-10-18): the growth ceiling counts the SHEDDABLE tiers
/// (turn storage + goal events) — the tiers with forgetting valves, whose
/// growth above a ceiling genuinely signals a stuck valve. An
/// additive-tier-only store above the old ceiling's total (1_000_000
/// knowledge rows, sheddable tiers at 0) must NOT breach — the knowledge
/// layer is additive-by-design (distillation appends lessons, nothing
/// deletes them; recall quality is protected by confidence decay, not
/// deletion). Under the pre-flip sensor (which counted the whole store),
/// this exact state deviated on TripleCount — that is the recurring
/// `memory_store_growth` false positive this re-scope eliminates. The
/// real prefix-scoped exclusion (`sheddable_h_mem_count` against a real
/// `MemoryStore`) is pinned in `kask_bridge`.
#[tokio::test]
async fn additive_only_store_above_the_old_ceiling_does_not_breach() {
    let (source, regulation) = loop_with_memory_observations();

    // Additive-tier-only growth: case 3 — 1_000_000 knowledge rows,
    // sheddable tiers at 0.
    source.0.store(3, std::sync::atomic::Ordering::SeqCst);
    let sensed = regulation.sense().await;
    assert!(
        sensed
            .iter()
            .all(|signal| signal.metric != SignalMetric::TripleCount
                || Deviation::from_signal(signal).is_none()),
        "an additive-tier-only store must not deviate on TripleCount — the \
         knowledge layer's growth is distillation working, not a valve stall"
    );

    // And the positive half still holds: a sheddable-tier breach still fires
    // (case 0 — the breach state; also asserted by
    // growth_breach_escalates_to_the_board_and_recovery_does_not).
    source.0.store(0, std::sync::atomic::Ordering::SeqCst);
    let breach = regulation.sense().await;
    assert!(
        breach
            .iter()
            .any(|signal| signal.metric == SignalMetric::TripleCount
                && Deviation::from_signal(signal).is_some()),
        "a sheddable-tier store above the ceiling must still deviate on TripleCount"
    );
}

/// Fidelity matching uses typed metric identity only. An event-only
/// action has no metric, and its reason must not be parsed as a substitute:
/// the retired string fallback produced false positives by conflating
/// direction words such as "low" across unrelated conditions.
#[test]
fn from_cycle_fidelity_requires_typed_metric() {
    use crate::loops::core::{LoopMetrics, TriggerOrigin};
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::ToolReliability, 0.1, 0.2);
    let deviation = Deviation::from_signal(&signal).unwrap();
    let action = RegulatoryAction {
        target: LoopId::Curation,
        action_type: ActionType::Escalate,
        parameters: RegulatoryActionParams::reason("some_unrelated_low_thing"),
        metric: None,
        severity: hkask_types::EscalationSeverity::Critical,
    };
    let metrics = LoopMetrics::from_cycle(
        0,
        &[deviation],
        &[action],
        &crate::loops::core::CycleOutcome::default(),
        0,
        TriggerOrigin::Scheduled,
    );
    assert_eq!(
        metrics.fidelity_score, 0.0,
        "an action without a typed metric must not match via reason-string fallback"
    );
}

/// The loop + memory-source fixture shared by the memory tests below
/// (the 2026-10-09 duplication-ratchet diagnosis measured the two
/// tests' identical setup as a net-new intra-file cluster).
fn loop_with_memory_observations() -> (Arc<MemoryObservations>, CyberneticsLoop) {
    let source = Arc::new(MemoryObservations(std::sync::atomic::AtomicUsize::new(0)));
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_memory_health_source(source.clone());
    (source, regulation)
}

/// Case-indexed memory-source double: 0 = sheddable tiers at 1_000_000 (the
/// breach state), 1 = sheddable tiers at 0 (healthy, post-therapy), 2 = store
/// unavailable (`None` — must mask as unavailability, never as zero), 3 =
/// additive-tier-only growth (1_000_000 knowledge rows, sheddable tiers at 0 —
/// the re-scope boundary case; the real prefix-scoped exclusion is pinned in
/// `kask_bridge` against a real `MemoryStore`).
struct MemoryObservations(std::sync::atomic::AtomicUsize);
#[async_trait::async_trait]
impl crate::MemoryHealthSource for MemoryObservations {
    async fn sheddable_h_mem_count(&self) -> Option<usize> {
        match self.0.load(std::sync::atomic::Ordering::SeqCst) {
            0 => Some(1_000_000),
            1 | 3 => Some(0),
            _ => None,
        }
    }
    async fn low_confidence_count(&self, _: f64) -> Option<usize> {
        self.sheddable_h_mem_count().await
    }
    async fn memory_life_days(&self) -> f64 {
        if self.0.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            0.0
        } else {
            36_500.0
        }
    }
}

/// expect: "Every memory metric can report recovery independently; unavailable stores do not report zero" [P9]
#[tokio::test]
async fn memory_observations_report_all_metrics_and_recovery() {
    let (source, regulation) = loop_with_memory_observations();
    let metrics = [
        SignalMetric::MemoryLife,
        SignalMetric::TripleCount,
        SignalMetric::LowConfidenceCount,
        SignalMetric::ConsolidationCandidates,
    ];
    let degraded = regulation.sense().await;
    for metric in metrics {
        let signal = degraded
            .iter()
            .find(|signal| signal.metric == metric)
            .expect("every memory metric sensed");
        assert!(Deviation::from_signal(signal).is_some(), "{metric:?}");
    }
    source.0.store(1, std::sync::atomic::Ordering::SeqCst);
    let healthy = regulation.sense().await;
    for metric in metrics {
        let signal = healthy
            .iter()
            .find(|signal| signal.metric == metric)
            .expect("healthy metric observable");
        assert!(Deviation::from_signal(signal).is_none(), "{metric:?}");
        assert!(
            degraded
                .iter()
                .find(|signal| signal.metric == metric)
                .expect("trigger")
                .recovered_by(signal)
        );
    }
    source.0.store(2, std::sync::atomic::Ordering::SeqCst);
    let unavailable = regulation.sense().await;
    assert_eq!(
        unavailable
            .iter()
            .filter(|signal| metrics.contains(&signal.metric))
            .count(),
        1,
        "only configuration remains observable without a store"
    );
    assert_eq!(
        regulation.sensor_coverage_handle().read().reading(),
        crate::loops::SenseReading::Fault,
        "an unavailable configured store must not read as healthy"
    );
}

/// D-sensing (2026-08-30): the algedonic log's population state must be
/// sensed — `AlgedonicEvents`, `PendingEscalations`, and
/// `MetacognitionCriticalAlerts` were policy-only (rules that could never
/// fire) before this. A clean log emits healthy zero observations; a critical
/// outcome alert (0% success → Critical, escalated) emits all three with
/// value 1.0 against set-point 0.0.
#[test]
fn sense_reports_algedonic_log_population() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
        let regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));

        // Healthy observations distinguish recovery from unavailable sensing.
        let signals = regulation_loop.sense().await;
        for metric in [
            SignalMetric::AlgedonicEvents,
            SignalMetric::PendingEscalations,
            SignalMetric::MetacognitionCriticalAlerts,
        ] {
            let signal = signals
                .iter()
                .find(|signal| signal.metric == metric)
                .unwrap_or_else(|| panic!("{metric:?} must be observed"));
            assert_eq!(signal.value, 0.0);
            assert_eq!(signal.set_point, 0.0);
            assert!(Deviation::from_signal(signal).is_none());
        }

        // An Info-only log must not create a deviation: Info entries
        // are healthy-range diagnostics (a variety check slightly below
        // expected), not review demands. Before the actionable-count
        // fix, any log population — including normal-use Info noise —
        // fired the sensor as a standing escalation.
        {
            let ledger_guard = ledger.read().await;
            ledger_guard
                .increment_variety("variety_info_test", "only_tool")
                .await;
            let log_count = ledger_guard.alert_log_count().await;
            drop(ledger_guard);
            assert!(
                log_count > 0,
                "sanity: the variety check pushed an Info alert"
            );
        }
        let signals = regulation_loop.sense().await;
        let signal = signals
            .iter()
            .find(|signal| signal.metric == SignalMetric::AlgedonicEvents)
            .expect("Info-only log must remain observable");
        assert_eq!(signal.value, 0.0);
        assert_eq!(signal.set_point, 0.0);
        assert!(Deviation::from_signal(signal).is_none());

        // A critical outcome alert: 0% success over 5 operations
        // (the minimum sample `check_outcome` evaluates) → Critical,
        // escalated. `record_outcome` re-checks thresholds on every record,
        // so the alert fires on the fifth failure.
        let ledger_guard = ledger.read().await;
        for _ in 0..5 {
            ledger_guard.record_outcome("sense_test", false, None).await;
        }
        let alert_count = ledger_guard.alert_log_count().await;
        drop(ledger_guard);
        assert!(alert_count > 0, "0% success must produce an alert");

        let signals = regulation_loop.sense().await;
        for (metric, expected_value) in [
            (SignalMetric::AlgedonicEvents, 1.0),
            (SignalMetric::PendingEscalations, 1.0),
            (SignalMetric::MetacognitionCriticalAlerts, 1.0),
        ] {
            let signal = signals
                .iter()
                .find(|s| s.metric == metric)
                .unwrap_or_else(|| panic!("{metric:?} must be sensed"));
            assert_eq!(signal.value, expected_value);
            assert_eq!(signal.set_point, 0.0);
            assert!(Deviation::from_signal(signal).is_some());
        }
    });
}

/// `record_variety` is the dispatch twin of `record_outcome`: one call
/// per governed tool invocation, tool name as the observed state. It
/// feeds the ledger's variety trackers — the VarietySensor's data
/// source. Repeats of the same tool count once (variety is distinct
/// tools, not call volume).
#[test]
fn record_variety_feeds_ledger_trackers() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
        let regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));
        regulation_loop
            .record_variety("hkask-mcp-media", "gallery_search")
            .await;
        regulation_loop
            .record_variety("hkask-mcp-media", "gallery_search")
            .await;
        regulation_loop
            .record_variety("hkask-mcp-media", "gallery_add_media")
            .await;
        let ledger_guard = ledger.read().await;
        assert_eq!(
            ledger_guard.variety_for_domain("hkask-mcp-media").await,
            2,
            "distinct tool names are the variety — repeats don't count"
        );
    });
}

struct HealthyResilienceSource;

#[async_trait::async_trait]
impl crate::InferenceResilienceSource for HealthyResilienceSource {
    async fn observe_since(
        &self,
        cursor: u64,
    ) -> Result<crate::InferenceObservation, crate::InferenceObservationError> {
        Ok(crate::InferenceObservation {
            snapshot: crate::InferenceSnapshot {
                observed_at: chrono::Utc::now(),
                in_flight: 0,
                max_concurrency: 96,
                recent_timeout_count: 0,
                circuit_state: crate::InferenceCircuitState::Closed,
            },
            interventions: Vec::new(),
            permanent_failures: Vec::new(),
            gap: None,
            next_cursor: cursor,
        })
    }
}

/// `InferenceModelAvailable` (2026-08-30): an unwired inference health
/// source means the default model never resolved — unusable inference.
/// The signal must stay silent during the boot grace window (slow
/// registry population is not an outage), fire after it, and clear the
/// moment the source is wired.
#[test]
fn sense_reports_unwired_inference_model_after_grace() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
        let mut regulation_loop = CyberneticsLoop::new(Arc::clone(&ledger));

        // Before the grace period: no signal — the deferred task often
        // wires the model a few seconds after the first ticks.
        let signals = regulation_loop.sense().await;
        assert!(
            !signals
                .iter()
                .any(|s| s.metric == SignalMetric::InferenceModelAvailable),
            "grace window must not report a model outage"
        );

        // After 3 ticks with no wired source: model-unavailable.
        regulation_loop
            .tick_count
            .store(3, std::sync::atomic::Ordering::Relaxed);
        let signals = regulation_loop.sense().await;
        let signal = signals
            .iter()
            .find(|s| s.metric == SignalMetric::InferenceModelAvailable)
            .expect("unwired inference must be sensed after grace");
        assert_eq!(signal.value, 0.0);
        assert_eq!(signal.set_point, 1.0);

        // Once the source is wired (model resolved): no signal.
        regulation_loop.set_inference_resilience_source(Arc::new(HealthyResilienceSource));
        let signals = regulation_loop.sense().await;
        assert!(
            !signals
                .iter()
                .any(|s| s.metric == SignalMetric::InferenceModelAvailable
                    && Deviation::from_signal(s).is_some()),
            "wired source means the model resolved — no outage deviation"
        );
    });
}

struct FailOnceCapturingSink {
    fail_next: std::sync::atomic::AtomicBool,
    persisted: Mutex<Vec<(String, serde_json::Value)>>,
}

impl hkask_types::RegulationSink for FailOnceCapturingSink {
    fn persist(
        &self,
        event: &hkask_types::RegulationRecord,
    ) -> Result<(), hkask_types::InfrastructureError> {
        if self
            .fail_next
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(hkask_types::InfrastructureError::Serialization(
                "sink unavailable".to_string(),
            ));
        }
        self.persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push((event.span.path.clone(), event.observation.clone()));
        Ok(())
    }

    fn persist_if_absent(
        &self,
        _source_event_id: &str,
        event: &hkask_types::RegulationRecord,
    ) -> Result<bool, hkask_types::InfrastructureError> {
        self.persist(event)?;
        Ok(true)
    }
}

/// The shared observe_since body: clone the observation, keep only
/// receipts past `cursor`, and advance next_cursor to the newest kept
/// id — the filtering both resilience-source stubs below perform.
fn observe_since_filtered(
    observation: &crate::InferenceObservation,
    cursor: u64,
) -> crate::InferenceObservation {
    let mut observation = observation.clone();
    observation
        .interventions
        .retain(|receipt| receipt.id > cursor);
    observation
        .permanent_failures
        .retain(|receipt| receipt.id > cursor);
    if let Some(gap) = observation.gap {
        let first_lost_id = gap.first_lost_id.max(cursor.saturating_add(1));
        observation.gap =
            (first_lost_id <= gap.last_lost_id).then_some(crate::InferenceObservationGap {
                first_lost_id,
                last_lost_id: gap.last_lost_id,
            });
    }
    observation.next_cursor = observation
        .interventions
        .iter()
        .map(|receipt| receipt.id)
        .chain(
            observation
                .permanent_failures
                .iter()
                .map(|receipt| receipt.id),
        )
        .chain(observation.gap.map(|gap| gap.last_lost_id))
        .max()
        .unwrap_or(cursor);
    observation
}

/// One circuit-state intervention receipt (id 1) and no permanent
/// failures — the observation shape of the transient-circuit tests.
fn circuit_intervention_observation(
    now: chrono::DateTime<chrono::Utc>,
    recent_timeout_count: u64,
    circuit_state: crate::InferenceCircuitState,
    kind: crate::InferenceInterventionKind,
) -> crate::InferenceObservation {
    crate::InferenceObservation {
        snapshot: crate::InferenceSnapshot {
            observed_at: now,
            in_flight: 0,
            max_concurrency: 2,
            recent_timeout_count,
            circuit_state,
        },
        interventions: vec![crate::InferenceInterventionReceipt {
            id: 1,
            kind,
            occurred_at: now,
        }],
        permanent_failures: Vec::new(),
        gap: None,
        next_cursor: 1,
    }
}

/// Route a circuit-breaker escalation with a pre-seeded
/// circuit_breaker_state observation of `signal_value` — the shared
/// setup of the recovery-signal attachment tests.
async fn escalate_with_circuit_observation(signal_value: f64) -> Arc<RecordingEscalationSink> {
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation_loop.set_alert_escalation_sink(Some(escalation.clone()));
    regulation_loop.observations.lock().insert(
        SignalMetric::CircuitBreakerState,
        Signal::new(
            LoopId::Inference,
            SignalMetric::CircuitBreakerState,
            signal_value,
            0.0,
        ),
    );
    let action = RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("circuit_breaker_open"),
        SignalMetric::CircuitBreakerState,
    );
    regulation_loop.route_action_as_alert(&action).await;
    escalation
}

/// An in-memory regulation archive plus the `since` instant one second
/// before now — the algedonic-read-budget tests' shared preamble.
fn in_memory_archive() -> (
    Arc<hkask_storage::RegulationArchive>,
    chrono::DateTime<chrono::Utc>,
) {
    let driver = hkask_storage::database::sqlite::SqliteDriver::in_memory_driver();
    let archive = Arc::new(
        hkask_storage::RegulationArchive::from_driver(driver).expect("regulation archive"),
    );
    let since = chrono::Utc::now() - chrono::Duration::seconds(1);
    (archive, since)
}

struct StubResilienceSource {
    observation: crate::InferenceObservation,
}

#[async_trait::async_trait]
impl crate::InferenceResilienceSource for StubResilienceSource {
    async fn observe_since(
        &self,
        cursor: u64,
    ) -> Result<crate::InferenceObservation, crate::InferenceObservationError> {
        Ok(observe_since_filtered(&self.observation, cursor))
    }
}

/// The circuit-observation test preamble: a fresh loop over the
/// resilience `source` with a recording escalation sink wired — shared
/// by the circuit-open and permanent-failure tests. The trailing
/// tick/sense call stays per test.
fn circuit_loop(
    source: Arc<dyn crate::InferenceResilienceSource>,
) -> (Arc<RecordingEscalationSink>, CyberneticsLoop) {
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_inference_resilience_source(source);
    regulation.set_alert_escalation_sink(Some(
        Arc::clone(&escalation) as Arc<dyn crate::AlertEscalationSink>
    ));
    (escalation, regulation)
}

struct CursorRecordingResilienceSource {
    observation: crate::InferenceObservation,
    cursors: Mutex<Vec<u64>>,
}

#[async_trait::async_trait]
impl crate::InferenceResilienceSource for CursorRecordingResilienceSource {
    async fn observe_since(
        &self,
        cursor: u64,
    ) -> Result<crate::InferenceObservation, crate::InferenceObservationError> {
        self.cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(cursor);
        Ok(observe_since_filtered(&self.observation, cursor))
    }
}

/// expect: "A resilience receipt remains pending until its observation is durably recorded"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the first attempt to persist an observed recovery fails and the second succeeds
/// post: the second observation retries the same cursor and only the third advances past the receipt
#[tokio::test]
async fn failed_inference_receipt_persistence_does_not_advance_cursor() {
    let now = chrono::Utc::now();
    let source = Arc::new(CursorRecordingResilienceSource {
        observation: circuit_intervention_observation(
            now,
            0,
            crate::InferenceCircuitState::Closed,
            crate::InferenceInterventionKind::CircuitClosed,
        ),
        cursors: Mutex::new(Vec::new()),
    });
    let sink = Arc::new(FailOnceCapturingSink {
        fail_next: std::sync::atomic::AtomicBool::new(true),
        persisted: Mutex::new(Vec::new()),
    });
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_inference_resilience_source(Arc::clone(&source) as Arc<_>);

    regulation.sense().await;
    regulation.sense().await;
    regulation.sense().await;

    assert_eq!(
        *source
            .cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner()),
        vec![0, 0, 1]
    );
    assert_eq!(
        sink.persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len(),
        1
    );
}

/// expect: "A failed half-open receipt stays pending until its escalation is durably handled"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: a circuit-reopened receipt is observed while no escalation or archive sink is available
/// post: the next observation retries from the same cursor instead of acknowledging lost evidence
#[tokio::test]
async fn failed_inference_escalation_does_not_advance_cursor() {
    let now = chrono::Utc::now();
    let source = Arc::new(CursorRecordingResilienceSource {
        observation: circuit_intervention_observation(
            now,
            1,
            crate::InferenceCircuitState::Open,
            crate::InferenceInterventionKind::CircuitReopened,
        ),
        cursors: Mutex::new(Vec::new()),
    });
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_inference_resilience_source(Arc::clone(&source) as Arc<_>);

    regulation.sense().await;
    regulation.sense().await;

    assert_eq!(
        *source
            .cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner()),
        vec![0, 0]
    );
}

/// expect: "A recovered inference circuit is recorded as observed recovery, not causal proof"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the resilience source reports a later circuit-closed receipt
/// post: regulation persists the receipt with causal attribution unverified
#[tokio::test]
async fn circuit_close_receipt_records_observed_recovery() {
    let sink = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let now = chrono::Utc::now();
    let source = Arc::new(StubResilienceSource {
        observation: circuit_intervention_observation(
            now,
            0,
            crate::InferenceCircuitState::Closed,
            crate::InferenceInterventionKind::CircuitClosed,
        ),
    });
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_inference_resilience_source(source);

    regulation.sense().await;

    let spans = sink.0.lock().unwrap_or_else(|error| error.into_inner());
    let recovery = spans
        .iter()
        .find(|(path, _)| path == "reg.inference.observed_recovery")
        .map(|(_, observation)| observation);
    assert_eq!(
        recovery.and_then(|value| value["causal_attribution"].as_str()),
        Some("unverified"),
        "persisted spans: {spans:?}"
    );
}

/// expect: "An open circuit is a degraded state from its first observation"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the resilience boundary reports its first circuit-open transition
/// post: regulation senses CircuitBreakerState 1.0 and escalates the degraded state
#[tokio::test]
async fn initial_inference_circuit_open_is_sensed_as_degraded() {
    let now = chrono::Utc::now();
    let source = Arc::new(StubResilienceSource {
        observation: circuit_intervention_observation(
            now,
            3,
            crate::InferenceCircuitState::Open,
            crate::InferenceInterventionKind::CircuitOpened,
        ),
    });
    let (escalation, regulation) = circuit_loop(source);

    let signals = regulation.sense().await;
    let signal = signals
        .iter()
        .find(|s| s.metric == SignalMetric::CircuitBreakerState)
        .expect("circuit-breaker signal");
    assert_eq!(
        signal.value, 1.0,
        "an open circuit is a degraded state from the first observation"
    );

    regulation.tick().await;

    assert!(
        !escalation
            .persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .is_empty(),
        "the degraded circuit state must reach the operator"
    );
}

/// expect: "A failed half-open recovery probe escalates once with its real condition"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the local resilience boundary reports that the circuit reopened
/// post: central regulation routes a native circuit-breaker escalation
#[tokio::test]
async fn reopened_inference_circuit_routes_native_escalation() {
    let now = chrono::Utc::now();
    let source = Arc::new(StubResilienceSource {
        observation: circuit_intervention_observation(
            now,
            3,
            crate::InferenceCircuitState::Open,
            crate::InferenceInterventionKind::CircuitReopened,
        ),
    });
    let escalation = Arc::new(ConfirmingEscalationSink::new());
    let event_sink = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(Arc::clone(&event_sink) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_inference_resilience_source(source);
    regulation.set_alert_escalation_sink(Some(
        Arc::clone(&escalation) as Arc<dyn crate::AlertEscalationSink>
    ));

    regulation.tick().await;

    let persisted = escalation
        .persisted
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    assert_eq!(
        persisted.len(),
        1,
        "a same-cycle duplicate reaches the card sink once; repeats wait for the repeat cadence"
    );
    assert_eq!(
        persisted.first().map(String::as_str),
        Some("circuit_breaker_open — regulatory escalation")
    );
    drop(persisted);
    let spans = event_sink
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    let loop_quality = spans
        .iter()
        .find(|(path, _)| path == "reg.outcome.loop_quality")
        .map(|(_, observation)| observation);
    assert_eq!(
        loop_quality.and_then(|observation| observation["advisories_computed"].as_u64()),
        Some(1),
        "the deduplicated policy disposition must remain visible in loop-quality telemetry"
    );
}

/// expect: "An open circuit keeps the recovery signal active until the snapshot closes" [P9]
/// pre: a reopened receipt is observed, then the cursor advances while the snapshot stays Open
/// post: the circuit-breaker signal stays 1.0 with no new receipts and drops only on Closed
#[tokio::test]
async fn open_circuit_snapshot_holds_recovery_signal_without_new_receipts() {
    struct MutableResilienceSource {
        observation: Mutex<crate::InferenceObservation>,
    }

    #[async_trait::async_trait]
    impl crate::InferenceResilienceSource for MutableResilienceSource {
        async fn observe_since(
            &self,
            cursor: u64,
        ) -> Result<crate::InferenceObservation, crate::InferenceObservationError> {
            let observation = self
                .observation
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .clone();
            Ok(observe_since_filtered(&observation, cursor))
        }
    }

    let now = chrono::Utc::now();
    let source = Arc::new(MutableResilienceSource {
        observation: Mutex::new(circuit_intervention_observation(
            now,
            1,
            crate::InferenceCircuitState::Closed,
            crate::InferenceInterventionKind::CircuitReopened,
        )),
    });
    let event_sink = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(Arc::clone(&event_sink) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_inference_resilience_source(Arc::clone(&source) as Arc<_>);

    // Receipt path: a reopened receipt is a recovery failure even though the
    // snapshot is already Closed.
    let signals = regulation.sense().await;
    let trigger = signals
        .iter()
        .find(|s| s.metric == SignalMetric::CircuitBreakerState)
        .expect("circuit-breaker signal")
        .clone();
    assert_eq!(
        trigger.value, 1.0,
        "the reopened receipt must latch the signal"
    );

    // No new receipts, but the snapshot is Open: the signal must stay 1.0.
    *source
        .observation
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = crate::InferenceObservation {
        snapshot: crate::InferenceSnapshot {
            observed_at: now,
            in_flight: 0,
            max_concurrency: 2,
            recent_timeout_count: 1,
            circuit_state: crate::InferenceCircuitState::Open,
        },
        interventions: Vec::new(),
        permanent_failures: Vec::new(),
        gap: None,
        next_cursor: 1,
    };
    let signals = regulation.sense().await;
    let signal = signals
        .iter()
        .find(|s| s.metric == SignalMetric::CircuitBreakerState)
        .expect("circuit-breaker signal");
    assert_eq!(
        signal.value, 1.0,
        "an open circuit with no new receipt must not read as recovered"
    );
    assert!(
        !trigger.recovered_by(signal),
        "reconcile must not treat the open circuit as recovered"
    );

    // The snapshot closes with no receipt: the signal drops and recovery is real.
    *source
        .observation
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = crate::InferenceObservation {
        snapshot: crate::InferenceSnapshot {
            observed_at: now,
            in_flight: 0,
            max_concurrency: 2,
            recent_timeout_count: 0,
            circuit_state: crate::InferenceCircuitState::Closed,
        },
        interventions: Vec::new(),
        permanent_failures: Vec::new(),
        gap: None,
        next_cursor: 1,
    };
    let signals = regulation.sense().await;
    let signal = signals
        .iter()
        .find(|s| s.metric == SignalMetric::CircuitBreakerState)
        .expect("circuit-breaker signal");
    assert_eq!(signal.value, 0.0, "a closed circuit reads as recovered");
    assert!(trigger.recovered_by(signal));
}

/// expect: "An escalation whose stored trigger can never be recovered-by is manual-review-only, not a permanently unmeasurable row"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the reopened-circuit escalation routes while the latest
///      circuit_breaker_state observation is the previous pass's healthy
///      snapshot (value == set-point)
/// post: the persisted escalation carries a null recovery signal — the
///       reconcile pass neither warns per tick nor treats the row as
///       recoverable-at-threshold
#[tokio::test]
async fn reopened_circuit_escalation_drops_unmeasurable_recovery_signal() {
    // The stale prior-pass observation the mid-sense routing looks up:
    // healthy (value == set-point), so unmeasurable as a trigger.
    let escalation = escalate_with_circuit_observation(0.0).await;

    let contexts = escalation.contexts.lock().expect("contexts");
    assert_eq!(contexts.len(), 1, "the escalation persists once");
    let context: serde_json::Value =
        serde_json::from_str(&contexts[0]).expect("error_context is JSON");
    assert!(
        context
            .get("recovery_signal")
            .is_some_and(serde_json::Value::is_null),
        "an unmeasurable observation must not anchor recovery: {context}"
    );
}

/// expect: "A measurable deviation observed for the alerted metric anchors recovery at the original threshold"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the latest circuit_breaker_state observation is a real deviation
///      (circuit open: value above set-point)
/// post: the persisted escalation carries that trigger so the reconcile
///       pass can auto-resolve it when the circuit closes
#[tokio::test]
async fn escalation_attaches_measurable_recovery_signal() {
    let escalation = escalate_with_circuit_observation(1.0).await;

    let contexts = escalation.contexts.lock().expect("contexts");
    assert_eq!(contexts.len(), 1, "the escalation persists once");
    let context: serde_json::Value =
        serde_json::from_str(&contexts[0]).expect("error_context is JSON");
    let trigger = context
        .get("recovery_signal")
        .and_then(serde_json::Value::as_object)
        .expect("measurable trigger is attached");
    assert_eq!(trigger["metric"], "circuit_breaker_state");
    assert_eq!(trigger["value"], 1.0);
    assert_eq!(trigger["set_point"], 0.0);
}

/// expect: "Permanent inference failures escalate for operator correction without opening a transient circuit"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the resilience source reports an authorization failure while the circuit is closed
/// post: one native escalation carries the failure class and no unwired-action wording
#[tokio::test]
async fn permanent_inference_failure_routes_native_escalation() {
    let now = chrono::Utc::now();
    let source = Arc::new(StubResilienceSource {
        observation: crate::InferenceObservation {
            snapshot: crate::InferenceSnapshot {
                observed_at: now,
                in_flight: 0,
                max_concurrency: 2,
                recent_timeout_count: 0,
                circuit_state: crate::InferenceCircuitState::Closed,
            },
            interventions: Vec::new(),
            permanent_failures: vec![crate::InferencePermanentFailureReceipt {
                id: 1,
                kind: crate::InferencePermanentFailureKind::Authorization,
                detail: "provider rejected credential".to_string(),
                occurred_at: now,
            }],
            gap: None,
            next_cursor: 1,
        },
    });
    let (escalation, regulation) = circuit_loop(source);

    regulation.sense().await;

    let persisted = escalation
        .persisted
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    assert_eq!(persisted.len(), 1);
    assert_eq!(
        persisted.first().map(String::as_str),
        Some(
            "inference_permanent_failure:Authorization — provider rejected credential — regulatory escalation"
        )
    );
}

/// expect: "A bounded inference observation gap escalates once and advances the cursor"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the source lost event ids 1..=11 and retained permanent failure id 12
/// post: the gap and retained failure are routed, the cursor advances to 12,
/// and the next sense pass does not replay the same gap
#[tokio::test]
async fn inference_observation_gap_escalates_and_advances_cursor() {
    let now = chrono::Utc::now();
    let source = Arc::new(CursorRecordingResilienceSource {
        observation: crate::InferenceObservation {
            snapshot: crate::InferenceSnapshot {
                observed_at: now,
                in_flight: 0,
                max_concurrency: 2,
                recent_timeout_count: 0,
                circuit_state: crate::InferenceCircuitState::Closed,
            },
            interventions: Vec::new(),
            permanent_failures: vec![crate::InferencePermanentFailureReceipt {
                id: 12,
                kind: crate::InferencePermanentFailureKind::Authorization,
                detail: "provider rejected credential".to_string(),
                occurred_at: now,
            }],
            gap: Some(crate::InferenceObservationGap {
                first_lost_id: 1,
                last_lost_id: 11,
            }),
            next_cursor: 12,
        },
        cursors: Mutex::new(Vec::new()),
    });
    let escalation = Arc::new(ConfirmingEscalationSink::new());
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_inference_resilience_source(source.clone());
    regulation.set_alert_escalation_sink(Some(
        Arc::clone(&escalation) as Arc<dyn crate::AlertEscalationSink>
    ));

    let signals = regulation.sense().await;
    let circuit_signal = signals
        .iter()
        .find(|signal| signal.metric == SignalMetric::CircuitBreakerState)
        .expect("circuit-breaker signal");
    assert_eq!(
        circuit_signal.value, 0.0,
        "an observation gap is not evidence that a closed circuit opened"
    );

    let persisted = escalation
        .persisted
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    assert_eq!(
        persisted
            .iter()
            .filter(|message| message.contains("inference_observation_gap"))
            .count(),
        1
    );
    assert!(
        persisted.iter().any(|message| message.contains("1..=11")),
        "the escalation names the lost interval: {persisted:?}"
    );
    assert!(
        !persisted
            .iter()
            .any(|message| message.contains("circuit_breaker_open")),
        "a closed circuit must not synthesize a circuit-open alert: {persisted:?}"
    );
    assert_eq!(
        source
            .cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_slice(),
        &[0]
    );

    regulation.sense().await;

    assert_eq!(
        source
            .cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_slice(),
        &[0, 12],
        "the retained failure follows the acknowledged gap"
    );
    assert_eq!(
        escalation
            .persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .filter(|message| message.contains("inference_observation_gap"))
            .count(),
        1,
        "the same gap must not be replayed after acknowledgement"
    );
}

/// expect: "An unretained inference observation gap does not advance the cursor"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: no delivery channel retains the gap escalation
/// post: both sense passes retry from the same cursor instead of skipping the loss
#[tokio::test]
async fn unretained_inference_gap_does_not_advance_cursor() {
    let now = chrono::Utc::now();
    let source = Arc::new(CursorRecordingResilienceSource {
        observation: crate::InferenceObservation {
            snapshot: crate::InferenceSnapshot {
                observed_at: now,
                in_flight: 0,
                max_concurrency: 2,
                recent_timeout_count: 0,
                circuit_state: crate::InferenceCircuitState::Closed,
            },
            interventions: Vec::new(),
            permanent_failures: Vec::new(),
            gap: Some(crate::InferenceObservationGap {
                first_lost_id: 1,
                last_lost_id: 11,
            }),
            next_cursor: 11,
        },
        cursors: Mutex::new(Vec::new()),
    });
    let escalation = Arc::new(RecordingEscalationSink::new());
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_inference_resilience_source(source.clone());
    regulation.set_alert_escalation_sink(Some(
        Arc::clone(&escalation) as Arc<dyn crate::AlertEscalationSink>
    ));

    regulation.sense().await;
    regulation.sense().await;

    assert_eq!(
        source
            .cursors
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_slice(),
        &[0, 0],
        "the same gap is retried until delivery is retained"
    );
}

/// expect: "An unmarked inference receipt sequence hole still stops the cursor"
/// [P9] Motivating: Homeostatic Self-Regulation
/// pre: the source returns permanent-failure ids 1 and 3 with no gap marker
/// post: id 1 is handled, the cursor stops at 1, and id 3 is not escalated
#[tokio::test]
async fn unmarked_inference_sequence_hole_does_not_advance_cursor() {
    let now = chrono::Utc::now();
    let source = Arc::new(CursorRecordingResilienceSource {
        observation: crate::InferenceObservation {
            snapshot: crate::InferenceSnapshot {
                observed_at: now,
                in_flight: 0,
                max_concurrency: 2,
                recent_timeout_count: 0,
                circuit_state: crate::InferenceCircuitState::Closed,
            },
            interventions: Vec::new(),
            permanent_failures: vec![
                crate::InferencePermanentFailureReceipt {
                    id: 1,
                    kind: crate::InferencePermanentFailureKind::Authorization,
                    detail: "first failure".to_string(),
                    occurred_at: now,
                },
                crate::InferencePermanentFailureReceipt {
                    id: 3,
                    kind: crate::InferencePermanentFailureKind::Authorization,
                    detail: "third failure".to_string(),
                    occurred_at: now,
                },
            ],
            gap: None,
            next_cursor: 3,
        },
        cursors: Mutex::new(Vec::new()),
    });
    let escalation = Arc::new(ConfirmingEscalationSink::new());
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    regulation.set_inference_resilience_source(source.clone());
    regulation.set_alert_escalation_sink(Some(
        Arc::clone(&escalation) as Arc<dyn crate::AlertEscalationSink>
    ));

    regulation.sense().await;

    assert_eq!(
        regulation
            .inference_intervention_cursor
            .load(std::sync::atomic::Ordering::Relaxed),
        1
    );
    let persisted = escalation
        .persisted
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    assert!(
        persisted
            .iter()
            .any(|message| message.contains("first failure")),
        "the contiguous event is handled: {persisted:?}"
    );
    assert!(
        !persisted
            .iter()
            .any(|message| message.contains("third failure")),
        "the non-contiguous event must not be skipped: {persisted:?}"
    );
}

/// The loop-quality telemetry row names the deviating metric(s), not
/// just counts them — a count-only row left the operator unable to see
/// WHICH signal deviated (observed live through 2026-11-02: the
/// weeks-long `deviations: 1, advisories_computed: 0` signature required
/// board-card archaeology to identify the signal). The array is always
/// present; empty is the explicit zero-deviation reading (the four-way
/// absence discipline).
#[test]
fn loop_quality_telemetry_names_deviating_metrics() {
    let (runtime, ledger, sink) = capturing_runtime();
    runtime.block_on(async {
        {
            let ledger_guard = ledger.read().await;
            for _ in 0..5 {
                ledger_guard
                    .record_outcome("telemetry_test", false, Some("internal"))
                    .await;
            }
        }
        let regulation_loop = CyberneticsLoop::new(ledger)
            .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);
        regulation_loop.tick().await;

        let spans = sink.0.lock().unwrap_or_else(|e| e.into_inner());
        let (path, observation) = spans
            .iter()
            .find(|(path, _)| path == "reg.outcome.loop_quality")
            .expect("the first-appearance deviation tick emits");
        assert_eq!(path, "reg.outcome.loop_quality");
        let metrics = observation["deviating_metrics"]
            .as_array()
            .expect("deviating_metrics array");
        assert!(
            metrics.iter().any(|m| m["metric"] == "tool_reliability"),
            "the row names the deviating metric, not just its count: {metrics:?}"
        );
        assert!(
            observation["deviations"].as_u64().unwrap_or_default() >= 1,
            "path {path}"
        );
    });
}

/// Zero deviations is an explicit empty `deviating_metrics` array — never
/// an absent field (absence would read as instrument failure, the
/// `unwrap_or(0)` trap).
#[test]
fn loop_quality_telemetry_names_no_deviations_explicitly() {
    let (runtime, ledger, sink) = capturing_runtime();
    runtime.block_on(async {
        let regulation_loop = CyberneticsLoop::new(ledger)
            .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);
        regulation_loop.tick().await;

        let spans = sink.0.lock().unwrap_or_else(|e| e.into_inner());
        let (_, observation) = spans
            .iter()
            .find(|(path, _)| path == "reg.outcome.loop_quality")
            .expect("the tick-1 idle heartbeat emits");
        assert_eq!(
            observation["deviating_metrics"],
            serde_json::json!([]),
            "zero deviations is an explicit empty array, not an absent field"
        );
    });
}

/// The heartbeat/telemetry test preamble: a fresh tokio runtime, a
/// default ledger, and a capturing event sink — the pieces the tick-loop
/// tests block on. The loop construction stays per test: the resilience
/// wiring differs and is load-bearing (its absence is the signal test's
/// deviation source).
fn capturing_runtime() -> (
    tokio::runtime::Runtime,
    Arc<RwLock<RegulationLedger>>,
    Arc<CapturingSink>,
) {
    (
        tokio::runtime::Runtime::new().expect("tokio runtime"),
        Arc::new(RwLock::new(RegulationLedger::default())),
        Arc::new(CapturingSink(Mutex::new(Vec::new()))),
    )
}

/// Idle cycles emit exactly one heartbeat span per hour (tick 1, then
/// every 360 ticks) carrying the all-zero payload plus `heartbeat: true`,
/// `tick_count`, and the alert log's fill state. Without it, a converged
/// loop and a dead ticker are indistinguishable — both produce archive
/// silence.
#[test]
fn idle_loop_emits_hourly_heartbeat_span() {
    let (runtime, ledger, sink) = capturing_runtime();
    runtime.block_on(async {
        let mut regulation_loop = CyberneticsLoop::new(ledger)
            .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);
        regulation_loop.set_inference_resilience_source(Arc::new(HealthyResilienceSource));

        // 361 ticks: heartbeat at tick 1, silence through tick 359,
        // heartbeat at tick 360, tick 361 silent again.
        for _ in 0..361 {
            regulation_loop.tick().await;
        }

        let spans = sink.0.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            spans.len(),
            2,
            "361 idle ticks must emit exactly 2 spans (tick 1 + tick 360)"
        );
        for (index, (path, observation)) in spans.iter().enumerate() {
            assert_eq!(path, "reg.outcome.loop_quality");
            assert_eq!(
                observation.get("heartbeat"),
                Some(&serde_json::json!(true)),
                "idle span {index} must be a heartbeat"
            );
            assert_eq!(
                observation
                    .get("advisories_computed")
                    .and_then(|v| v.as_u64()),
                Some(0)
            );
            assert!(observation.get("advice_review_progress_score").is_none());
            // The heartbeat carries the alert log's fill state so the
            // cap trend is visible from any session, not just Curator
            // sessions with the curator_status agent tool.
            assert_eq!(
                observation.get("alert_log_count").and_then(|v| v.as_u64()),
                Some(0),
                "idle span {index} reports an empty alert log"
            );
            assert!(
                observation
                    .get("alert_log_cap")
                    .and_then(|v| v.as_u64())
                    .is_some_and(|cap| cap >= 1),
                "idle span {index} carries the configured cap"
            );
            assert_eq!(
                observation.get("alert_log_approaching_cap"),
                Some(&serde_json::json!(false)),
                "an empty log is not approaching its cap"
            );
        }
        assert_eq!(
            spans[0].1.get("tick_count").and_then(|v| v.as_u64()),
            Some(1),
            "first heartbeat is the boot announcement"
        );
        assert_eq!(
            spans[1].1.get("tick_count").and_then(|v| v.as_u64()),
            Some(360),
            "second heartbeat lands on the hourly boundary"
        );
    });
}

/// Signal-bearing cycles emit the normal telemetry span WITHOUT the
/// heartbeat discriminator — the flag must never leak into real signal
/// events, or triage would read a live deviation as an idle heartbeat.
/// Ticks 1-3 sit inside the model-wiring grace window (idle; tick 1 is
/// the boot heartbeat); ticks 4-5 sense the unwired-model deviation.
#[test]
fn signal_ticks_emit_telemetry_without_heartbeat_flag() {
    let (runtime, ledger, sink) = capturing_runtime();
    runtime.block_on(async {
        // No inference health source: after the 3-tick grace the loop
        // senses the model-unavailable deviation on every tick.
        let regulation_loop = CyberneticsLoop::new(ledger)
            .with_event_sink(Arc::clone(&sink) as Arc<dyn hkask_types::RegulationSink>);

        for _ in 0..5 {
            regulation_loop.tick().await;
        }

        let spans = sink.0.lock().unwrap_or_else(|e| e.into_inner());
        let heartbeats: Vec<&serde_json::Value> = spans
            .iter()
            .filter(|(path, observation)| {
                path == "reg.outcome.loop_quality" && observation.get("heartbeat").is_some()
            })
            .map(|(_, observation)| observation)
            .collect();
        let signal_telemetry: Vec<&serde_json::Value> = spans
            .iter()
            .filter(|(path, observation)| {
                path == "reg.outcome.loop_quality" && observation.get("heartbeat").is_none()
            })
            .map(|(_, observation)| observation)
            .collect();
        assert_eq!(
            heartbeats.len(),
            1,
            "tick 1 is the boot heartbeat; ticks 2-3 are silent (grace, idle)"
        );
        assert_eq!(
            heartbeats[0].get("tick_count").and_then(|v| v.as_u64()),
            Some(1)
        );
        assert!(
            !signal_telemetry.is_empty(),
            "post-grace ticks must emit signal telemetry"
        );
        assert_eq!(
            signal_telemetry[0]
                .get("deviations")
                .and_then(|v| v.as_u64()),
            Some(1),
            "tick 4 (first post-grace tick) senses exactly the model deviation"
        );
        assert!(
            signal_telemetry.iter().all(|observation| {
                observation
                    .get("deviations")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0)
                    >= 1
            }),
            "signal telemetry carries deviations, never the heartbeat flag"
        );
    });
}

/// expect: "Alert reconciliation receives fresh observations but produces no advice-review event" [P9]
#[tokio::test]
async fn alert_reconciliation_does_not_publish_advice_review() {
    struct ReconciliationSink(std::sync::atomic::AtomicUsize);
    #[async_trait::async_trait]
    impl crate::AlertEscalationSink for ReconciliationSink {
        async fn reconcile(
            &self,
            _observations: &[Signal],
            _pending: &[crate::OutcomeProbe],
        ) -> Result<crate::Reconciliation, crate::AlertPersistError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::Reconciliation::default())
        }

        async fn try_persist_alert(
            &self,
            _output: &str,
            _confidence: f64,
            _error_context: &str,
        ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
            Ok(crate::AlertDeliveryOutcome::Confirmed(None))
        }
    }

    let ledger = Arc::new(RwLock::new(RegulationLedger::default()));
    let event_sink = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let advice_sink = Arc::new(ReconciliationSink(std::sync::atomic::AtomicUsize::new(0)));
    let mut regulation_loop = CyberneticsLoop::new(ledger)
        .with_event_sink(event_sink.clone() as Arc<dyn hkask_types::RegulationSink>);
    regulation_loop.set_alert_escalation_sink(Some(advice_sink.clone()));

    for _ in 0..5 {
        regulation_loop.tick().await;
    }
    let before = event_sink
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .filter(|(path, _)| path == "reg.outcome.loop_quality")
        .count();
    regulation_loop.tick().await;
    let spans = event_sink
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    assert_eq!(advice_sink.0.load(std::sync::atomic::Ordering::SeqCst), 6);
    assert_eq!(spans.len(), before);
    assert!(spans.iter().all(|(path, observation)| {
        path != "reg.outcome.advice_review_observed"
            && observation.get("interventions_confirmed").is_none()
    }));
}

/// expect: "Telemetry coalescing suppresses only exact steady state; changes and clearing emit immediately" [P9]
#[test]
fn loop_telemetry_coalescer_preserves_transitions_and_reports_suppression() {
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::ToolReliability, 0.2, 0.8);
    let first = Deviation::from_signal(&signal).expect("deviation");
    let first_decision =
        regulation_loop.loop_telemetry_decision(std::slice::from_ref(&first), &[], 4);
    assert!(first_decision.emit);
    assert!(!first_decision.steady_state_heartbeat);

    let duplicate = regulation_loop.loop_telemetry_decision(std::slice::from_ref(&first), &[], 5);
    assert!(!duplicate.emit);

    let mut changed_signal = signal;
    changed_signal.value = 0.3;
    let changed = Deviation::from_signal(&changed_signal).expect("changed deviation");
    let changed_decision =
        regulation_loop.loop_telemetry_decision(std::slice::from_ref(&changed), &[], 6);
    assert!(changed_decision.emit);
    assert_eq!(changed_decision.suppressed_cycles, 1);

    let cleared = regulation_loop.loop_telemetry_decision(&[], &[], 8);
    assert!(cleared.emit);
    assert!(cleared.condition_cleared);
    assert!(!regulation_loop.loop_telemetry_decision(&[], &[], 9).emit);

    assert!(
        regulation_loop
            .loop_telemetry_decision(std::slice::from_ref(&first), &[], 10)
            .emit
    );
    let steady = regulation_loop.loop_telemetry_decision(&[first], &[], 360);
    assert!(steady.emit);
    assert!(steady.steady_state_heartbeat);
    assert_eq!(steady.suppressed_cycles, 1);
}

/// expect: "A persistent condition warns once on the log surface, not per tick" [P9 §9.4]
/// The warn arms' log surface follows the telemetry coalescer's transition
/// discipline: entry warns, an unchanged reading is coalesced, a changed
/// reading re-warns, and leaving deviation re-arms the latch. Observed
/// motive (2026-10-31): the native-first warn repeated byte-identically on
/// every 10-second tick for six minutes while its 11-sample window sat
/// frozen between turns — the escalation path dedups onto the open board
/// card, but the log line had no latch.
#[test]
fn condition_warn_latch_classifies_transitions() {
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
    let signal = Signal::new(LoopId::Cybernetics, SignalMetric::NativeFirstRate, 0.7, 0.5);
    assert!(
        regulation_loop.condition_warn_transition(&signal),
        "a condition's first occurrence warns"
    );
    assert!(
        !regulation_loop.condition_warn_transition(&signal),
        "an unchanged persistent condition is coalesced"
    );
    let mut changed = signal.clone();
    changed.value = 0.8;
    assert!(
        regulation_loop.condition_warn_transition(&changed),
        "a changed reading re-warns immediately"
    );
    // Clearing re-arms: the announcement drops the latch, so a recurrence
    // warns again rather than being silenced forever.
    regulation_loop.report_cleared_conditions(&[]);
    assert!(
        regulation_loop.condition_warn_transition(&signal),
        "a recurrence after clearing warns again"
    );
    assert!(
        !regulation_loop.condition_warn_transition(&signal),
        "and its persistence is coalesced again"
    );
}

/// Both condition-warn arms (tool reliability, native-first deviation)
/// route their warns through the §9.4 latch: the first action
/// build consumes the transition, so the identical next cycle coalesces
/// instead of re-warning. Driven through `build_regulation_action` so the
/// pin covers the arm wiring itself, not just the helper.
#[test]
fn warn_arms_route_through_the_condition_latch() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())));
        let policy = RegulationPolicy::default();
        for (metric, value, set_point) in [(SignalMetric::ToolReliability, 0.2, 0.8)] {
            let signal = Signal::new(LoopId::Cybernetics, metric, value, set_point);
            let deviation = Deviation::from_signal(&signal)
                .unwrap_or_else(|| panic!("{metric:?} must deviate from its set point"));
            for proposed in policy.decide(&deviation) {
                regulation_loop
                    .build_regulation_action(&deviation, proposed)
                    .await
                    .unwrap_or_else(|| panic!("{metric:?} warn arm still builds its action"));
            }
            assert!(
                !regulation_loop.condition_warn_transition(&signal),
                "{metric:?}: the first action build consumed the transition, so the identical next cycle coalesces"
            );
        }
    });
}

fn fallback_alert_action() -> RegulatoryAction {
    RegulatoryAction::with_metric(
        LoopId::Curation,
        ActionType::Escalate,
        RegulatoryActionParams::reason("persistent_fallback_condition"),
        SignalMetric::InferenceModelAvailable,
    )
}

/// A board that fails the transition attempt, confirms a new card on the
/// bounded retry, and then reports repeat comments. Records the
/// error_context of every call so the recurrence count is observable.
struct CadenceBoard {
    contexts: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl crate::AlertEscalationSink for CadenceBoard {
    async fn try_persist_alert(
        &self,
        _output: &str,
        _confidence: f64,
        error_context: &str,
    ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
        let mut contexts = self
            .contexts
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        contexts.push(error_context.to_string());
        match contexts.len() {
            1 => Err(crate::AlertPersistError::BoardWrite(
                "board warming".to_string(),
            )),
            2 => Ok(crate::AlertDeliveryOutcome::Confirmed(Some(
                "card-1".to_string(),
            ))),
            _ => Ok(crate::AlertDeliveryOutcome::Confirmed(None)),
        }
    }
}

/// expect: "A persistent condition emits live once per transition; recurrence
/// counts on the ledger, board retry is bounded, and any board confirmation
/// clears pending" [P9]
#[tokio::test]
async fn persistent_condition_emits_once_and_retries_board_on_bounded_cadence() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let (alerts_tx, mut alerts_rx) = tokio::sync::mpsc::unbounded_channel();
    let board = Arc::new(CadenceBoard {
        contexts: Mutex::new(Vec::new()),
    });
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_alerts_channel(alerts_tx)
        .with_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
    regulation.set_alert_escalation_sink(Some(board.clone()));
    let action = fallback_alert_action();

    for _ in 0..11 {
        regulation.act(std::slice::from_ref(&action)).await;
    }

    let mut live = Vec::new();
    while let Ok(alert) = alerts_rx.try_recv() {
        live.push(alert);
    }
    assert_eq!(live.len(), 1, "live emission is once per transition");
    assert_eq!(live[0].occurrence_count, 1);

    let contexts = board
        .contexts
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    assert_eq!(
        contexts.len(),
        3,
        "transition attempt, bounded-cadence retry, then repeat-comment coalescing"
    );
    assert!(
        contexts[1].contains("\"occurrence_count\":6"),
        "the cadence retry carries the recurrence count: {}",
        contexts[1]
    );
    assert!(
        contexts[2].contains("\"occurrence_count\":11"),
        "a confirmed condition keeps coalescing repeats on the repeat cadence: {}",
        contexts[2]
    );
    drop(contexts);

    let archived = archive
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .filter(|(path, _)| path == "reg.variety.algedonic_alert")
        .count();
    assert_eq!(archived, 1, "archive retention is once per condition");

    let status = regulation
        .pending_alerts
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .status("persistent_fallback_condition")
        .expect("the condition stays tracked while active");
    assert_eq!(status.occurrence_count, 11);
    assert!(status.live_emitted);
    assert!(status.board_confirmed);
    assert!(!status.board_pending, "confirmation clears pending");
}

/// expect: "A receipt escalation that cannot be acknowledged is one live
/// transition, not a per-tick replay" [P9]
#[tokio::test]
async fn unacknowledged_receipt_escalation_does_not_replay_live_each_tick() {
    let now = chrono::Utc::now();
    let source = Arc::new(StubResilienceSource {
        observation: circuit_intervention_observation(
            now,
            1,
            crate::InferenceCircuitState::Closed,
            crate::InferenceInterventionKind::CircuitReopened,
        ),
    });
    let (alerts_tx, mut alerts_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_alerts_channel(alerts_tx);
    regulation.set_inference_resilience_source(source);

    regulation.tick().await;
    regulation.tick().await;

    let mut live = 0;
    while alerts_rx.try_recv().is_ok() {
        live += 1;
    }
    assert_eq!(
        live, 1,
        "the receipt condition is one transition across ticks"
    );
    assert_eq!(
        regulation
            .inference_intervention_cursor
            .load(std::sync::atomic::Ordering::Relaxed),
        0,
        "no board/archive retention means the receipt stays unacknowledged"
    );
    let status = regulation
        .pending_alerts
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .status("circuit_breaker_open")
        .expect("the unacknowledged receipt condition stays tracked");
    assert_eq!(status.occurrence_count, 2);
}

/// expect: "A recurrence after the condition clears is a new live transition" [P9]
#[tokio::test]
async fn recurrence_after_clear_is_a_new_live_transition() {
    let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let (alerts_tx, mut alerts_rx) = tokio::sync::mpsc::unbounded_channel();
    let regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_alerts_channel(alerts_tx)
        .with_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
    let action = fallback_alert_action();

    regulation.act(std::slice::from_ref(&action)).await;
    regulation.act(std::slice::from_ref(&action)).await;
    regulation.act(&[]).await;
    regulation.act(std::slice::from_ref(&action)).await;

    let mut live = Vec::new();
    while let Ok(alert) = alerts_rx.try_recv() {
        live.push(alert);
    }
    assert_eq!(
        live.len(),
        2,
        "first occurrence and post-clear recurrence emit"
    );
    assert_eq!(live[0].occurrence_count, 1);
    assert_eq!(
        live[1].occurrence_count, 1,
        "a recurrence after clearing restarts the count"
    );

    let archived = archive
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .filter(|(path, _)| path == "reg.variety.algedonic_alert")
        .count();
    assert_eq!(
        archived, 2,
        "first occurrence and post-clear recurrence persist"
    );
}

/// expect: "Fallback dedup clears with the condition so a later recurrence emits again" [P9]
#[tokio::test]
async fn fallback_alert_condition_clearing_allows_recurrence() {
    let sink = Arc::new(CapturingSink(Mutex::new(Vec::new())));
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(sink.clone() as Arc<dyn hkask_types::RegulationSink>);
    let action = fallback_alert_action();

    regulation_loop.act(std::slice::from_ref(&action)).await;
    regulation_loop.act(std::slice::from_ref(&action)).await;
    regulation_loop.act(&[]).await;
    regulation_loop.act(std::slice::from_ref(&action)).await;

    let alerts = sink
        .0
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .filter(|(path, _)| path == "reg.variety.algedonic_alert")
        .count();
    assert_eq!(alerts, 2, "first occurrence and post-clear recurrence emit");
}

/// expect: "Failed fallback persistence does not arm dedup and retries the same condition" [P9]
#[tokio::test]
async fn fallback_alert_persistence_failure_remains_retryable() {
    let sink = Arc::new(FailOnceCapturingSink {
        fail_next: std::sync::atomic::AtomicBool::new(true),
        persisted: Mutex::new(Vec::new()),
    });
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(sink.clone() as Arc<dyn hkask_types::RegulationSink>);
    let action = fallback_alert_action();

    assert!(!regulation_loop.route_action_as_alert(&action).await);
    assert!(regulation_loop.route_action_as_alert(&action).await);
    assert!(regulation_loop.route_action_as_alert(&action).await);
    assert_eq!(
        sink.persisted
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .len(),
        1,
        "one successful retention arms dedup; the failed attempt does not"
    );
}

/// expect: "Board-unavailable fallback preserves one alert per persistent condition instead of displacing earlier informative events" [P9]
#[tokio::test(start_paused = true)]
async fn persistent_fallback_alerts_do_not_displace_prior_informative_events() {
    let (archive, since) = in_memory_archive();
    let informative = hkask_types::RegulationRecord::new(
        WebID::from_persona(b"regulation"),
        hkask_types::event::Span::from_kind(hkask_types::event::SpanKind::ToolOutcomeBreakdown),
        hkask_types::event::CyclePhase::Act,
        serde_json::json!({"informative_before_persistent_condition": true}),
        0,
    );
    hkask_types::RegulationSink::persist(&*archive, &informative)
        .expect("persist informative event");
    let regulation_loop = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_event_sink(archive.clone() as Arc<dyn hkask_types::RegulationSink>);

    // No board sink is wired: this exercises the archive fallback,
    // not the production queue's pending-condition deduplication.
    for _ in 0..520 {
        regulation_loop.tick().await;
    }

    let visible = archive
        .query_recent_algedonic(since, 500)
        .expect("recent algedonic log");
    assert!(
        visible
            .iter()
            .any(|event| { event.observation["informative_before_persistent_condition"] == true }),
        "one fallback condition must not consume the newest-first read budget"
    );
}

/// expect: "Identical persistent signal cycles cannot consume the algedonic read budget and hide a later novel event" [P9]
#[tokio::test(start_paused = true)]
async fn unchanged_signal_telemetry_does_not_displace_later_novel_events() {
    struct PendingConditionSink;
    #[async_trait::async_trait]
    impl crate::AlertEscalationSink for PendingConditionSink {
        async fn try_persist_alert(
            &self,
            _output: &str,
            _confidence: f64,
            _error_context: &str,
        ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
            Ok(crate::AlertDeliveryOutcome::Confirmed(None))
        }
    }

    let (archive, since) = in_memory_archive();
    let mut regulation_loop =
        CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
            .with_event_sink(archive.clone() as Arc<dyn hkask_types::RegulationSink>);
    regulation_loop.set_alert_escalation_sink(Some(Arc::new(PendingConditionSink)));

    // After the three-tick startup grace, the unwired-model deviation is
    // identical on every tick. More than the curator's 500-row read budget
    // must not hide a later, informative event.
    for _ in 0..520 {
        regulation_loop.tick().await;
    }
    let novel = hkask_types::RegulationRecord::new(
        WebID::from_persona(b"regulation"),
        hkask_types::event::Span::from_kind(hkask_types::event::SpanKind::ToolOutcomeBreakdown),
        hkask_types::event::CyclePhase::Act,
        serde_json::json!({"novel_after_persistent_condition": true}),
        0,
    );
    hkask_types::RegulationSink::persist(&*archive, &novel).expect("persist novel event");

    let visible = archive.query_algedonic(since, 500).expect("algedonic log");
    assert!(
        visible
            .iter()
            .any(|event| { event.observation["novel_after_persistent_condition"] == true }),
        "steady-state telemetry must leave room for a later novel event within the 500-row read budget"
    );
    let steady_heartbeat = visible
        .iter()
        .find(|event| event.observation["steady_state_heartbeat"] == true)
        .expect("persistent-condition heartbeat");
    assert!(
        steady_heartbeat.observation["suppressed_steady_state_cycles"]
            .as_u64()
            .is_some_and(|count| count > 0),
        "suppression must be observable on the persistent-condition heartbeat"
    );
}

/// The `AlgedonicEvents` set point reads the loop's `SetPoints` field —
/// `algedonic_events_max` — instead of the hardcoded 0.0 literal (algedonic
/// card f69162f4, option (B), operator ruling 2026-10-19: the knob exists,
/// the policy is unchanged until the operator sets it). A configured
/// tolerance below the observed count is a deviation; a tolerance at or
/// above it is not.
#[test]
fn algedonic_events_set_point_reads_the_configured_tolerance() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let ledger = Arc::new(RwLock::new(RegulationLedger::default()));

        // One actionable (Warning-or-Critical) alert in the log: a 0% success
        // Critical over 5 operations — the same fixture shape the
        // sense_reports_algedonic_log_population pin uses.
        {
            let ledger_guard = ledger.read().await;
            for _ in 0..5 {
                ledger_guard.record_outcome("algedonic_tolerance_test", false, None).await;
            }
            let log_count = ledger_guard.alert_log_count().await;
            drop(ledger_guard);
            assert!(
                log_count > 0,
                "sanity: the 0% fixture produced an actionable alert"
            );
        }

        // The default loop deviates on 1 actionable alert (set point 0 — the
        // unchanged policy).
        let default_loop = CyberneticsLoop::new(Arc::clone(&ledger));
        let default_signals = default_loop.sense().await;
        let signal = default_signals
            .iter()
            .find(|s| s.metric == SignalMetric::AlgedonicEvents)
            .expect("AlgedonicEvents must be sensed");
        assert_eq!(signal.set_point, 0.0);
        assert!(
            Deviation::from_signal(signal).is_some(),
            "default tolerance 0 — one actionable alert still deviates (option (B) alters no behavior)"
        );

        // A configured tolerance at or above the observed count must not
        // deviate: the knob calibrates the metric without a recompile.
        let mut points = crate::set_points::SetPoints::default();
        points.algedonic_events_max = 1;
        let calibrated_loop = CyberneticsLoop::with_set_points(Arc::clone(&ledger), points);
        let calibrated_signals = calibrated_loop.sense().await;
        let signal = calibrated_signals
            .iter()
            .find(|s| s.metric == SignalMetric::AlgedonicEvents)
            .expect("AlgedonicEvents must be sensed");
        assert_eq!(signal.set_point, 1.0);
        assert_eq!(signal.value, 1.0);
        assert!(
            Deviation::from_signal(signal).is_none(),
            "a configured tolerance at the observed count must not deviate — the knob calibrates without a recompile"
        );
    });
}

/// Pins S208-F01: wiring BOTH `.with_alerts_channel(...)` and `.with_event_sink(...)`
/// while `alert_escalation_sink` is absent or returns `Err` must still persist
/// `VarietyAlgedonicAlert` records to `RegulationArchive`, keep the condition
/// pending in the alert ledger for a bounded board retry, and return `true`
/// from `route_action_as_alert` so `sense_inference_resilience` advances
/// `inference_intervention_cursor`.
#[tokio::test]
async fn alerts_channel_without_board_confirmation_persists_archive_keeps_pending_and_advances_cursor()
 {
    struct FailingEscalationSink;

    #[async_trait::async_trait]
    impl crate::AlertEscalationSink for FailingEscalationSink {
        async fn try_persist_alert(
            &self,
            _output: &str,
            _confidence: f64,
            _error_context: &str,
        ) -> Result<crate::AlertDeliveryOutcome, crate::AlertPersistError> {
            Err(crate::AlertPersistError::BoardWrite(
                "board unavailable".to_string(),
            ))
        }
    }

    for with_failing_board in [false, true] {
        let now = chrono::Utc::now();
        let source = Arc::new(CursorRecordingResilienceSource {
            observation: circuit_intervention_observation(
                now,
                3,
                crate::InferenceCircuitState::Open,
                crate::InferenceInterventionKind::CircuitReopened,
            ),
            cursors: Mutex::new(Vec::new()),
        });
        let archive = Arc::new(CapturingSink(Mutex::new(Vec::new())));
        let (alerts_tx, mut alerts_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut regulation =
            CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
                .with_alerts_channel(alerts_tx)
                .with_event_sink(Arc::clone(&archive) as Arc<dyn hkask_types::RegulationSink>);
        regulation.set_inference_resilience_source(Arc::clone(&source) as Arc<_>);
        if with_failing_board {
            regulation.set_alert_escalation_sink(Some(Arc::new(FailingEscalationSink)));
        }

        let agent = WebID::from_persona(b"cap-exhausted-agent");
        {
            let cap_manager = regulation.call_cap_manager.read().await;
            cap_manager.register_call_cap(agent, 1).await;
            cap_manager.charge_metered(&agent).await;
        }

        // Tick 1: CircuitReopened receipt + call-cap exhaustion while live channel is connected
        // and board confirmation is unavailable.
        regulation.tick().await;

        assert!(
            regulation
                .pending_alerts
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_pending("circuit_breaker_open"),
            "with_failing_board={with_failing_board}: the condition must stay pending for a bounded board retry when confirmation is absent"
        );
        assert_eq!(
            regulation
                .inference_intervention_cursor
                .load(std::sync::atomic::Ordering::Relaxed),
            1,
            "with_failing_board={with_failing_board}: inference_intervention_cursor must advance after archive fallback"
        );

        let archived_alerts = {
            let spans = archive.0.lock().unwrap_or_else(|e| e.into_inner());
            let circuit_alerts = spans
                .iter()
                .filter(|(path, obs)| {
                    path == "reg.variety.algedonic_alert" && obs["domain"] == "circuit_breaker_open"
                })
                .count();
            let cap_alerts = spans
                .iter()
                .filter(|(path, obs)| {
                    path == "reg.variety.algedonic_alert"
                        && obs["domain"]
                            .as_str()
                            .is_some_and(|d| d.starts_with("call_cap:"))
                })
                .count();
            assert_eq!(
                circuit_alerts, 1,
                "with_failing_board={with_failing_board}: circuit escalation must persist to archive even when alerts_tx succeeds"
            );
            assert_eq!(
                cap_alerts, 1,
                "with_failing_board={with_failing_board}: call-cap exhaustion must persist to archive even when alerts_tx succeeds"
            );
            circuit_alerts
        };

        let mut tick1_live_circuit_alerts = 0usize;
        while let Ok(alert) = alerts_rx.try_recv() {
            if alert.domain == "circuit_breaker_open" {
                tick1_live_circuit_alerts += 1;
            }
        }
        assert_eq!(
            tick1_live_circuit_alerts, 1,
            "with_failing_board={with_failing_board}: exactly one live circuit alert on tick 1"
        );

        // Tick 2 with the same persistent escalation action: must not flood alerts_tx or archive,
        // and sense() must observe from cursor 1 rather than retrying 0.
        let persistent_circuit = RegulatoryAction::with_metric(
            LoopId::Curation,
            ActionType::Escalate,
            RegulatoryActionParams::reason("circuit_breaker_open"),
            SignalMetric::CircuitBreakerState,
        );
        regulation.sense().await;
        regulation
            .act(std::slice::from_ref(&persistent_circuit))
            .await;

        assert_eq!(
            *source.cursors.lock().unwrap_or_else(|e| e.into_inner()),
            vec![0, 1],
            "with_failing_board={with_failing_board}: second sense must read from advanced cursor 1"
        );
        assert!(
            alerts_rx.try_recv().is_err(),
            "with_failing_board={with_failing_board}: latched fallback condition must suppress duplicate alerts_tx flood"
        );
        let post_tick2_circuit_alerts = archive
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(path, obs)| {
                path == "reg.variety.algedonic_alert" && obs["domain"] == "circuit_breaker_open"
            })
            .count();
        assert_eq!(
            post_tick2_circuit_alerts, archived_alerts,
            "with_failing_board={with_failing_board}: latched fallback condition must suppress duplicate archive rows"
        );
    }
}

/// Pins S208-F02 / S210-F03: transient fleet snapshots where `healthy_count >= total_count`
/// never panic on `u64` subtraction underflow and skip escalating an already-healthy fleet.
#[tokio::test]
async fn context_server_fleet_health_never_underflows_when_healthy_exceeds_total() {
    struct RacilyRecoveredFleet;

    #[async_trait::async_trait]
    impl crate::ContextServerHealthSource for RacilyRecoveredFleet {
        async fn healthy_count(&self) -> usize {
            5
        }
        async fn total_count(&self) -> usize {
            4
        }
    }

    let message = crate::regulation_policy::alert_message(
        &RegulationData::ContextServerFleetHealth {
            healthy_count: 5,
            total_count: 4,
        },
        "context_server_fleet_degraded",
    );
    assert!(
        message.contains("value 0"),
        "saturating deficit prevents u64 underflow wrap/panic: {message}"
    );

    let regulation = CyberneticsLoop::new(Arc::new(RwLock::new(RegulationLedger::default())))
        .with_context_server_health_source(Arc::new(RacilyRecoveredFleet));
    let signal = Signal::new(
        LoopId::Cybernetics,
        SignalMetric::ContextServerHealth,
        0.5,
        1.0,
    );
    let dev = Deviation::from_signal(&signal).expect("degraded signal");
    let actions = regulation.compute(&[dev]).await;
    assert!(
        actions.is_empty(),
        "compute must skip fleet escalation when healthy_count >= total_count by compute time"
    );
}
