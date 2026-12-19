//! Bridge between `hkask_regulation::MetacognitionLoop` and the agent's
//! `MetacognitionProvider` trait.
//!
//! The composition root constructs a `MetacognitionLoop` and wraps it in a
//! `BridgeMetacognitionProvider` so the `CuratorStatusTool` can read health
//! snapshots from the agent's tool surface.

use std::sync::Arc;

use gpui::Task;
use hkask_regulation::MetacognitionLoop;
use serde_json::json;

use crate::baseline_snapshot::{BaselineClimatologyRead, BaselineSummaryRead, BaselineSummarySlot};

/// Adapter that implements `agent::MetacognitionProvider` over a
/// `MetacognitionLoop`.
pub struct BridgeMetacognitionProvider {
    loop_: Arc<MetacognitionLoop>,
    /// Whether `kask.curator.always_on` started the regulation tick cycles.
    /// Status must distinguish an operator-disabled loop from a loop that is
    /// wired but has not produced a snapshot.
    regulation_enabled: bool,
    /// Editor-process memory-health probe — the editor's self-awareness of
    /// its own memory outage. When set, the snapshot includes an
    /// `editor_store` section so the curator (and `CuratorStatusTool`
    /// callers) can distinguish "regulation healthy, editor memory down"
    /// from "all healthy". This is not the Curator MCP child's store
    /// readiness (`curator_ping`). `None` at startup or when the real memory
    /// port failed to construct.
    memory_port: Option<Arc<crate::memory::RealMemoryPort>>,
    /// Read the board on demand rather than caching a count that would miss
    /// operator moves and newly created proposal cards.
    board: Option<(
        Arc<crate::gemba_walk_board::BoardAlertEscalationSink>,
        gpui::BackgroundExecutor,
    )>,
    /// E4 baseline window summary. `None` until the composition root attaches
    /// the shared slot; the slot itself distinguishes pending, empty,
    /// populated, and configured-but-unavailable states.
    baseline_summary: Option<Arc<BaselineSummarySlot>>,
}

impl BridgeMetacognitionProvider {
    pub fn new(loop_: Arc<MetacognitionLoop>) -> Self {
        Self {
            loop_,
            regulation_enabled: true,
            memory_port: None,
            board: None,
            baseline_summary: None,
        }
    }

    /// Set whether the composition root started regulation ticking.
    pub fn with_regulation_enabled(mut self, enabled: bool) -> Self {
        self.regulation_enabled = enabled;
        self
    }

    /// Attach the governed board reader (composition root, deferred task).
    pub fn with_board(
        mut self,
        board: Arc<crate::gemba_walk_board::BoardAlertEscalationSink>,
        executor: gpui::BackgroundExecutor,
    ) -> Self {
        self.board = Some((board, executor));
        self
    }

    /// Attach the memory-health probe (composition root, deferred task).
    pub fn with_memory_port(mut self, port: Arc<crate::memory::RealMemoryPort>) -> Self {
        self.memory_port = Some(port);
        self
    }

    /// Attach the E4 baseline summary slot (composition root, deferred task).
    /// The baseline recorder fills this same slot once its store opens; status
    /// reads the current summary without opening another database.
    pub fn with_baseline_summary_source(mut self, slot: Arc<BaselineSummarySlot>) -> Self {
        self.baseline_summary = Some(slot);
        self
    }

    fn baseline_window_json(&self) -> Option<serde_json::Value> {
        let slot = self.baseline_summary.as_ref()?;
        Some(match slot.summary() {
            BaselineSummaryRead::Pending => json!({ "state": "pending" }),
            BaselineSummaryRead::Ready(summary) => json!({
                "state": if summary.snapshot_count == 0 {
                    "empty"
                } else {
                    "collecting"
                },
                "snapshot_count": summary.snapshot_count,
                "first_observed_at": summary.first_observed_at.map(|at| at.to_rfc3339()),
                "last_observed_at": summary.last_observed_at.map(|at| at.to_rfc3339()),
            }),
            BaselineSummaryRead::Unavailable(error) => json!({
                "state": "unavailable",
                "error": error,
            }),
        })
    }

    fn baseline_analysis_json(&self) -> Option<serde_json::Value> {
        let slot = self.baseline_summary.as_ref()?;
        Some(match slot.climatology() {
            BaselineClimatologyRead::Pending => json!({ "state": "pending" }),
            BaselineClimatologyRead::Ready(climatology) => json!({
                "coverage": {
                    "timeout_transition_count": climatology.timeout_transition_count,
                    "saturation_snapshot_count": climatology.saturation_snapshot_count,
                    "largest_observation_gap_secs": climatology.largest_observation_gap_secs,
                    "scored_windows": climatology.scored_windows,
                    "missing_windows": climatology.missing_windows,
                },
                "climatology": {
                    "horizon_secs": climatology.horizon_secs,
                    "provisional": true,
                    "timeout": {
                        "event_count": climatology.timeout.event_count,
                        "event_rate": climatology.timeout.event_rate,
                        "brier_reference": climatology.timeout.brier_reference,
                    },
                    "saturation": {
                        "event_count": climatology.saturation.event_count,
                        "event_rate": climatology.saturation.event_rate,
                        "brier_reference": climatology.saturation.brier_reference,
                    },
                },
            }),
            BaselineClimatologyRead::Unavailable(error) => json!({
                "state": "unavailable",
                "error": error,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gemba_walk_board::GEMBA_WALK_BOARD_NAME;
    use agent::MetacognitionProvider;
    use hkask_tool_invoker::{InvokeError, ToolInvoker};
    use std::sync::Mutex;

    /// A fixed-reply board invoker: the bridge test needs the real board
    /// connector's read shape, not a kanban implementation.
    struct Recorder {
        replies: Mutex<Vec<Result<serde_json::Value, InvokeError>>>,
    }

    impl ToolInvoker for Recorder {
        fn invoke_tool(
            &self,
            _server: &str,
            _tool: &str,
            _args: serde_json::Value,
        ) -> gpui::Task<Result<String, InvokeError>> {
            let reply = self.replies.lock().expect("replies").remove(0);
            gpui::Task::ready(match reply {
                Ok(reply) => Ok(json!({ "content": reply }).to_string()),
                Err(error) => Err(error),
            })
        }
    }

    /// expect: "Partial sense coverage is named by metric in the status snapshot"
    #[gpui::test]
    async fn snapshot_carries_per_metric_sensor_coverage(_cx: &mut gpui::TestAppContext) {
        let ledger = Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::default(),
        ));
        // Use the cybernetics loop's own handle so this test need not name
        // parking_lot directly just to construct the shared lock.
        let cybernetics = hkask_regulation::CyberneticsLoop::new(Arc::clone(&ledger));
        let coverage_handle = cybernetics.sensor_coverage_handle();
        *coverage_handle.write() = hkask_regulation::SensorCoverage {
            measured: vec![hkask_regulation::SignalMetric::VarietyDeficit],
            no_data: vec![hkask_regulation::SignalMetric::ToolReliability],
            unavailable: Vec::new(),
        };
        let loop_ =
            Arc::new(MetacognitionLoop::new(ledger).with_sensor_coverage_source(coverage_handle));
        loop_.tick().await;
        let provider = BridgeMetacognitionProvider::new(loop_);

        let snapshot = provider
            .health_snapshot_json()
            .await
            .expect("a ticked loop has a snapshot");

        assert_eq!(
            snapshot["sensor_coverage"]["measured"],
            json!(["variety_deficit"])
        );
        assert_eq!(
            snapshot["sensor_coverage"]["no_data"],
            json!(["tool_reliability"])
        );
        assert_eq!(snapshot["sensor_coverage"]["unavailable"], json!([]));
        assert_eq!(snapshot["delivery_coverage"], json!(null));
        assert_eq!(snapshot["outcome_coverage"], json!(null));
        assert_eq!(snapshot["outcome_pending"], json!(0));
        assert_eq!(snapshot["outcome_not_applicable"], json!(0));
        assert_eq!(snapshot["outcome_unknown"], json!(0));
    }

    /// expect: "A disabled Curator still reports its mode and its board backlog"
    #[gpui::test]
    async fn no_snapshot_still_reports_mode_and_board_backlog(cx: &mut gpui::TestAppContext) {
        let recorder = Arc::new(Recorder {
            replies: Mutex::new(vec![
                Ok(json!({ "boards": [{ "board_id": "b", "name": GEMBA_WALK_BOARD_NAME }] })),
                Ok(json!({ "tasks": [{ "status": "backlog" }] })),
            ]),
        });
        let board = Arc::new(crate::gemba_walk_board::BoardAlertEscalationSink::new(
            recorder,
        ));
        let ledger = Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::default(),
        ));
        let loop_ = Arc::new(MetacognitionLoop::new(ledger));
        let provider = BridgeMetacognitionProvider::new(loop_)
            .with_regulation_enabled(false)
            .with_board(board, cx.background_executor.clone());

        let snapshot = provider
            .health_snapshot_json()
            .await
            .expect("the mode is known before the first tick");

        assert_eq!(snapshot["regulation_enabled"], json!(false));
        assert_eq!(snapshot["pending_escalations"], json!(1));
    }

    /// expect: "curator_status distinguishes a pending, empty, populated, and unreadable E4 baseline window"
    #[gpui::test]
    async fn snapshot_carries_baseline_window_states(_cx: &mut gpui::TestAppContext) {
        use crate::baseline_snapshot::{BaselineSnapshotStore, BaselineSummarySlot};
        use hkask_regulation::{BaselineSnapshotSink, InferenceCircuitState, InferenceSnapshot};
        use std::path::Path;

        let loop_ = Arc::new(MetacognitionLoop::new(Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::default(),
        ))));
        let slot = Arc::new(BaselineSummarySlot::new());
        let provider =
            BridgeMetacognitionProvider::new(loop_).with_baseline_summary_source(slot.clone());

        let snapshot = provider
            .health_snapshot_json()
            .await
            .expect("mode is known before the first tick");
        assert_eq!(snapshot["baseline_window"]["state"], json!("pending"));

        let registry = hkask_storage::DatabaseRegistry::new();
        let store = Arc::new(
            BaselineSnapshotStore::open_at(&registry, Path::new(":memory:"), "test")
                .expect("in-memory baseline store"),
        );
        slot.set_store(store.clone());

        let snapshot = provider.health_snapshot_json().await.expect("snapshot");
        assert_eq!(snapshot["baseline_window"]["state"], json!("empty"));
        assert_eq!(snapshot["baseline_window"]["snapshot_count"], json!(0));

        store
            .append(&InferenceSnapshot {
                observed_at: chrono::DateTime::from_timestamp(1, 0)
                    .expect("timestamp")
                    .with_timezone(&chrono::Utc),
                in_flight: 1,
                max_concurrency: 10,
                recent_timeout_count: 0,
                circuit_state: InferenceCircuitState::Closed,
            })
            .expect("append baseline snapshot");
        store
            .append(&InferenceSnapshot {
                observed_at: chrono::DateTime::from_timestamp(2, 0)
                    .expect("timestamp")
                    .with_timezone(&chrono::Utc),
                in_flight: 10,
                max_concurrency: 10,
                recent_timeout_count: 1,
                circuit_state: InferenceCircuitState::Open,
            })
            .expect("append second baseline snapshot");

        let snapshot = provider.health_snapshot_json().await.expect("snapshot");
        assert_eq!(snapshot["baseline_window"]["state"], json!("collecting"));
        assert_eq!(snapshot["baseline_window"]["snapshot_count"], json!(2));
        assert!(
            snapshot["baseline_window"].get("coverage").is_none(),
            "session snapshots must not run the climatology scan"
        );
        assert_eq!(
            snapshot["baseline_window"]["first_observed_at"],
            json!("1970-01-01T00:00:01+00:00")
        );
        assert_eq!(
            snapshot["baseline_window"]["last_observed_at"],
            json!("1970-01-01T00:00:02+00:00")
        );
        let analysis = provider
            .baseline_climatology_json()
            .await
            .expect("baseline analysis");
        assert_eq!(analysis["coverage"]["timeout_transition_count"], json!(1));
        assert_eq!(analysis["coverage"]["saturation_snapshot_count"], json!(1));
        assert_eq!(
            analysis["coverage"]["largest_observation_gap_secs"],
            json!(1)
        );
        assert_eq!(analysis["coverage"]["scored_windows"], json!(1));
        assert_eq!(analysis["coverage"]["missing_windows"], json!(1));
        assert_eq!(analysis["climatology"]["horizon_secs"], json!(60));
        assert_eq!(analysis["climatology"]["timeout"]["event_rate"], json!(1.0));
        assert_eq!(
            analysis["climatology"]["timeout"]["brier_reference"],
            json!(0.0)
        );

        slot.set_error("baseline snapshot recorder unavailable");
        let snapshot = provider.health_snapshot_json().await.expect("snapshot");
        assert_eq!(snapshot["baseline_window"]["state"], json!("unavailable"));
        assert_eq!(
            snapshot["baseline_window"]["error"],
            json!("baseline snapshot recorder unavailable")
        );
        let analysis = provider
            .baseline_climatology_json()
            .await
            .expect("analysis error state");
        assert_eq!(analysis["state"], json!("unavailable"));
        assert_eq!(
            analysis["error"],
            json!("baseline snapshot recorder unavailable")
        );
    }
}

impl agent::MetacognitionProvider for BridgeMetacognitionProvider {
    fn health_snapshot_json(&self) -> Task<Option<serde_json::Value>> {
        // `last_snapshot_blocking` uses a parking_lot RwLock read — it parks
        // the thread briefly if the metacognition loop is mid-write, then
        // returns. Safe to call synchronously from `Task::ready`.
        let regulation_enabled = self.regulation_enabled;
        let baseline_window = self.baseline_window_json();
        let snapshot = self.loop_.last_snapshot_blocking().map(|s| {
            let mut snapshot = json!({
                "timestamp": s.timestamp.to_rfc3339(),
                "variety_deficit": s.variety_deficit,
                "critical_alerts": s.critical_alerts,

                "escalation_count": s.escalation_count,
                "metacognition_delivery_failures": s.metacognition_delivery_failures,
                // Delivery and outcome are separate measurements. Null
                // outcome coverage means no outcome evidence, never 0%.
                "delivery_coverage": s.delivery_coverage,
                "outcome_coverage": s.outcome_coverage,
                "outcome_pending": s.outcome_pending,
                "outcome_not_applicable": s.outcome_not_applicable,
                "outcome_unknown": s.outcome_unknown,
                // Advisory inference-health forecast (null when the sensor is
                // disabled or has not produced a forecast yet).
                "inference_forecast": s.inference_forecast,
                "healthy": s.ledger_health.healthy,
                "total_cycles": s.regulation_health.total_cycles,
                // Alert log cap status is an observation for backlog review;
                // the in-memory log self-evicts. This is not authorization to
                // clear it as part of gemba-walk.
                "alert_log_count": s.ledger_health.alert_log_count,
                "alert_log_cap": s.ledger_health.alert_log_cap,
                "alert_log_approaching_cap": s.ledger_health.alert_log_approaching_cap,
                // Native-first drift reading (the instrument-affordance
                // sensor's field quantity): the fraction of completed
                // substantive turns that used zero kask instruments, with
                // its sample count. Null when the window is empty — the
                // consumers render "not available"/"unavailable", never
                // a fabricated 0%.
                "native_first_rate": s.native_first_rate.map(|(rate, _)| rate),
                "native_first_samples": s.native_first_rate.map(|(_, samples)| samples),
                // Trust/absence assembly verdict (Fermi LoopView). The reading
                // distinguishes wiring-closed from turning from working — the
                // dominant failure mode is a loop that reports success while
                // having never run.
                "loop_reading": s.loop_view.reading.to_string(),
                "loop_model": format!("{:?}", s.loop_view.loop_model).to_lowercase(),
                "panel_absence": format!("{:?}", s.loop_view.panel_absence).to_lowercase(),
                "outcome_trust": format!("{:?}", s.loop_view.outcome_trust).to_lowercase(),
                "liveness_trust": format!("{:?}", s.loop_view.liveness_trust).to_lowercase(),
                // Per-metric sense coverage. `measured` includes healthy
                // zeros; `no_data` is a quiet window; `unavailable` is a
                // configured source that could not be read. Keeping the
                // identities lets status say "partly observed" without
                // letting quiet channels mask a measured defect.
                "sensor_coverage": {
                    "measured": s
                        .sensor_coverage
                        .measured
                        .iter()
                        .map(|metric| metric.as_str())
                        .collect::<Vec<_>>(),
                    "no_data": s
                        .sensor_coverage
                        .no_data
                        .iter()
                        .map(|metric| metric.as_str())
                        .collect::<Vec<_>>(),
                    "unavailable": s
                        .sensor_coverage
                        .unavailable
                        .iter()
                        .map(|metric| metric.as_str())
                        .collect::<Vec<_>>(),
                },
            });
            // Merge the editor-process memory-health section. The
            // `editor_store` scope distinguishes it from the Curator MCP
            // child's own store readiness (`curator_ping`). A degraded
            // editor store surfaces as `editor_store.degraded: true`.
            if let Some(ref port) = self.memory_port {
                snapshot["editor_store"] = port.memory_health_json();
            }
            // Declared human doors for Manual/Prompted stages (Fermi
            // STAGE_ACTIONS). Each entry is (trigger, stage, [tool_names]).
            let doors = self.loop_.stage_actions().all_doors();
            if !doors.is_empty() {
                snapshot["declared_doors"] = json!(
                    doors
                        .iter()
                        .map(|(trigger, stage, tools)| {
                            json!({
                                "trigger": format!("{:?}", trigger).to_lowercase(),
                                "stage": stage,
                                "tools": tools,
                            })
                        })
                        .collect::<Vec<_>>()
                );
            }
            snapshot
        });
        // The mode is a fact even before the first tick. Without this, a
        // disabled Curator and a not-yet-ticked Curator both collapsed to
        // "snapshot unavailable", hiding the operator's own setting.
        let mut snapshot = snapshot.unwrap_or_else(|| json!({}));
        if let Some(baseline_window) = baseline_window {
            snapshot["baseline_window"] = baseline_window;
        }
        snapshot["regulation_enabled"] = json!(regulation_enabled);
        // Absent until the board read below resolves (or fails): unknown,
        // never a fabricated zero.
        snapshot["pending_escalations"] = serde_json::Value::Null;
        let Some((board, executor)) = self.board.as_ref() else {
            return Task::ready(Some(snapshot));
        };
        let board = board.clone();
        executor.spawn(async move {
            // The board count is independent of the regulation snapshot:
            // an empty/disabled loop must still report its review backlog.
            match board.awaiting_review_count().await {
                Ok(count) => snapshot["pending_escalations"] = json!(count),
                Err(error) => tracing::warn!(target: "reg.alert", %error,
                    "Gemba walk board count not delivered; awaiting-review count unknown"),
            }
            Some(snapshot)
        })
    }

    fn baseline_climatology_json(&self) -> Task<Option<serde_json::Value>> {
        Task::ready(self.baseline_analysis_json())
    }
}
