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

/// Adapter that implements `agent::MetacognitionProvider` over a
/// `MetacognitionLoop`.
pub struct BridgeMetacognitionProvider {
    loop_: Arc<MetacognitionLoop>,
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
        Arc<crate::algedonic_board::BoardAlertEscalationSink>,
        gpui::BackgroundExecutor,
    )>,
}

impl BridgeMetacognitionProvider {
    pub fn new(loop_: Arc<MetacognitionLoop>) -> Self {
        Self {
            loop_,
            memory_port: None,
            board: None,
        }
    }

    /// Attach the governed board reader (composition root, deferred task).
    pub fn with_board(
        mut self,
        board: Arc<crate::algedonic_board::BoardAlertEscalationSink>,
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
}

impl agent::MetacognitionProvider for BridgeMetacognitionProvider {
    fn health_snapshot_json(&self) -> Task<Option<serde_json::Value>> {
        // `last_snapshot_blocking` uses a parking_lot RwLock read — it parks
        // the thread briefly if the metacognition loop is mid-write, then
        // returns. Safe to call synchronously from `Task::ready`.
        let result = self.loop_.last_snapshot_blocking().map(|s| {
            let mut snapshot = json!({
                "timestamp": s.timestamp.to_rfc3339(),
                "variety_deficit": s.variety_deficit,
                "critical_alerts": s.critical_alerts,
                "regulation_acceptance_rate": serde_json::Value::Null,
                "escalation_count": s.escalation_count,
                // Advisory inference-health forecast (null when the sensor is
                // disabled or has not produced a forecast yet).
                "inference_forecast": s.inference_forecast,
                "healthy": s.ledger_health.healthy,
                "total_cycles": s.regulation_health.total_cycles,
                // Alert log cap status is an observation for backlog review;
                // the in-memory log self-evicts. This is not authorization to
                // clear it as part of algedonic-review.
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
            });
            // Merge the editor-process memory-health section. The
            // `editor_store` scope distinguishes it from the Curator MCP
            // child's own store readiness (`curator_ping`). A degraded
            // editor store surfaces as `editor_store.degraded: true`.
            if let Some(ref port) = self.memory_port {
                snapshot["editor_store"] = port.memory_health_json();
            }
            snapshot["pending_escalations"] = serde_json::Value::Null;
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
        let Some((board, executor)) = self.board.as_ref() else {
            return Task::ready(result);
        };
        let board = board.clone();
        executor.spawn(async move {
            let mut snapshot = result?;
            match board.awaiting_review_count().await {
                Ok(count) => snapshot["pending_escalations"] = json!(count),
                Err(error) => tracing::warn!(target: "reg.alert", %error,
                    "Algedonic board count not delivered; awaiting-review count unknown"),
            }
            Some(snapshot)
        })
    }
}
