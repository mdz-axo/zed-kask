//! Bridge between `hkask_regulation::MetacognitionLoop` and the agent's
//! `MetacognitionProvider` trait.
//!
//! The composition root constructs a `MetacognitionLoop` and wraps it in a
//! `BridgeMetacognitionProvider` so the `CuratorStatusTool` can read health
//! snapshots from the agent's tool surface.

use std::sync::Arc;

use agent::{
    BaselineAnalysis, BaselineClimatologyStatus, BaselineCoverageStatus,
    BaselineEventClimatologyStatus, BaselineWindowStatus, DeclaredDoor, ExecutionCostStatusSummary,
    ForecastBasisStatus, InferenceForecastStatus, MetacognitionSnapshot,
    NeurosymbolicStatusSummary, SensorCoverageStatus, UnobservedMetricStatus,
};
use gpui::Task;
use hkask_regulation::{
    BaselineClimatology, BaselineWindowSummary, EventClimatology, InferenceHealthForecast,
    MetacognitionLoop, SensorCoverage, UnobservedMetric,
};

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
    /// its own memory outage. When set, the snapshot populates
    /// `editor_store_degraded` so the curator (and `CuratorStatusTool`
    /// callers) can distinguish "regulation healthy, editor memory down"
    /// from "all healthy". This is not the Curator MCP child's store
    /// readiness (`curator_ping`). `None` at startup or when the real memory
    /// port failed to construct.
    memory_port: Option<Arc<crate::memory::RealMemoryPort>>,
    /// Read the board on demand rather than caching a count that would miss
    /// operator moves and newly created proposal cards.
    board: Option<Arc<crate::gemba_walk_board::BoardAlertEscalationSink>>,
    /// GPUI background executor for driving async status tasks (`health_snapshot`
    /// and `baseline_analysis`) off the UI thread.
    executor: Option<gpui::BackgroundExecutor>,
    /// E4 baseline window summary. `None` until the composition root attaches
    /// the shared slot; the slot itself distinguishes pending, empty,
    /// populated, and configured-but-unavailable states.
    baseline_summary: Option<Arc<BaselineSummarySlot>>,
    /// Tokio runtime handle used to offload blocking SQLCipher probes
    /// (`memory_health`, `baseline_window`, and `baseline_analysis`) off
    /// GPUI's cooperative `BackgroundExecutor` pool.
    tokio_handle: Option<tokio::runtime::Handle>,
}

impl BridgeMetacognitionProvider {
    pub fn new(loop_: Arc<MetacognitionLoop>) -> Self {
        Self {
            loop_,
            regulation_enabled: true,
            memory_port: None,
            board: None,
            executor: None,
            baseline_summary: None,
            tokio_handle: None,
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
        self.board = Some(board);
        self.executor = Some(executor);
        self
    }

    #[cfg(test)]
    fn with_executor(mut self, executor: gpui::BackgroundExecutor) -> Self {
        self.executor = Some(executor);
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

    /// Attach the Tokio runtime handle for offloading blocking SQLCipher reads
    /// off GPUI's cooperative `BackgroundExecutor` pool.
    pub fn with_tokio_handle(mut self, handle: tokio::runtime::Handle) -> Self {
        self.tokio_handle = Some(handle);
        self
    }
}

fn read_baseline_window(slot: &BaselineSummarySlot) -> BaselineWindowStatus {
    match slot.summary() {
        BaselineSummaryRead::Pending => BaselineWindowStatus::pending(),
        BaselineSummaryRead::Ready(BaselineWindowSummary {
            snapshot_count,
            first_observed_at,
            last_observed_at,
        }) => {
            if snapshot_count == 0 {
                BaselineWindowStatus::empty()
            } else {
                BaselineWindowStatus::collecting(
                    snapshot_count,
                    first_observed_at.map(|at| at.to_rfc3339()),
                    last_observed_at.map(|at| at.to_rfc3339()),
                )
            }
        }
        BaselineSummaryRead::Unavailable(error) => BaselineWindowStatus::unavailable(error),
    }
}

fn read_baseline_analysis(slot: &BaselineSummarySlot) -> BaselineAnalysis {
    match slot.climatology() {
        BaselineClimatologyRead::Pending => BaselineAnalysis::Pending,
        BaselineClimatologyRead::Ready(BaselineClimatology {
            horizon_secs,
            timeout_transition_count,
            saturation_snapshot_count,
            largest_observation_gap_secs,
            scored_windows,
            missing_windows,
            timeout,
            saturation,
        }) => BaselineAnalysis::Ready {
            coverage: BaselineCoverageStatus {
                timeout_transition_count,
                saturation_snapshot_count,
                largest_observation_gap_secs,
                scored_windows,
                missing_windows,
            },
            climatology: BaselineClimatologyStatus {
                horizon_secs,
                provisional: true,
                timeout: map_event_climatology(timeout),
                saturation: map_event_climatology(saturation),
            },
        },
        BaselineClimatologyRead::Unavailable(error) => BaselineAnalysis::Unavailable(error),
    }
}

fn map_event_climatology(event: EventClimatology) -> BaselineEventClimatologyStatus {
    let EventClimatology {
        event_count,
        event_rate,
        brier_reference,
    } = event;
    BaselineEventClimatologyStatus {
        event_count,
        event_rate,
        brier_reference,
    }
}

fn map_sensor_coverage(coverage: &SensorCoverage) -> SensorCoverageStatus {
    let SensorCoverage {
        measured,
        no_data,
        unavailable,
    } = coverage;
    SensorCoverageStatus {
        measured: measured
            .iter()
            .map(|metric| metric.as_str().to_string())
            .collect(),
        no_data: no_data
            .iter()
            .map(
                |UnobservedMetric { metric, reason }| UnobservedMetricStatus {
                    metric: metric.as_str().to_string(),
                    reason: Some(reason.as_str().to_string()),
                },
            )
            .collect(),
        unavailable: unavailable
            .iter()
            .map(|metric| metric.as_str().to_string())
            .collect(),
    }
}

fn map_inference_forecast(forecast: &InferenceHealthForecast) -> InferenceForecastStatus {
    let InferenceHealthForecast {
        horizon_secs,
        timeout_probability,
        saturation_probability,
        confidence,
        basis,
    } = forecast;
    InferenceForecastStatus {
        horizon_secs: *horizon_secs,
        timeout_probability: *timeout_probability,
        saturation_probability: *saturation_probability,
        confidence: *confidence,
        basis: ForecastBasisStatus {
            sample_count: basis.sample_count,
            calibrated: basis.calibrated,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gemba_walk_board::GEMBA_WALK_BOARD_NAME;
    use agent::MetacognitionProvider;
    use hkask_tool_invoker::{InvokeError, ToolInvoker};
    use serde_json::json;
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
            no_data: vec![hkask_regulation::UnobservedMetric {
                metric: hkask_regulation::SignalMetric::ToolReliability,
                reason: hkask_regulation::NoDataReason::BelowSampleFloor,
            }],
            unavailable: Vec::new(),
        };
        let loop_ =
            Arc::new(MetacognitionLoop::new(ledger).with_sensor_coverage_source(coverage_handle));
        loop_.tick().await;
        let provider = BridgeMetacognitionProvider::new(loop_);

        let snapshot = provider
            .health_snapshot()
            .await
            .expect("a ticked loop has a snapshot");

        assert_eq!(
            snapshot.sensor_coverage,
            Some(SensorCoverageStatus {
                measured: vec!["variety_deficit".to_string()],
                no_data: vec![UnobservedMetricStatus {
                    metric: "tool_reliability".to_string(),
                    reason: Some("below_sample_floor".to_string()),
                }],
                unavailable: Vec::new(),
            })
        );
        assert_eq!(snapshot.delivery_coverage, None);
        assert_eq!(snapshot.outcome_coverage, None);
        assert_eq!(snapshot.outcome_pending, Some(0));
        assert_eq!(snapshot.outcome_not_applicable, Some(0));
        assert_eq!(snapshot.outcome_unknown, Some(0));
        assert_eq!(snapshot.loop_cycles, Some(0));
        assert_eq!(snapshot.escalation_count, Some(0));
        assert_eq!(snapshot.critical_alerts, Some(0));
        assert_eq!(snapshot.variety_deficit, Some(0));
        assert_eq!(snapshot.alert_log_count, Some(0));
        assert!(snapshot.alert_log_cap.is_some_and(|cap| cap > 0));
        assert_eq!(snapshot.alert_log_approaching_cap, Some(false));
        assert!(snapshot.loop_reading.is_some());
        assert_eq!(snapshot.native_first_rate, None);
        assert_eq!(snapshot.native_first_samples, None);
    }

    /// expect: "Bridge maps cycle count, native-first reading, declared doors, and pre-tick state"
    #[gpui::test]
    async fn snapshot_maps_cycle_count_doors_and_native_first_reading(
        _cx: &mut gpui::TestAppContext,
    ) {
        let ledger = Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::default(),
        ));
        let cybernetics = hkask_regulation::CyberneticsLoop::new(Arc::clone(&ledger));
        cybernetics.tick().await;
        cybernetics.tick().await;
        {
            let guard = ledger.read().await;
            guard.record_agent_turn(true, true).await;
            guard.record_agent_turn(true, false).await;
        }
        let mut actions = hkask_regulation::StageActions::new();
        actions.register(
            hkask_regulation::TriggerOrigin::AlertDriven,
            "triage",
            vec!["curator_status".to_string()],
        );
        let loop_ = Arc::new(MetacognitionLoop::new(ledger).with_stage_actions(actions));
        let provider = BridgeMetacognitionProvider::new(Arc::clone(&loop_));

        // Even before the first tick, declared doors are visible.
        let pre_tick = provider
            .health_snapshot()
            .await
            .expect("pre-tick snapshot exists");
        assert_eq!(
            pre_tick.declared_doors,
            vec![DeclaredDoor {
                trigger: "alert_driven".to_string(),
                stage: "triage".to_string(),
                tools: vec!["curator_status".to_string()],
            }]
        );

        loop_.tick().await;
        let snapshot = provider
            .health_snapshot()
            .await
            .expect("post-tick snapshot exists");
        assert_eq!(snapshot.loop_cycles, Some(2));
        assert_eq!(snapshot.delivery_coverage, Some(1.0));
        assert_eq!(snapshot.native_first_rate, Some(0.5));
        assert_eq!(snapshot.native_first_samples, Some(2));
        assert_eq!(snapshot.declared_doors, pre_tick.declared_doors);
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
            .health_snapshot()
            .await
            .expect("the mode is known before the first tick");

        assert_eq!(snapshot.regulation_enabled, Some(false));
        assert_eq!(snapshot.pending_escalations, Some(1));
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
            .health_snapshot()
            .await
            .expect("mode is known before the first tick");
        assert_eq!(
            snapshot.baseline_window,
            Some(BaselineWindowStatus::pending())
        );

        let registry = hkask_storage::DatabaseRegistry::new();
        let store = Arc::new(
            BaselineSnapshotStore::open_at(&registry, Path::new(":memory:"), "test")
                .expect("in-memory baseline store"),
        );
        slot.set_store(store.clone());

        let snapshot = provider.health_snapshot().await.expect("snapshot");
        assert_eq!(
            snapshot.baseline_window,
            Some(BaselineWindowStatus::empty())
        );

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
                observed_at: chrono::DateTime::from_timestamp(61, 0)
                    .expect("timestamp")
                    .with_timezone(&chrono::Utc),
                in_flight: 10,
                max_concurrency: 10,
                recent_timeout_count: 1,
                circuit_state: InferenceCircuitState::Open,
            })
            .expect("append second baseline snapshot");

        let snapshot = provider.health_snapshot().await.expect("snapshot");
        assert_eq!(
            snapshot.baseline_window,
            Some(BaselineWindowStatus::collecting(
                2,
                Some("1970-01-01T00:00:01+00:00".to_string()),
                Some("1970-01-01T00:01:01+00:00".to_string()),
            ))
        );
        let analysis = provider
            .baseline_analysis()
            .await
            .expect("baseline analysis");
        assert_eq!(
            analysis,
            BaselineAnalysis::Ready {
                coverage: BaselineCoverageStatus {
                    timeout_transition_count: 1,
                    saturation_snapshot_count: 1,
                    largest_observation_gap_secs: Some(60),
                    scored_windows: 1,
                    missing_windows: 1,
                },
                climatology: BaselineClimatologyStatus {
                    horizon_secs: 60,
                    provisional: true,
                    timeout: BaselineEventClimatologyStatus {
                        event_count: 1,
                        event_rate: Some(1.0),
                        brier_reference: Some(0.0),
                    },
                    saturation: BaselineEventClimatologyStatus {
                        event_count: 1,
                        event_rate: Some(1.0),
                        brier_reference: Some(0.0),
                    },
                },
            }
        );

        slot.set_error("baseline snapshot recorder unavailable");
        let snapshot = provider.health_snapshot().await.expect("snapshot");
        assert_eq!(
            snapshot.baseline_window,
            Some(BaselineWindowStatus::unavailable(
                "baseline snapshot recorder unavailable"
            ))
        );
        let analysis = provider
            .baseline_analysis()
            .await
            .expect("analysis error state");
        assert_eq!(
            analysis,
            BaselineAnalysis::Unavailable("baseline snapshot recorder unavailable".to_string())
        );
    }

    /// expect: "health_snapshot and baseline_analysis offload SQLCipher probes to Tokio's blocking pool when a runtime handle is wired"
    #[gpui::test]
    async fn baseline_analysis_offloads_via_tokio_blocking_pool(cx: &mut gpui::TestAppContext) {
        use crate::baseline_snapshot::{BaselineSnapshotStore, BaselineSummarySlot};
        use hkask_regulation::{BaselineSnapshotSink, InferenceCircuitState, InferenceSnapshot};
        use hkask_storage::database::driver::{DatabaseDriver, TransactionOps};
        use hkask_storage::database::sqlite::SqliteDriver;
        use hkask_storage::database::types::DbError;
        use hkask_storage::database::value::{DbRow, DbValue};
        use std::sync::atomic::{AtomicBool, Ordering};

        struct TokioThreadCheckDriver {
            inner: Arc<dyn DatabaseDriver>,
            saw_tokio_query: AtomicBool,
            saw_tokio_optional: AtomicBool,
        }

        impl DatabaseDriver for TokioThreadCheckDriver {
            fn execute(&self, sql: &str, params: &[DbValue]) -> Result<usize, DbError> {
                self.inner.execute(sql, params)
            }

            fn execute_batch(&self, sql: &str) -> Result<(), DbError> {
                self.inner.execute_batch(sql)
            }

            fn query(&self, sql: &str, params: &[DbValue]) -> Result<Vec<DbRow>, DbError> {
                if tokio::runtime::Handle::try_current().is_ok() {
                    self.saw_tokio_query.store(true, Ordering::SeqCst);
                }
                self.inner.query(sql, params)
            }

            fn query_optional(
                &self,
                sql: &str,
                params: &[DbValue],
            ) -> Result<Option<DbRow>, DbError> {
                if tokio::runtime::Handle::try_current().is_ok() {
                    self.saw_tokio_optional.store(true, Ordering::SeqCst);
                }
                self.inner.query_optional(sql, params)
            }

            fn as_any(&self) -> &dyn std::any::Any {
                self
            }

            fn transaction(
                &self,
                f: &mut dyn FnMut(&dyn TransactionOps) -> Result<(), DbError>,
            ) -> Result<(), DbError> {
                self.inner.transaction(f)
            }
        }

        cx.executor().allow_parking();
        let handle = cx.update(|cx| {
            gpui_tokio::init(cx);
            gpui_tokio::Tokio::handle(cx)
        });
        let loop_ = Arc::new(MetacognitionLoop::new(Arc::new(tokio::sync::RwLock::new(
            hkask_regulation::RegulationLedger::default(),
        ))));
        let driver = Arc::new(TokioThreadCheckDriver {
            inner: SqliteDriver::in_memory_driver(),
            saw_tokio_query: AtomicBool::new(false),
            saw_tokio_optional: AtomicBool::new(false),
        });
        let store = Arc::new(BaselineSnapshotStore::with_driver(driver.clone(), 100));
        store
            .append(&InferenceSnapshot {
                observed_at: chrono::DateTime::from_timestamp(0, 0)
                    .expect("timestamp")
                    .with_timezone(&chrono::Utc),
                in_flight: 1,
                max_concurrency: 10,
                recent_timeout_count: 0,
                circuit_state: InferenceCircuitState::Closed,
            })
            .expect("first snapshot");
        store
            .append(&InferenceSnapshot {
                observed_at: chrono::DateTime::from_timestamp(60, 0)
                    .expect("timestamp")
                    .with_timezone(&chrono::Utc),
                in_flight: 10,
                max_concurrency: 10,
                recent_timeout_count: 1,
                circuit_state: InferenceCircuitState::Closed,
            })
            .expect("second snapshot");
        let slot = Arc::new(BaselineSummarySlot::new());
        slot.set_store(store);

        // No board attached — offload must work independently of `board`.
        let provider = BridgeMetacognitionProvider::new(loop_)
            .with_executor(cx.background_executor.clone())
            .with_tokio_handle(handle)
            .with_baseline_summary_source(slot);

        let snapshot = provider
            .health_snapshot()
            .await
            .expect("offloaded health snapshot");
        assert_eq!(
            snapshot.baseline_window,
            Some(BaselineWindowStatus::collecting(
                2,
                Some("1970-01-01T00:00:00+00:00".to_string()),
                Some("1970-01-01T00:01:00+00:00".to_string()),
            ))
        );
        assert!(
            driver.saw_tokio_optional.load(Ordering::SeqCst),
            "health_snapshot baseline_window probe must execute inside Tokio's blocking pool"
        );

        let analysis = provider
            .baseline_analysis()
            .await
            .expect("offloaded baseline analysis");
        assert!(matches!(
            analysis,
            BaselineAnalysis::Ready {
                coverage: BaselineCoverageStatus {
                    scored_windows: 1,
                    missing_windows: 1,
                    timeout_transition_count: 1,
                    saturation_snapshot_count: 1,
                    ..
                },
                ..
            }
        ));
        assert!(
            driver.saw_tokio_query.load(Ordering::SeqCst),
            "baseline_analysis scan must execute inside Tokio's blocking pool"
        );
    }
}

impl agent::MetacognitionProvider for BridgeMetacognitionProvider {
    fn health_snapshot(&self) -> Task<Option<MetacognitionSnapshot>> {
        // `last_snapshot_blocking` uses a parking_lot RwLock read — in-memory
        // only, no I/O. SQLCipher probes (`memory_health`, `baseline_summary`)
        // offload to Tokio's blocking pool when `tokio_handle` is attached so
        // neither the UI thread nor GPUI's cooperative `BackgroundExecutor`
        // stalls on SQLite I/O; the board IPC read runs asynchronously on the
        // background executor.
        let regulation_enabled = self.regulation_enabled;
        // Declared human doors for Manual/Prompted stages (Fermi
        // STAGE_ACTIONS) are configuration, not tick-dependent.
        let declared_doors: Vec<DeclaredDoor> = self
            .loop_
            .stage_actions()
            .all_doors()
            .into_iter()
            .map(|(trigger, stage, tools)| DeclaredDoor {
                trigger: trigger.as_str().to_string(),
                stage,
                tools,
            })
            .collect();
        let mut snapshot = if let Some(s) = self.loop_.last_snapshot_blocking() {
            MetacognitionSnapshot {
                regulation_enabled: Some(regulation_enabled),
                escalation_count: Some(s.escalation_count),
                // Absent until the board read below resolves (or fails):
                // unknown, never a fabricated zero.
                pending_escalations: None,
                critical_alerts: Some(s.critical_alerts),
                variety_deficit: Some(s.variety_deficit),
                editor_store_degraded: None,
                // Alert log cap status is an observation for backlog review;
                // the in-memory log self-evicts. This is not authorization
                // to clear it as part of gemba-walk.
                alert_log_count: Some(s.ledger_health.alert_log_count),
                alert_log_cap: Some(s.ledger_health.alert_log_cap),
                alert_log_approaching_cap: Some(s.ledger_health.alert_log_approaching_cap),
                loop_reading: Some(s.loop_view.reading.to_string()),
                loop_cycles: Some(s.regulation_health.total_cycles),
                // Delivery and outcome are separate measurements. `None`
                // outcome coverage means no outcome evidence, never 0%.
                delivery_coverage: s.delivery_coverage,
                outcome_coverage: s.outcome_coverage,
                outcome_pending: Some(s.outcome_pending),
                outcome_not_applicable: Some(s.outcome_not_applicable),
                outcome_unknown: Some(s.outcome_unknown),
                // Native-first drift reading: `None` when the window is
                // empty — consumers render "not available"/"unavailable",
                // never a fabricated 0%.
                native_first_rate: s.native_first_rate.map(|(rate, _)| rate),
                native_first_samples: s.native_first_rate.map(|(_, samples)| samples),
                declared_doors,
                inference_forecast: s.inference_forecast.as_ref().map(map_inference_forecast),
                baseline_window: None,
                sensor_coverage: Some(map_sensor_coverage(&s.sensor_coverage)),
                neurosymbolic_summary: (s.neurosymbolic_summary.total > 0).then_some(
                    NeurosymbolicStatusSummary {
                        total: s.neurosymbolic_summary.total,
                        passed: s.neurosymbolic_summary.passed,
                        failed: s.neurosymbolic_summary.failed,
                        translation_gaps: s.neurosymbolic_summary.translation_gaps,
                        shortcut_risks: s.neurosymbolic_summary.shortcut_risks,
                    },
                ),
                execution_cost_summary: (s.turn_cost_summary.turns_recorded > 0).then_some(
                    ExecutionCostStatusSummary {
                        turns_recorded: s.turn_cost_summary.turns_recorded,
                        usage_reported_turns: s.turn_cost_summary.usage_reported_turns,
                        total_input_tokens: s.turn_cost_summary.total_input_tokens,
                        total_output_tokens: s.turn_cost_summary.total_output_tokens,
                        total_cache_read_tokens: s.turn_cost_summary.total_cache_read_tokens,
                        total_cache_creation_tokens: s
                            .turn_cost_summary
                            .total_cache_creation_tokens,
                        total_duration_ms: s.turn_cost_summary.total_duration_ms,
                        total_tool_calls: s.turn_cost_summary.total_tool_calls,
                        total_tool_failures: s.turn_cost_summary.total_tool_failures,
                        total_retry_warnings: s.turn_cost_summary.total_retry_warnings,
                        total_retry_refusals: s.turn_cost_summary.total_retry_refusals,
                        median_tokens: s.turn_cost_summary.median_tokens,
                        median_duration_ms: s.turn_cost_summary.median_duration_ms,
                        median_rework_events: s.turn_cost_summary.median_rework_events,
                        latest_tokens_ratio: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .and_then(|r| r.tokens_ratio),
                        latest_duration_ratio: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .and_then(|r| r.duration_ratio),
                        latest_rework_ratio: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .and_then(|r| r.rework_ratio),
                        latest_rework_above_zero_baseline: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .and_then(|r| r.rework_above_zero_baseline),
                        latest_action_dimensions: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .map_or(0, |r| r.action_dimensions),
                        latest_equal_weight_action: s
                            .turn_cost_summary
                            .latest_baseline_ratios
                            .as_ref()
                            .and_then(|r| r.equal_weight_action),
                    },
                ),
            }
        } else {
            // The mode, declared doors, editor-store health, baseline window,
            // and review backlog are facts even before the first tick (or when
            // regulation is disabled).
            MetacognitionSnapshot {
                regulation_enabled: Some(regulation_enabled),
                declared_doors,
                ..Default::default()
            }
        };

        let memory_port = self.memory_port.clone();
        let baseline_summary = self.baseline_summary.clone();
        let Some(executor) = self.executor.clone() else {
            snapshot.editor_store_degraded = memory_port
                .as_ref()
                .map(|port| port.memory_health().is_degraded());
            snapshot.baseline_window = baseline_summary.as_deref().map(read_baseline_window);
            return Task::ready(Some(snapshot));
        };
        let board = self.board.clone();
        let tokio_handle = self.tokio_handle.clone();
        executor.spawn(async move {
            // Editor-process memory-health probe (`editor_store` scope),
            // distinct from the Curator MCP child's `curator_ping`. Computed
            // unconditionally so an outage is visible even before the first
            // tick or when regulation is disabled.
            if let Some(handle) = tokio_handle {
                match handle
                    .spawn_blocking(move || {
                        let degraded = memory_port
                            .as_ref()
                            .map(|port| port.memory_health().is_degraded());
                        let baseline_window = baseline_summary.as_deref().map(read_baseline_window);
                        (degraded, baseline_window)
                    })
                    .await
                {
                    Ok((degraded, baseline_window)) => {
                        snapshot.editor_store_degraded = degraded;
                        snapshot.baseline_window = baseline_window;
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "reg.alert",
                            %error,
                            "SQLCipher health probe task failed; editor_store_degraded and baseline_window unknown"
                        );
                    }
                }
            } else {
                snapshot.editor_store_degraded = memory_port
                    .as_ref()
                    .map(|port| port.memory_health().is_degraded());
                snapshot.baseline_window = baseline_summary.as_deref().map(read_baseline_window);
            }
            // The board count is independent of the regulation snapshot:
            // an empty/disabled loop must still report its review backlog.
            if let Some(board) = board {
                match board.awaiting_review_count().await {
                    Ok(count) => snapshot.pending_escalations = Some(count),
                    Err(error) => tracing::warn!(target: "reg.alert", %error,
                        "Gemba walk board count not delivered; awaiting-review count unknown"),
                }
            }
            Some(snapshot)
        })
    }

    fn baseline_analysis(&self) -> Task<Option<BaselineAnalysis>> {
        let Some(slot) = self.baseline_summary.clone() else {
            return Task::ready(None);
        };
        let Some(executor) = self.executor.clone() else {
            return Task::ready(Some(read_baseline_analysis(&slot)));
        };
        if let Some(handle) = self.tokio_handle.clone() {
            return executor.spawn(async move {
                match handle
                    .spawn_blocking(move || read_baseline_analysis(&slot))
                    .await
                {
                    Ok(analysis) => Some(analysis),
                    Err(error) => {
                        tracing::warn!(
                            target: "reg.alert",
                            %error,
                            "baseline analysis blocking task failed"
                        );
                        Some(BaselineAnalysis::Unavailable(format!(
                            "baseline analysis task failed: {error}"
                        )))
                    }
                }
            });
        }
        executor.spawn(async move { Some(read_baseline_analysis(&slot)) })
    }
}
