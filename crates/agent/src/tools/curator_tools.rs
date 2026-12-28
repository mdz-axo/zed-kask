//! Curator tools — regulatory surface tools for the Curator agent.
//!
//! The read-only status tool joins the canonical built-in toolset on every
//! native session. Action tools remain restricted to Curator threads:
//! - `curator_status`: the shared read-only view of the host's metacognition
//!   provider (native and Curator sessions use this same built-in tool)
//! - `curator_directive`: issue directives to the cybernetics regulation loop
//!
//! The tools use process-global hooks (`MetacognitionProvider`,
//! `CuratorDirectiveSink`) that the composition root injects at startup.
//! When a hook is not set, the tool returns "not available".

use std::sync::Arc;

use agent_client_protocol::v2::schema as acp;
use gpui::{App, Task};
use hkask_types::process_global::ProcessGlobal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ui::SharedString;

use crate::{AgentTool, ToolCallEventStream, ToolInput, ToolPermissionContext};

/// Read the user's current Curator interaction mode for action authority.
///
/// The prompt surface reads the same setting per thread. Action tools read it
/// per call so a changed level applies to the next operation without a
/// reconnect or a second policy source.
fn current_interaction_mode(cx: &App) -> settings::CuratorInteractionMode {
    cx.global::<settings::SettingsStore>()
        .merged_settings()
        .kask
        .as_ref()
        .and_then(|kask| kask.curator.as_ref())
        .and_then(|curator| curator.interaction_mode)
        .unwrap_or_default()
}

// ── MetacognitionProvider trait ─────────────────────────────────────────────

/// Typed health snapshot delivered across the in-process
/// [`MetacognitionProvider`] seam.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetacognitionSnapshot {
    pub regulation_enabled: Option<bool>,
    pub escalation_count: Option<usize>,
    pub pending_escalations: Option<usize>,
    pub critical_alerts: Option<usize>,
    pub variety_deficit: Option<u64>,
    pub editor_store_degraded: Option<bool>,
    pub alert_log_count: Option<usize>,
    pub alert_log_cap: Option<usize>,
    pub alert_log_approaching_cap: Option<bool>,
    pub loop_reading: Option<String>,
    pub loop_cycles: Option<u64>,
    pub delivery_coverage: Option<f64>,
    pub outcome_coverage: Option<f64>,
    pub outcome_pending: Option<u64>,
    pub outcome_not_applicable: Option<u64>,
    pub outcome_unknown: Option<u64>,
    pub native_first_rate: Option<f64>,
    pub native_first_samples: Option<u64>,
    pub declared_doors: Vec<DeclaredDoor>,
    pub inference_forecast: Option<InferenceForecastStatus>,
    pub baseline_window: Option<BaselineWindowStatus>,
    pub sensor_coverage: Option<SensorCoverageStatus>,
    pub neurosymbolic_summary: Option<NeurosymbolicStatusSummary>,
    pub execution_cost_summary: Option<ExecutionCostStatusSummary>,
}

/// Summary of rolling turn execution costs (raw orthogonal vector plus
/// derived dimensionless baseline ratios for the latest turn).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ExecutionCostStatusSummary {
    pub turns_recorded: usize,
    pub usage_reported_turns: usize,
    pub total_input_tokens: u64,
    pub total_output_tokens: u64,
    pub total_cache_read_tokens: u64,
    pub total_cache_creation_tokens: u64,
    pub total_duration_ms: u64,
    pub total_tool_calls: u64,
    pub total_tool_failures: u64,
    pub total_retry_warnings: u64,
    pub total_retry_refusals: u64,
    pub median_tokens: Option<u64>,
    pub median_duration_ms: Option<u64>,
    pub median_rework_events: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_tokens_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_duration_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_rework_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_rework_above_zero_baseline: Option<u64>,
    #[serde(default)]
    pub latest_action_dimensions: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_equal_weight_action: Option<f64>,
}

/// Rolling neuro-symbolic oracle receipt summary surfaced in `curator_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeurosymbolicStatusSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub translation_gaps: usize,
    pub shortcut_risks: usize,
}

/// On-demand E4 baseline coverage/climatology readback delivered across
/// [`MetacognitionProvider::baseline_analysis`].
#[derive(Debug, Clone, PartialEq)]
pub enum BaselineAnalysis {
    /// Recorder has not opened the baseline store yet.
    Pending,
    /// Stored snapshots were analyzed into coverage and provisional climatology.
    Ready {
        coverage: BaselineCoverageStatus,
        climatology: BaselineClimatologyStatus,
    },
    /// Recorder is configured but could not read or analyze stored snapshots.
    Unavailable(String),
}

/// Provider for curator metacognition state.
///
/// Implemented by the composition root over `hkask_regulation::MetacognitionLoop`.
/// When not set, curator tools return "not available".
pub trait MetacognitionProvider: Send + Sync {
    /// Get the latest health snapshot.
    fn health_snapshot(&self) -> Task<Option<MetacognitionSnapshot>>;

    /// On-demand E4 baseline coverage/climatology. Kept off
    /// `health_snapshot` so routine session-state reads do not scan the
    /// baseline table. Default: no analysis available.
    fn baseline_analysis(&self) -> Task<Option<BaselineAnalysis>> {
        Task::ready(None)
    }
}

/// Set the metacognition provider (composition root). The provider is a
/// dependency of the turn-hook pipeline's `RegulationStateHook` and of the
/// `curator_status` tool.
///
/// Re-settable — later calls replace the previous provider.
pub fn set_metacognition_provider(provider: Option<Arc<dyn MetacognitionProvider>>) {
    crate::turn_hooks::update_dependencies(|deps| deps.metacognition_provider = provider);
}

pub(crate) fn metacognition_provider() -> Option<Arc<dyn MetacognitionProvider>> {
    crate::turn_hooks::dependencies().metacognition_provider
}

// ── Curator Status Tool ─────────────────────────────────────────────────────

/// Check the Curator's regulatory system health from the editor process.
///
/// Returns the current variety counters, regulation effectiveness, escalation
/// count, critical alerts, and the editor's in-process memory-store health
/// (`editor_store_degraded`). The Curator MCP child's store readiness is a
/// different probe, exposed by `curator_ping`. When the regulation system is
/// not wired, returns "not available".
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Clone, Copy, Default)]
pub struct CuratorStatusTool;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub struct CuratorStatusInput {
    /// When true, include the per-domain variety deficit in the response.
    #[serde(default)]
    pub include_variety: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InferenceForecastStatus {
    pub horizon_secs: u64,
    pub timeout_probability: f64,
    pub saturation_probability: f64,
    pub confidence: f64,
    pub basis: ForecastBasisStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForecastBasisStatus {
    pub sample_count: u64,
    pub calibrated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaselineCoverageStatus {
    pub timeout_transition_count: u64,
    pub saturation_snapshot_count: u64,
    #[serde(default)]
    pub largest_observation_gap_secs: Option<u64>,
    pub scored_windows: u64,
    pub missing_windows: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineEventClimatologyStatus {
    pub event_count: u64,
    #[serde(default)]
    pub event_rate: Option<f64>,
    #[serde(default)]
    pub brier_reference: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineClimatologyStatus {
    pub horizon_secs: u64,
    #[serde(default)]
    pub provisional: bool,
    pub timeout: BaselineEventClimatologyStatus,
    pub saturation: BaselineEventClimatologyStatus,
}

/// E4 baseline observation window readback. Variants represent the four
/// valid states: `Pending` (recorder not opened yet), `Empty`, `Collecting`,
/// or `Unavailable` (configured but unreadable). The window is evidence for a
/// later calibration gate; it never enables the forecast sensor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BaselineWindowStatus {
    Pending,
    Empty {
        #[serde(default)]
        snapshot_count: u64,
    },
    Collecting {
        snapshot_count: u64,
        #[serde(default)]
        first_observed_at: Option<String>,
        #[serde(default)]
        last_observed_at: Option<String>,
    },
    Unavailable {
        error: String,
    },
}

impl BaselineWindowStatus {
    #[must_use]
    pub fn pending() -> Self {
        Self::Pending
    }

    #[must_use]
    pub fn empty() -> Self {
        Self::Empty { snapshot_count: 0 }
    }

    #[must_use]
    pub fn collecting(
        snapshot_count: u64,
        first_observed_at: Option<String>,
        last_observed_at: Option<String>,
    ) -> Self {
        Self::Collecting {
            snapshot_count,
            first_observed_at,
            last_observed_at,
        }
    }

    #[must_use]
    pub fn unavailable(error: impl Into<String>) -> Self {
        Self::Unavailable {
            error: error.into(),
        }
    }

    fn render(&self) -> String {
        match self {
            Self::Pending => "not available (recorder initializing)".to_string(),
            Self::Empty { .. } => "empty (recorder configured, 0 snapshots)".to_string(),
            Self::Collecting {
                snapshot_count,
                first_observed_at,
                last_observed_at,
            } => match (first_observed_at.as_deref(), last_observed_at.as_deref()) {
                (Some(first), Some(last)) => {
                    format!("{snapshot_count} snapshots, {first} → {last}")
                }
                _ => format!("{snapshot_count} snapshots, observed-time bounds unavailable"),
            },
            Self::Unavailable { error } => format!("unavailable — {error}"),
        }
    }
}

impl BaselineCoverageStatus {
    fn render(&self) -> String {
        let gap = self
            .largest_observation_gap_secs
            .map(|seconds| format!("{seconds}s"))
            .unwrap_or_else(|| "n/a".to_string());
        format!(
            "{} timeout transitions, {} saturation snapshots, largest gap {gap}, {} scored / {} missing horizon windows",
            self.timeout_transition_count,
            self.saturation_snapshot_count,
            self.scored_windows,
            self.missing_windows,
        )
    }
}

fn render_climatology_event(name: &str, event: &BaselineEventClimatologyStatus) -> String {
    match (event.event_rate, event.brier_reference) {
        (Some(rate), Some(brier)) => format!(
            "{name} p={rate:.4} (Brier ref {brier:.4}, {} events)",
            event.event_count
        ),
        _ => format!("{name}: no scored windows"),
    }
}

impl BaselineClimatologyStatus {
    fn render(&self) -> String {
        let label = if self.provisional {
            "provisional in-sample"
        } else {
            "sealed"
        };
        format!(
            "{}s {label}: {}; {}",
            self.horizon_secs,
            render_climatology_event("timeout", &self.timeout),
            render_climatology_event("saturation", &self.saturation),
        )
    }
}

/// Per-metric sensor coverage from the metacognition snapshot. `measured`
/// includes healthy zeros; `no_data` is a legitimate quiet channel;
/// `unavailable` is a configured source that could not be read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SensorCoverageStatus {
    #[serde(default)]
    pub measured: Vec<String>,
    #[serde(default)]
    pub no_data: Vec<UnobservedMetricStatus>,
    #[serde(default)]
    pub unavailable: Vec<String>,
}

/// One quiet metric carried in `CuratorStatusOutput`, mirroring the regulation
/// crate's `UnobservedMetric`. `reason` is `None` only when deserializing a
/// saved tool output written before reasons were carried; the line then names
/// the metric without asserting a cause it does not know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnobservedMetricStatus {
    #[serde(default)]
    pub metric: String,
    #[serde(default)]
    pub reason: Option<String>,
}

impl SensorCoverageStatus {
    fn is_partial(&self) -> bool {
        !self.measured.is_empty() && !self.no_data.is_empty()
    }

    fn all_quiet(&self) -> bool {
        self.measured.is_empty() && !self.no_data.is_empty() && self.unavailable.is_empty()
    }

    fn is_fully_measured(&self) -> bool {
        !self.measured.is_empty() && self.no_data.is_empty() && self.unavailable.is_empty()
    }

    fn render(&self) -> String {
        let mut parts = Vec::new();
        if !self.measured.is_empty() {
            parts.push(format!("measured: {}", self.measured.join(", ")));
        }
        if !self.no_data.is_empty() {
            let quiet = self
                .no_data
                .iter()
                .map(|entry| match entry.reason.as_deref() {
                    Some(reason) => format!("{} ({reason})", entry.metric),
                    None => entry.metric.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("no data: {quiet}"));
        }
        if !self.unavailable.is_empty() {
            parts.push(format!("unavailable: {}", self.unavailable.join(", ")));
        }
        if parts.is_empty() {
            return "no sensors registered".to_string();
        }
        let detail = parts.join("; ");
        if !self.unavailable.is_empty() {
            format!("degraded — {detail}")
        } else if self.is_partial() {
            format!("partly observed — {detail}")
        } else if self.all_quiet() {
            format!("no current measurements — {detail}")
        } else {
            format!("fully observed — {detail}")
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CuratorStatusOutput {
    pub status: String,
    /// Alerts the metacognition loop raised in its most recent cycle only.
    pub escalation_count: Option<usize>,
    /// Cards on the Gemba walk board not yet Done. `None` when the
    /// governed board reader cannot deliver a count — unknown, never 0.
    #[serde(default)]
    pub pending_escalations: Option<usize>,
    pub critical_alerts: Option<usize>,
    /// Per-domain variety deficit (gap from set-point, not a raw counter).
    /// Renamed from `variety_counters` — the value is a deficit, and calling
    /// it a "counter" misled operators into reading it as variety tracked.
    pub variety_deficit: Option<Vec<(String, u64)>>,
    /// `true` when the editor process's `RealMemoryPort` store in
    /// `agents/curator/curator.db` is down or partially down — the editor is
    /// running without durable memory until the self-healing re-open
    /// succeeds. `None` when the editor memory probe isn't wired (pre-login
    /// or upstream Zed). This is editor-store health, not the Curator MCP
    /// child's store readiness (`curator_ping`).
    pub editor_store_degraded: Option<bool>,
    /// Number of alerts currently in the in-memory algedonic log.
    /// `None` when the metacognition provider isn't wired.
    pub alert_log_count: Option<usize>,
    /// The configured cap for the in-memory algedonic log.
    /// `None` when the metacognition provider isn't wired.
    pub alert_log_cap: Option<usize>,
    /// `true` when the alert log is ≥ 80% of its cap. The operator may
    /// review the backlog before older entries self-evict; this is not an
    /// instruction to clear the in-memory log. `None` when the provider
    /// isn't wired.
    pub alert_log_approaching_cap: Option<bool>,
    /// Trust/absence assembly verdict (Fermi `LoopView.reading`). Distinguishes
    /// wiring-closed (wired but never ticked) from turning (running and
    /// verified) from broken (running but failing) from unobserved (can't
    /// tell). `None` when the metacognition provider isn't wired.
    pub loop_reading: Option<String>,
    /// Whether `kask.curator.always_on` started regulation ticking. `None`
    /// when the metacognition provider isn't wired; `false` is an explicit
    /// operator-disabled mode, not a loop failure.
    #[serde(default)]
    pub regulation_enabled: Option<bool>,
    /// Total regulation cycles the ledger has recorded this process — the
    /// loop's own liveness evidence (one `record_cycle` per
    /// cybernetics tick). Rendered as "Loop Cycles" so the operator can
    /// see the loop turning behind an `unobserved` impact reading. `None`
    /// when the metacognition provider isn't wired.
    pub loop_cycles: Option<u64>,
    /// Latest cycle's retained-disposition fraction. `None` when the
    /// provider isn't wired or no cycle has completed. Delivery only.
    #[serde(default)]
    pub delivery_coverage: Option<f64>,
    /// Cumulative verified fraction of the intervention surface,
    /// snapshotted at the latest cycle. `None` when no verified/failed
    /// outcome has been observed — unknown, never a fabricated 0%.
    #[serde(default)]
    pub outcome_coverage: Option<f64>,
    /// Retained interventions awaiting an outcome observation. `None` when
    /// the provider isn't wired or no cycle has completed.
    #[serde(default)]
    pub outcome_pending: Option<u64>,
    /// Dispositions with no outcome path (Notify). `None` when the provider
    /// isn't wired or no cycle has completed.
    #[serde(default)]
    pub outcome_not_applicable: Option<u64>,
    /// Interventions whose outcome became unobservable. `None` when the
    /// provider isn't wired or no cycle has completed.
    #[serde(default)]
    pub outcome_unknown: Option<u64>,
    /// Rolling native-first rate: the fraction of completed substantive
    /// agent turns (user prompt ≥ 20 words) that used zero kask
    /// instruments — no context-server tool call and none of `lisp_eval` /
    /// `render_template` / `skill`. The drift reading the native-first-rate
    /// sensor feeds the regulation loop. `None` when no substantive turn
    /// has been recorded — no data, never a fabricated 0.0.
    pub native_first_rate: Option<f64>,
    /// Sample count behind `native_first_rate` — the rolling window's
    /// substantive-turn count. `None` alongside a `None` rate.
    pub native_first_samples: Option<u64>,
    /// Declared human doors for `Manual`/`Prompted` regulation stages
    /// (Fermi `STAGE_ACTIONS`). Each entry is a `(trigger, stage, tools)` tuple.
    /// Empty when the metacognition provider isn't wired or no doors are
    /// registered.
    pub declared_doors: Vec<DeclaredDoor>,
    /// Advisory inference-health forecast. `None` when the sensor is disabled
    /// or has not produced a forecast; never an actuator.
    #[serde(default)]
    pub inference_forecast: Option<InferenceForecastStatus>,
    /// E4 baseline observation window. `None` when the status provider has no
    /// baseline slot; `pending` while the editor opens the store; `empty` or
    /// `collecting` when readable; `unavailable` when configured but broken.
    #[serde(default)]
    pub baseline_window: Option<BaselineWindowStatus>,
    /// On-demand E4 baseline coverage. `None` when analysis was not requested
    /// or the provider has no baseline slot. The full scan is deliberately
    /// separate from routine session-state snapshots.
    #[serde(default)]
    pub baseline_coverage: Option<BaselineCoverageStatus>,
    /// On-demand provisional E4 baseline climatology (in-sample reference).
    #[serde(default)]
    pub baseline_climatology: Option<BaselineClimatologyStatus>,
    /// Error from the on-demand baseline analysis, when it could not be read.
    #[serde(default)]
    pub baseline_analysis_error: Option<String>,
    /// Per-metric sense coverage behind `loop_reading`. `None` when the
    /// metacognition provider isn't wired or no cycle has completed.
    #[serde(default)]
    pub sensor_coverage: Option<SensorCoverageStatus>,
    /// Rolling neuro-symbolic oracle receipt summary (`onto_anchor`,
    /// `lisp_eval`, `lean_check`). `None` when no receipts have been recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neurosymbolic_summary: Option<NeurosymbolicStatusSummary>,
    /// Rolling turn execution-cost summary (tokens, wall-clock duration, rework
    /// counters, and dimensionless baseline action ratio). `None` when no turns
    /// have been recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_cost_summary: Option<ExecutionCostStatusSummary>,
}

/// A declared human door for a `Manual`/`Prompted` regulation stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredDoor {
    pub trigger: String,
    pub stage: String,
    pub tools: Vec<String>,
}

pub(crate) fn valid_unit_rate(rate: Option<f64>) -> Option<f64> {
    rate.filter(|rate| (0.0..=1.0).contains(rate))
}

fn unpack_baseline_analysis(
    analysis: Option<BaselineAnalysis>,
) -> (
    Option<BaselineCoverageStatus>,
    Option<BaselineClimatologyStatus>,
    Option<String>,
) {
    match analysis {
        None | Some(BaselineAnalysis::Pending) => (None, None, None),
        Some(BaselineAnalysis::Ready {
            coverage,
            climatology,
        }) => (Some(coverage), Some(climatology), None),
        Some(BaselineAnalysis::Unavailable(error)) => (None, None, Some(error)),
    }
}

fn status_output_from_snapshot(
    snapshot: MetacognitionSnapshot,
    analysis: Option<BaselineAnalysis>,
    include_variety: bool,
) -> CuratorStatusOutput {
    let (baseline_coverage, baseline_climatology, baseline_analysis_error) =
        unpack_baseline_analysis(analysis);
    let delivery_coverage = valid_unit_rate(snapshot.delivery_coverage);
    let outcome_coverage = valid_unit_rate(snapshot.outcome_coverage);
    let native_first_rate = valid_unit_rate(snapshot.native_first_rate);
    // The status line never promotes an available snapshot into a
    // healthy loop reading; the named observations remain authoritative.
    let status = status_line(
        snapshot.regulation_enabled,
        snapshot.editor_store_degraded,
        snapshot.loop_reading.as_deref(),
        snapshot.sensor_coverage.as_ref(),
        snapshot.alert_log_approaching_cap,
    );
    CuratorStatusOutput {
        status,
        escalation_count: snapshot.escalation_count,
        pending_escalations: snapshot.pending_escalations,
        critical_alerts: snapshot.critical_alerts,
        variety_deficit: if include_variety {
            snapshot
                .variety_deficit
                .map(|d| vec![("overall".to_string(), d)])
        } else {
            None
        },
        editor_store_degraded: snapshot.editor_store_degraded,
        alert_log_count: snapshot.alert_log_count,
        alert_log_cap: snapshot.alert_log_cap,
        alert_log_approaching_cap: snapshot.alert_log_approaching_cap,
        loop_reading: snapshot.loop_reading,
        regulation_enabled: snapshot.regulation_enabled,
        loop_cycles: snapshot.loop_cycles,
        delivery_coverage,
        outcome_coverage,
        outcome_pending: snapshot.outcome_pending,
        outcome_not_applicable: snapshot.outcome_not_applicable,
        outcome_unknown: snapshot.outcome_unknown,
        native_first_rate,
        native_first_samples: native_first_rate.and(snapshot.native_first_samples),
        declared_doors: snapshot.declared_doors,
        inference_forecast: snapshot.inference_forecast,
        baseline_window: snapshot.baseline_window,
        baseline_coverage,
        baseline_climatology,
        baseline_analysis_error,
        sensor_coverage: snapshot.sensor_coverage,
        neurosymbolic_summary: snapshot.neurosymbolic_summary,
        execution_cost_summary: snapshot.execution_cost_summary,
    }
}

fn status_line(
    regulation_enabled: Option<bool>,
    editor_store_degraded: Option<bool>,
    loop_reading: Option<&str>,
    sensor_coverage: Option<&SensorCoverageStatus>,
    alert_log_approaching_cap: Option<bool>,
) -> String {
    if regulation_enabled == Some(false) {
        return "disabled (Curator regulation off; kask.curator.always_on=false)".to_string();
    }
    if let Some(reading @ ("broken" | "wiring-closed")) = loop_reading {
        return format!("degraded (regulation loop {reading})");
    }
    if editor_store_degraded == Some(true) {
        "degraded (editor memory store unreadable, unwritable, or structurally damaged)".to_string()
    } else if loop_reading == Some("strained") {
        "strained (loop turning; active deviations dispositioned; impact unverified)".to_string()
    } else if loop_reading == Some("homeostatic") {
        if editor_store_degraded.is_none() {
            return "partial (loop turning; homeostasis observed; editor-store health not monitored)"
                .to_string();
        }
        // `Homeostatic` implies liveness `Live` and a met demand on the
        // latest cycle. Partial coverage qualifies the observation rather
        // than promoting it to full health: measured signals met demand;
        // the quiet metrics are named on the coverage line.
        match sensor_coverage {
            Some(coverage) if coverage.is_partial() => {
                "partial (loop turning; partly observed — demand met on measured signals; impact unverified)"
                    .to_string()
            }
            Some(coverage) if coverage.is_fully_measured() => {
                // Impact stays unverified — the only impact producer (the
                // rollout-impact pathway) retired 2026-10-31.
                "healthy (loop turning; homeostasis observed; impact unverified)".to_string()
            }
            Some(_) => {
                "partial (loop turning; sensor coverage incomplete; impact unverified)"
                    .to_string()
            }
            None => "partial (loop turning; sensor coverage unavailable; impact unverified)"
                .to_string(),
        }
    } else if loop_reading == Some("unobserved") {
        // Quiet sensors are not unreadable sensors. `Unavailable` maps to
        // Broken above; here the honest state is that this window produced
        // no measurement (or coverage itself is absent).
        if sensor_coverage.is_some_and(SensorCoverageStatus::all_quiet) {
            "partial (loop reading unobserved — all sensors quiet; no current measurement)"
                .to_string()
        } else {
            "partial (loop reading unobserved — sensor coverage unavailable)".to_string()
        }
    } else if loop_reading.is_none() || editor_store_degraded.is_none() {
        "partial (loop reading or editor-store health not monitored)".to_string()
    } else if alert_log_approaching_cap == Some(true) {
        "snapshot available (in-memory alert log approaching cap; review durable backlog)"
            .to_string()
    } else {
        "snapshot available (inspect health fields)".to_string()
    }
}

#[cfg(test)]
mod status_snapshot_tests {
    use super::*;

    fn unobserved(metric: &str, reason: &str) -> UnobservedMetricStatus {
        UnobservedMetricStatus {
            metric: metric.to_string(),
            reason: Some(reason.to_string()),
        }
    }

    fn fully_measured_coverage() -> SensorCoverageStatus {
        SensorCoverageStatus {
            measured: vec!["variety_deficit".to_string()],
            no_data: Vec::new(),
            unavailable: Vec::new(),
        }
    }

    fn partial_coverage() -> SensorCoverageStatus {
        SensorCoverageStatus {
            measured: vec!["variety_deficit".to_string()],
            no_data: vec![unobserved("tool_reliability", "below_sample_floor")],
            unavailable: Vec::new(),
        }
    }

    #[test]
    fn status_line_never_calls_a_broken_or_unobserved_loop_healthy() {
        assert_eq!(
            status_line(Some(true), Some(false), Some("broken"), None, Some(false)),
            "degraded (regulation loop broken)"
        );
        assert!(status_line(None, None, None, None, None).starts_with("partial"));
        assert!(
            status_line(
                Some(true),
                Some(false),
                Some("unobserved"),
                None,
                Some(false)
            )
            .starts_with("partial")
        );
        assert!(
            status_line(Some(true), Some(false), Some("turning"), None, Some(true))
                .contains("alert log approaching cap")
        );
    }

    /// Healthy homeostasis reads healthy — never "partial", never
    /// "unobserved": the reading means the loop turned, sensed, and met
    /// its cycle's demand, with the unverified-impact caveat stated
    /// rather than hidden (observed live 2026-11-02: the weeks-long
    /// `deviations: 1, advisories_computed: 0` signature was the
    /// conflation this state splits).
    #[test]
    fn status_line_labels_homeostasis_healthy() {
        let line = status_line(
            Some(true),
            Some(false),
            Some("homeostatic"),
            Some(&fully_measured_coverage()),
            Some(false),
        );
        assert!(
            line.starts_with("healthy"),
            "observed homeostasis is healthy; got: {line}"
        );
        assert!(
            line.contains("homeostasis"),
            "the reading names what it observed; got: {line}"
        );
        assert!(
            line.contains("impact unverified"),
            "the caveat is stated, not hidden; got: {line}"
        );
        assert!(
            !line.contains("partial"),
            "an observed healthy loop is not partial; got: {line}"
        );
    }

    /// Mixed coverage is named as partial observation, never promoted to full
    /// health. A measured defect still takes the degraded path.
    #[test]
    fn status_line_partial_coverage_is_not_full_health() {
        let coverage = partial_coverage();
        let line = status_line(
            Some(true),
            Some(false),
            Some("homeostatic"),
            Some(&coverage),
            Some(false),
        );
        let no_coverage = status_line(
            Some(true),
            Some(false),
            Some("homeostatic"),
            None,
            Some(false),
        );
        assert!(no_coverage.starts_with("partial"), "got: {no_coverage}");
        assert!(
            no_coverage.contains("coverage unavailable"),
            "missing coverage must not be promoted to healthy; got: {no_coverage}"
        );
        assert!(line.starts_with("partial"), "got: {line}");
        assert!(line.contains("partly observed"), "got: {line}");
        assert!(!line.starts_with("healthy"), "got: {line}");

        let broken = status_line(
            Some(true),
            Some(false),
            Some("broken"),
            Some(&coverage),
            Some(false),
        );
        assert_eq!(
            broken, "degraded (regulation loop broken)",
            "quiet coverage must not mask a measured defect"
        );
    }

    #[test]
    fn coverage_line_names_why_a_metric_has_no_data() {
        let line = partial_coverage().render();
        assert!(
            line.contains("no data: tool_reliability (below_sample_floor)"),
            "the quiet metric must carry the reason its sensor determined: {line}"
        );
    }

    #[test]
    fn a_reasonless_quiet_metric_is_not_given_an_invented_cause() {
        let coverage = SensorCoverageStatus {
            measured: Vec::new(),
            no_data: vec![UnobservedMetricStatus {
                metric: "tool_reliability".to_string(),
                reason: None,
            }],
            unavailable: Vec::new(),
        };
        let line = coverage.render();
        assert!(line.contains("no data: tool_reliability"), "{line}");
        assert!(
            !line.contains('('),
            "a snapshot without a reason must not be given one: {line}"
        );
    }

    /// An all-quiet window is an absence of measurements, not an unreadable
    /// sensor; the coverage line names the quiet metric.
    #[test]
    fn status_line_quiet_coverage_is_not_called_unreadable() {
        let coverage = SensorCoverageStatus {
            measured: Vec::new(),
            no_data: vec![unobserved("tool_reliability", "no_observations_available")],
            unavailable: Vec::new(),
        };
        let line = status_line(
            Some(true),
            Some(false),
            Some("unobserved"),
            Some(&coverage),
            Some(false),
        );
        assert!(line.contains("all sensors quiet"), "got: {line}");
        assert!(!line.contains("unreadable"), "got: {line}");
        assert_eq!(
            coverage.render(),
            "no current measurements — no data: tool_reliability (no_observations_available)"
        );
    }

    /// An operator-disabled Curator is named as disabled, not as a broken loop.
    #[test]
    fn status_line_names_disabled_mode_without_calling_it_a_failure() {
        let line = status_line(Some(false), None, None, None, None);
        assert!(line.starts_with("disabled"), "got: {line}");
        assert!(line.contains("always_on"), "got: {line}");
        // The operator's setting is the primary fact even if a stale
        // snapshot still carries a prior reading.
        let stale = status_line(
            Some(false),
            Some(false),
            Some("homeostatic"),
            None,
            Some(false),
        );
        assert!(stale.starts_with("disabled"), "got: {stale}");
    }

    /// `unobserved` is the honest can't-tell (the sensor cannot be read)
    /// — the ordinary quiet session reads `homeostatic` instead. It must
    /// never read healthy, and it must not claim homeostasis it cannot
    /// observe.
    #[test]
    fn status_line_labels_unobserved_as_genuinely_unknown() {
        let line = status_line(
            Some(true),
            Some(false),
            Some("unobserved"),
            None,
            Some(false),
        );
        assert!(
            line.starts_with("partial"),
            "never healthy (Goodhart); got: {line}"
        );
        assert!(
            line.contains("coverage unavailable"),
            "an absent coverage surface is not called a healthy observation; got: {line}"
        );
        assert!(
            !line.contains("homeostasis"),
            "an unreadable sensor is not homeostasis; got: {line}"
        );
    }

    /// The status output carries the loop's own cycle count (populated from
    /// `regulation_health.total_cycles` in `BridgeMetacognitionProvider`), so
    /// the operator sees the loop turning behind a `homeostatic` impact
    /// reading.
    #[test]
    fn status_output_carries_the_loops_cycle_count() {
        let coverage = fully_measured_coverage();
        let output = status_output_from_snapshot(
            MetacognitionSnapshot {
                regulation_enabled: Some(true),
                escalation_count: Some(0),
                pending_escalations: Some(6),
                critical_alerts: Some(0),
                editor_store_degraded: Some(false),
                alert_log_count: Some(3),
                alert_log_cap: Some(200),
                alert_log_approaching_cap: Some(false),
                loop_reading: Some("homeostatic".to_string()),
                loop_cycles: Some(720),
                delivery_coverage: Some(1.0),
                outcome_coverage: None,
                outcome_pending: Some(1),
                outcome_not_applicable: Some(0),
                outcome_unknown: Some(0),
                sensor_coverage: Some(coverage),
                ..Default::default()
            },
            None,
            false,
        );
        match language_model::LanguageModelToolResultContent::from(output) {
            language_model::LanguageModelToolResultContent::Text(text) => {
                let text = text.to_string();
                assert!(text.contains("Loop Cycles: 720"), "got: {text}");
                assert!(text.contains("Loop Reading: homeostatic"), "got: {text}");
                assert!(text.contains("Delivery Coverage: 100%"), "got: {text}");
                assert!(
                    text.contains("Outcome Coverage: not available (1 intervention(s) pending)"),
                    "got: {text}"
                );
                assert!(text.contains("Outcome Pending: 1"), "got: {text}");
                assert!(text.contains("Outcome Unknown: 0"), "got: {text}");
                assert!(
                    text.contains("homeostasis observed"),
                    "the loop reading names the observed homeostasis; got: {text}"
                );
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    fn rendered(escalation_count: Option<usize>, pending: Option<usize>) -> String {
        let output = CuratorStatusOutput {
            status: status_line(None, None, None, None, None),
            regulation_enabled: None,
            escalation_count,
            pending_escalations: pending,
            critical_alerts: None,
            variety_deficit: None,
            editor_store_degraded: None,
            alert_log_count: None,
            alert_log_cap: None,
            alert_log_approaching_cap: None,
            loop_reading: None,
            loop_cycles: None,
            delivery_coverage: None,
            outcome_coverage: None,
            outcome_pending: None,
            outcome_not_applicable: None,
            outcome_unknown: None,
            native_first_rate: None,
            native_first_samples: None,
            inference_forecast: None,
            baseline_window: None,
            baseline_coverage: None,
            baseline_climatology: None,
            baseline_analysis_error: None,
            sensor_coverage: None,
            neurosymbolic_summary: None,
            execution_cost_summary: None,
            declared_doors: Vec::new(),
        };
        match language_model::LanguageModelToolResultContent::from(output) {
            language_model::LanguageModelToolResultContent::Text(text) => text.to_string(),
            other => panic!("expected text, got {other:?}"),
        }
    }

    /// The latest-cycle alert count is labelled as such, and the review
    /// board backlog is shown separately; an unreadable board is unknown, never 0
    /// (observed: "Escalations: 1" while 5 awaited review).
    #[test]
    fn status_labels_cycle_alerts_and_review_backlog_separately() {
        let text = rendered(Some(1), Some(5));
        assert!(text.contains("New Alerts (latest cycle): 1\n"));
        assert!(text.contains("Gemba walk Cards Not Done: 5\n"));
        assert!(!text.contains("\nEscalations: "));

        let unknown = rendered(Some(0), None);
        assert!(unknown.contains("Gemba walk Cards Not Done: unknown (board not readable)"));
    }

    /// The status output carries the native-first drift reading — the
    /// fraction of completed substantive turns that used zero kask
    /// instruments — with its sample count, so the operator can watch the
    /// sensor's baseline without waiting for a board escalation.
    #[test]
    fn status_output_carries_native_first_rate_and_samples() {
        assert_eq!(valid_unit_rate(Some(0.62)), Some(0.62));
        assert_eq!(
            valid_unit_rate(Some(1.5)),
            None,
            "out-of-range rates are dropped, not clamped"
        );
        let output = status_output_from_snapshot(
            MetacognitionSnapshot {
                regulation_enabled: Some(true),
                editor_store_degraded: Some(false),
                loop_reading: Some("unobserved".to_string()),
                native_first_rate: Some(0.62),
                native_first_samples: Some(26),
                ..Default::default()
            },
            None,
            false,
        );
        match language_model::LanguageModelToolResultContent::from(output) {
            language_model::LanguageModelToolResultContent::Text(text) => {
                let text = text.to_string();
                assert!(
                    text.contains("Native First Rate: 62% of 26 substantive turns"),
                    "got: {text}"
                );
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    /// An empty native-first window renders as "not available", never as a
    /// measured "0%" — a fabricated zero would read an unmeasured window
    /// as perfect instrument compliance (the `unwrap_or(0)` trap).
    #[test]
    fn status_renders_missing_native_first_as_not_available_never_zero() {
        let text = rendered(None, None);
        assert!(
            text.contains("Native First Rate: not available"),
            "got: {text}"
        );
        assert!(
            !text.contains("Native First Rate: 0%"),
            "no fabricated compliance; got: {text}"
        );
    }

    #[test]
    fn status_output_carries_advisory_forecast() {
        let output = CuratorStatusOutput {
            status: status_line(
                Some(true),
                Some(false),
                Some("unobserved"),
                None,
                Some(false),
            ),
            escalation_count: None,
            pending_escalations: None,
            critical_alerts: None,
            variety_deficit: None,
            editor_store_degraded: Some(false),
            alert_log_count: None,
            alert_log_cap: None,
            alert_log_approaching_cap: None,
            loop_reading: None,
            regulation_enabled: Some(true),
            loop_cycles: None,
            delivery_coverage: None,
            outcome_coverage: None,
            outcome_pending: None,
            outcome_not_applicable: None,
            outcome_unknown: None,
            native_first_rate: None,
            native_first_samples: None,
            sensor_coverage: None,
            neurosymbolic_summary: None,
            execution_cost_summary: None,
            inference_forecast: Some(InferenceForecastStatus {
                horizon_secs: 60,
                timeout_probability: 0.2,
                saturation_probability: 0.4,
                confidence: 0.5,
                basis: ForecastBasisStatus {
                    sample_count: 5,
                    calibrated: false,
                },
            }),
            baseline_window: None,
            baseline_coverage: None,
            baseline_climatology: None,
            baseline_analysis_error: None,
            declared_doors: Vec::new(),
        };
        match language_model::LanguageModelToolResultContent::from(output) {
            language_model::LanguageModelToolResultContent::Text(text) => {
                let text = text.to_string();
                assert!(
                    text.contains(
                        "Inference Forecast: timeout 20%, saturation 40%, confidence 50% (uncalibrated)"
                    ),
                    "got: {text}"
                );
            }
            other => panic!("expected text, got {other:?}"),
        }
    }

    #[test]
    fn status_renders_baseline_window_states() {
        assert_eq!(
            BaselineWindowStatus::pending().render(),
            "not available (recorder initializing)"
        );

        assert_eq!(
            BaselineWindowStatus::empty().render(),
            "empty (recorder configured, 0 snapshots)"
        );

        let collecting = BaselineWindowStatus::collecting(
            2,
            Some("2026-12-08T18:00:00+00:00".to_string()),
            Some("2026-12-10T18:00:00+00:00".to_string()),
        );
        assert_eq!(
            collecting.render(),
            "2 snapshots, 2026-12-08T18:00:00+00:00 → 2026-12-10T18:00:00+00:00"
        );

        let analysis = BaselineAnalysis::Ready {
            coverage: BaselineCoverageStatus {
                timeout_transition_count: 2,
                saturation_snapshot_count: 1,
                largest_observation_gap_secs: Some(10),
                scored_windows: 3,
                missing_windows: 1,
            },
            climatology: BaselineClimatologyStatus {
                horizon_secs: 60,
                provisional: true,
                timeout: BaselineEventClimatologyStatus {
                    event_count: 2,
                    event_rate: Some(2.0 / 3.0),
                    brier_reference: Some(2.0 / 9.0),
                },
                saturation: BaselineEventClimatologyStatus {
                    event_count: 2,
                    event_rate: Some(2.0 / 3.0),
                    brier_reference: Some(2.0 / 9.0),
                },
            },
        };
        let (coverage, climatology, error) = unpack_baseline_analysis(Some(analysis));
        assert_eq!(error, None);
        assert_eq!(
            coverage
                .as_ref()
                .map(BaselineCoverageStatus::render)
                .as_deref(),
            Some(
                "2 timeout transitions, 1 saturation snapshots, largest gap 10s, 3 scored / 1 missing horizon windows"
            )
        );
        assert_eq!(
            climatology
                .as_ref()
                .map(BaselineClimatologyStatus::render)
                .as_deref(),
            Some(
                "60s provisional in-sample: timeout p=0.6667 (Brier ref 0.2222, 2 events); saturation p=0.6667 (Brier ref 0.2222, 2 events)"
            )
        );

        assert_eq!(
            unpack_baseline_analysis(Some(BaselineAnalysis::Pending)),
            (None, None, None)
        );
        assert_eq!(
            unpack_baseline_analysis(Some(BaselineAnalysis::Unavailable(
                "baseline snapshot recorder unavailable".to_string()
            ))),
            (
                None,
                None,
                Some("baseline snapshot recorder unavailable".to_string())
            )
        );

        let unavailable =
            BaselineWindowStatus::unavailable("baseline snapshot recorder unavailable");
        assert_eq!(
            unavailable.render(),
            "unavailable — baseline snapshot recorder unavailable"
        );

        let text = rendered(None, None);
        assert!(
            text.contains("E4 Baseline Window: not available"),
            "got: {text}"
        );
        assert!(
            text.contains("E4 Baseline Coverage: not available"),
            "got: {text}"
        );
        assert!(
            text.contains("E4 Baseline Climatology: not available"),
            "got: {text}"
        );
    }

    #[test]
    fn status_line_handles_strained_and_unmonitored_editor_store() {
        let coverage = fully_measured_coverage();
        let unmonitored_store = status_line(
            Some(true),
            None,
            Some("homeostatic"),
            Some(&coverage),
            Some(false),
        );
        assert!(
            unmonitored_store.starts_with("partial"),
            "unmonitored editor store must not read healthy; got: {unmonitored_store}"
        );
        assert!(
            unmonitored_store.contains("editor-store health not monitored"),
            "got: {unmonitored_store}"
        );

        let strained = status_line(
            Some(true),
            Some(false),
            Some("strained"),
            Some(&coverage),
            Some(false),
        );
        assert!(
            strained.starts_with("strained"),
            "Reading::Strained must be named directly; got: {strained}"
        );
    }

    #[test]
    fn status_output_drops_samples_when_rate_is_out_of_range_and_respects_include_variety() {
        let invalid = status_output_from_snapshot(
            MetacognitionSnapshot {
                variety_deficit: Some(42),
                native_first_rate: Some(1.5),
                native_first_samples: Some(26),
                ..Default::default()
            },
            None,
            true,
        );
        assert_eq!(invalid.native_first_rate, None);
        assert_eq!(
            invalid.native_first_samples, None,
            "samples must be None alongside a dropped out-of-range rate"
        );
        assert_eq!(invalid.variety_deficit, Some(vec![("overall".into(), 42)]));

        let round_trip: BaselineWindowStatus = serde_json::from_value(
            serde_json::to_value(BaselineWindowStatus::collecting(
                2,
                Some("2026-12-08T18:00:00+00:00".to_string()),
                Some("2026-12-10T18:00:00+00:00".to_string()),
            ))
            .expect("serialize"),
        )
        .expect("deserialize");
        assert_eq!(
            round_trip.render(),
            "2 snapshots, 2026-12-08T18:00:00+00:00 → 2026-12-10T18:00:00+00:00"
        );
    }

    #[test]
    fn status_output_renders_execution_cost_window_orthogonally() {
        let output = status_output_from_snapshot(
            MetacognitionSnapshot {
                regulation_enabled: Some(true),
                editor_store_degraded: Some(false),
                execution_cost_summary: Some(ExecutionCostStatusSummary {
                    turns_recorded: 3,
                    usage_reported_turns: 3,
                    total_input_tokens: 3000,
                    total_output_tokens: 600,
                    total_cache_read_tokens: 0,
                    total_cache_creation_tokens: 0,
                    total_duration_ms: 4500,
                    total_tool_calls: 6,
                    total_tool_failures: 2,
                    total_retry_warnings: 1,
                    total_retry_refusals: 0,
                    median_tokens: Some(1200),
                    median_duration_ms: Some(1500),
                    median_rework_events: Some(0),
                    latest_tokens_ratio: Some(1.5),
                    latest_duration_ratio: Some(1.2),
                    latest_rework_ratio: None,
                    latest_rework_above_zero_baseline: Some(3),
                    latest_action_dimensions: 2,
                    latest_equal_weight_action: Some(1.35),
                }),
                ..Default::default()
            },
            None,
            false,
        );
        let rendered = match language_model::LanguageModelToolResultContent::from(output) {
            language_model::LanguageModelToolResultContent::Text(t) => t.to_string(),
            other => panic!("expected text, got {other:?}"),
        };
        assert!(rendered.contains("Execution Cost Window: 3 turns (3 token-reported), 3600 tokens, 4500 ms, 3 rework events"));
        assert!(rendered.contains(
            "latest action 1.35x (2d: tok 1.50x, time 1.20x, rework +3 over 0 baseline)"
        ));
    }
}

impl AgentTool for CuratorStatusTool {
    type Input = CuratorStatusInput;
    type Output = CuratorStatusOutput;

    const NAME: &'static str = "curator_status";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Read
    }

    fn initial_title(
        &self,
        _input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        "Curator Status".into()
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        _event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        let provider = metacognition_provider();
        cx.background_executor().spawn(async move {
            let input = input.recv().await.map_err(|_| CuratorStatusOutput {
                status: "error: invalid input".to_string(),
                ..Default::default()
            })?;

            // Distinguish "provider not wired" from "provider wired but
            // snapshot missing" — the two cases used to collapse to the same
            // "not available" string, leaving operators unable to tell whether
            // the regulation loop was unwired or just stale. Same class as the
            // `.rules` "Process-global hooks need a startup-failure signal" trap.
            let Some(provider) = provider else {
                return Ok(CuratorStatusOutput {
                    status: "provider not wired".to_string(),
                    ..Default::default()
                });
            };
            let analysis = provider.baseline_analysis().await;
            let Some(snapshot) = provider.health_snapshot().await else {
                let (baseline_coverage, baseline_climatology, baseline_analysis_error) =
                    unpack_baseline_analysis(analysis);
                return Ok(CuratorStatusOutput {
                    status: "snapshot unavailable".to_string(),
                    baseline_coverage,
                    baseline_climatology,
                    baseline_analysis_error,
                    ..Default::default()
                });
            };
            Ok(status_output_from_snapshot(
                snapshot,
                analysis,
                input.include_variety,
            ))
        })
    }
}

impl From<CuratorStatusOutput> for language_model::LanguageModelToolResultContent {
    fn from(output: CuratorStatusOutput) -> Self {
        let text = format!(
            "Curator Status: {}\n\
             Regulation Enabled: {}\n\
             New Alerts (latest cycle): {}\n\
             Gemba walk Cards Not Done: {}\n\
             Critical Alerts: {}\n\
             Variety Deficit: {}\n\
             Editor Memory Store: {}\n\
             Algedonic Log: {}\n\
             Loop Reading: {}\n\
             Sensor Coverage: {}\n\
             Loop Cycles: {}\n\
             Delivery Coverage: {}\n\
             Outcome Coverage: {}\n\
             Outcome Pending: {}\n\
             Outcome Unknown: {}\n\
             Native First Rate: {}\n\
             Declared Doors: {}\n\
             E4 Baseline Window: {}\n\
             E4 Baseline Coverage: {}\n\
             E4 Baseline Climatology: {}\n\
             Inference Forecast: {}\n\
             Neuro-Symbolic Receipts: {}\n\
             Execution Cost Window: {}",
            output.status,
            match output.regulation_enabled {
                Some(true) => "yes".to_string(),
                Some(false) => "no (kask.curator.always_on=false)".to_string(),
                None => "not available".to_string(),
            },
            output
                .escalation_count
                .map(|c| c.to_string())
                .unwrap_or_else(|| "not available".to_string()),
            output
                .pending_escalations
                .map(|c| c.to_string())
                .unwrap_or_else(|| "unknown (board not readable)".to_string()),
            output
                .critical_alerts
                .map(|c| c.to_string())
                .unwrap_or_else(|| "not available".to_string()),
            output
                .variety_deficit
                .map(|v| {
                    v.iter()
                        .map(|(k, c)| format!("{k}: {c}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "not requested".to_string()),
            match output.editor_store_degraded {
                Some(true) => {
                    "DEGRADED — editor-process memory store down or structurally damaged"
                        .to_string()
                }
                Some(false) => "ok".to_string(),
                None => "not monitored".to_string(),
            },
            match (output.alert_log_count, output.alert_log_cap) {
                (Some(count), Some(cap)) => {
                    let suffix = if output.alert_log_approaching_cap == Some(true) {
                        " — APPROACHING CAP, run gemba-walk"
                    } else {
                        ""
                    };
                    format!("{}/{}{}", count, cap, suffix)
                }
                _ => "not available".to_string(),
            },
            output.loop_reading.as_deref().unwrap_or("not available"),
            output
                .sensor_coverage
                .as_ref()
                .map(SensorCoverageStatus::render)
                .unwrap_or_else(|| "not available".to_string()),
            output
                .loop_cycles
                .map(|c| c.to_string())
                .unwrap_or_else(|| "not available".to_string()),
            output
                .delivery_coverage
                .map(|rate| format!("{:.0}%", rate * 100.0))
                .unwrap_or_else(|| "not available".to_string()),
            match (
                output.outcome_coverage,
                output.outcome_pending,
                output.outcome_not_applicable,
            ) {
                (Some(rate), _, _) => format!("{:.0}%", rate * 100.0),
                (None, Some(pending), _) if pending > 0 => {
                    format!("not available ({pending} intervention(s) pending)")
                }
                (None, _, Some(not_applicable)) if not_applicable > 0 => {
                    format!("not available ({not_applicable} without an outcome path)")
                }
                _ => "not available (no outcome evidence)".to_string(),
            },
            output
                .outcome_pending
                .map(|count| count.to_string())
                .unwrap_or_else(|| "not available".to_string()),
            output
                .outcome_unknown
                .map(|count| count.to_string())
                .unwrap_or_else(|| "not available".to_string()),
            match (output.native_first_rate, output.native_first_samples) {
                (Some(rate), Some(samples)) => {
                    format!("{:.0}% of {} substantive turns", rate * 100.0, samples)
                }
                _ => "not available".to_string(),
            },
            if output.declared_doors.is_empty() {
                "none".to_string()
            } else {
                output
                    .declared_doors
                    .iter()
                    .map(|d| format!("{}:{} -> [{}]", d.trigger, d.stage, d.tools.join(", ")))
                    .collect::<Vec<_>>()
                    .join("; ")
            },
            output
                .baseline_window
                .as_ref()
                .map(BaselineWindowStatus::render)
                .unwrap_or_else(|| "not available".to_string()),
            match (&output.baseline_analysis_error, &output.baseline_coverage) {
                (Some(error), _) => format!("unavailable — {error}"),
                (None, Some(coverage)) => coverage.render(),
                (None, None) => "not available".to_string(),
            },
            match (
                &output.baseline_analysis_error,
                &output.baseline_climatology,
            ) {
                (Some(error), _) => format!("unavailable — {error}"),
                (None, Some(climatology)) => climatology.render(),
                (None, None) => "not available".to_string(),
            },
            match &output.inference_forecast {
                Some(forecast) => format!(
                    "timeout {:.0}%, saturation {:.0}%, confidence {:.0}% ({})",
                    forecast.timeout_probability * 100.0,
                    forecast.saturation_probability * 100.0,
                    forecast.confidence * 100.0,
                    if forecast.basis.calibrated {
                        "calibrated"
                    } else {
                        "uncalibrated"
                    }
                ),
                None => "not available".to_string(),
            },
            match &output.neurosymbolic_summary {
                Some(ns) => format!(
                    "{} total ({} passed, {} failed, {} translation_gaps, {} shortcut_risks)",
                    ns.total, ns.passed, ns.failed, ns.translation_gaps, ns.shortcut_risks
                ),
                None => "none recorded".to_string(),
            },
            match &output.execution_cost_summary {
                Some(cost) => {
                    let total_tokens = cost
                        .total_input_tokens
                        .saturating_add(cost.total_output_tokens)
                        .saturating_add(cost.total_cache_read_tokens)
                        .saturating_add(cost.total_cache_creation_tokens);
                    let rework = cost
                        .total_tool_failures
                        .saturating_add(cost.total_retry_warnings)
                        .saturating_add(cost.total_retry_refusals);
                    let mut ratio_parts = Vec::new();
                    if let Some(r) = cost.latest_tokens_ratio.filter(|v| v.is_finite()) {
                        ratio_parts.push(format!("tok {r:.2}x"));
                    }
                    if let Some(r) = cost.latest_duration_ratio.filter(|v| v.is_finite()) {
                        ratio_parts.push(format!("time {r:.2}x"));
                    }
                    if let Some(r) = cost.latest_rework_ratio.filter(|v| v.is_finite()) {
                        ratio_parts.push(format!("rework {r:.2}x"));
                    } else if let Some(n) = cost.latest_rework_above_zero_baseline {
                        ratio_parts.push(format!("rework +{n} over 0 baseline"));
                    }
                    let action_str = match (
                        cost.latest_equal_weight_action.filter(|v| v.is_finite()),
                        ratio_parts.is_empty(),
                    ) {
                        (Some(a), false) => format!(
                            ", latest action {a:.2}x ({}d: {})",
                            cost.latest_action_dimensions,
                            ratio_parts.join(", ")
                        ),
                        (None, false) => format!(", latest ({})", ratio_parts.join(", ")),
                        _ => String::new(),
                    };
                    format!(
                        "{} turns ({} token-reported), {} tokens, {} ms, {} rework events{}",
                        cost.turns_recorded,
                        cost.usage_reported_turns,
                        total_tokens,
                        cost.total_duration_ms,
                        rework,
                        action_str
                    )
                }
                None => "none recorded".to_string(),
            },
        );
        language_model::LanguageModelToolResultContent::Text(text.into())
    }
}

// ── CuratorDirectiveSink trait ──────────────────────────────────────────────

/// Sink for curator directives — the composition root implements this over
/// the tokio channel that feeds `CyberneticsLoop::process_inbox`.
///
/// The trait lives here (not in `hkask-types`) so the `agent` crate can use it
/// without depending on `hkask-types`. The composition root converts the
/// tool-local `CuratorDirectiveRequest` into `hkask_types::CuratorDirective`
/// before sending.
pub trait CuratorDirectiveSink: Send + Sync {
    /// Send a directive to the cybernetics regulation loop.
    ///
    /// Returns `Ok(true)` when the directive was queued for the regulation
    /// loop, or `Ok(false)` when a synchronous sink refused/dampened it.
    /// The bridge queues; the loop dampens repeats asynchronously and its
    /// later acknowledgment is the outcome of record. Returns `Err` if the
    /// channel is closed or the sink is unwired.
    fn send_directive(&self, directive: CuratorDirectiveRequest) -> Result<bool, String>;
}

/// Global hook for the curator directive sink.
static CURATOR_DIRECTIVE_SINK: ProcessGlobal<Arc<dyn CuratorDirectiveSink>> = ProcessGlobal::new();

/// Set the global curator directive sink (composition root).
///
/// Re-settable — later calls replace the previous sink.
pub fn set_curator_directive_sink(sink: Option<Arc<dyn CuratorDirectiveSink>>) {
    CURATOR_DIRECTIVE_SINK.set(sink);
}

fn curator_directive_sink() -> Option<Arc<dyn CuratorDirectiveSink>> {
    CURATOR_DIRECTIVE_SINK.get()
}

// ── AlgedonicLogSink trait ────────────────────────────────────────────────────

/// Sink for clearing the in-memory algedonic alert log — the composition root
/// implements this over the `RegulationLedger` (which holds the
/// `AlgedonicManager`). The trait lives here (not in `hkask-types`) so the
/// agent crate can use it without depending on `hkask-regulation`.
///
/// This is a separate, explicit log-maintenance operation, not a step in
/// gemba walk. The in-memory log self-evicts; clearing it can discard
/// diagnostic history and never verifies a board card.
///
/// Methods are async because the `RegulationLedger` is behind a
/// `tokio::sync::RwLock` — the sink spawns the lock acquisition on the
/// tokio runtime. The tool that calls this sink already runs in an async
/// context (`background_executor().spawn`).
#[async_trait::async_trait]
pub trait AlgedonicLogSink: Send + Sync {
    /// Clear reviewed alerts from the in-memory log. Retains every Critical
    /// alert: `escalated` marks escalation-worthiness, not human review, so
    /// the live signal is not lost.
    ///
    /// Returns `Ok(cleared_count)` where `cleared_count` is the number of
    /// alerts removed. Returns `Err` if the sink is unwired or the clear
    /// failed.
    async fn clear_reviewed_alerts(&self) -> Result<usize, String>;

    /// Clear ALL alerts from the in-memory log, including Critical alerts.
    /// Use with caution — this loses live signals. The operator should only
    /// call this only for a separately authorized log reset, not to complete
    /// gemba walk.
    ///
    /// Returns `Ok(cleared_count)` where `cleared_count` is the number of
    /// alerts removed.
    async fn clear_all_alerts(&self) -> Result<usize, String>;

    /// Number of alerts currently in the in-memory log.
    /// Returns `None` if the sink is unwired.
    async fn alert_log_count(&self) -> Option<usize>;

    /// Whether the in-memory log is approaching its cap (≥ 80%).
    /// Returns `None` if the sink is unwired.
    async fn alert_log_approaching_cap(&self) -> Option<bool>;
}

/// Global hook for the algedonic log sink.
static ALGEDONIC_LOG_SINK: ProcessGlobal<Arc<dyn AlgedonicLogSink>> = ProcessGlobal::new();

/// Set the global algedonic log sink (composition root).
///
/// Re-settable — later calls replace the previous sink.
pub fn set_algedonic_log_sink(sink: Option<Arc<dyn AlgedonicLogSink>>) {
    ALGEDONIC_LOG_SINK.set(sink);
}

fn algedonic_log_sink() -> Option<Arc<dyn AlgedonicLogSink>> {
    ALGEDONIC_LOG_SINK.get()
}

// ── Curator Clear Algedonic Log Tool ────────────────────────────────────────

/// Clear reviewed alerts from the in-memory algedonic alert log.
///
/// Separate from the board review workflow. Retains every Critical alert
/// when used without `clear_all`. Reviewed-clear is low-friction; the
/// destructive `clear_all` path requires the ordinary tool-permission gate
/// (the default is `confirm`).
pub struct CuratorClearAlgedonicLogTool;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub struct CuratorClearAlgedonicLogInput {
    /// When true, clear ALL alerts including Critical (use with caution —
    /// loses live signals). Requires tool permission. Default false
    /// (retain every Critical alert, no permission prompt).
    #[serde(default)]
    pub clear_all: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CuratorClearAlgedonicLogOutput {
    pub cleared: usize,
    pub remaining: usize,
    /// False only when the `clear_all` authorization gate refused the call.
    /// Reviewed-clear does not require authorization and reports `true` here.
    pub authorized: bool,
    pub message: String,
}

impl AgentTool for CuratorClearAlgedonicLogTool {
    type Input = CuratorClearAlgedonicLogInput;
    type Output = CuratorClearAlgedonicLogOutput;

    const NAME: &'static str = "curator_clear_algedonic_log";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Execute
    }

    fn initial_title(
        &self,
        _input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        "Clear Algedonic Log".into()
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        let sink = algedonic_log_sink();
        cx.spawn(async move |cx| {
            let input = input
                .recv()
                .await
                .map_err(|_| CuratorClearAlgedonicLogOutput {
                    cleared: 0,
                    remaining: 0,
                    authorized: false,
                    message: "error: invalid input".to_string(),
                })?;

            // Reviewed-clear is low-friction. Only the destructive hard reset
            // passes through the ordinary tool-permission gate; the global
            // default is `confirm`, while an explicit allow rule is a recorded
            // grant for this action.
            if input.clear_all {
                let authorize = cx.update(|cx| {
                    let context = ToolPermissionContext::new(Self::NAME, vec!["clear_all".into()]);
                    event_stream.authorize(
                        "Clear ALL algedonic alerts, including Critical",
                        context,
                        cx,
                    )
                });
                if let Err(error) = authorize.await {
                    let remaining = match sink.as_ref() {
                        Some(sink) => sink.alert_log_count().await.unwrap_or(0),
                        None => 0,
                    };
                    return Ok(CuratorClearAlgedonicLogOutput {
                        cleared: 0,
                        remaining,
                        authorized: false,
                        message: format!("clear_all authorization denied: {error}"),
                    });
                }
            }

            cx.background_executor().spawn(async move {
                let Some(sink) = sink else {
                    return Ok(CuratorClearAlgedonicLogOutput {
                        cleared: 0,
                        remaining: 0,
                        authorized: true,
                        message: "algedonic log sink not wired".to_string(),
                    });
                };

                // Route `clear_all`: when true, clear ALL alerts (including
                // Critical) — the hard-reset path. When false (default),
                // clear only reviewed alerts, retaining every Critical alert.
                let cleared = if input.clear_all {
                    sink.clear_all_alerts().await
                } else {
                    sink.clear_reviewed_alerts().await
                }
                .map_err(|e| CuratorClearAlgedonicLogOutput {
                    cleared: 0,
                    remaining: 0,
                    authorized: true,
                    message: format!("clear failed: {e}"),
                })?;
                let remaining = sink.alert_log_count().await.unwrap_or(0);
                let message = if cleared == 0 {
                    if input.clear_all {
                        "No alerts to clear (log is empty)".to_string()
                    } else {
                        "No reviewed alerts to clear (log is empty or all remaining alerts are Critical)"
                            .to_string()
                    }
                } else if input.clear_all {
                    format!("Cleared ALL {cleared} alerts (hard reset), {remaining} remaining")
                } else {
                    format!("Cleared {cleared} reviewed alerts, {remaining} remaining")
                };
                Ok(CuratorClearAlgedonicLogOutput {
                    cleared,
                    remaining,
                    authorized: true,
                    message,
                })
            })
            .await
        })
    }
}

impl From<CuratorClearAlgedonicLogOutput> for language_model::LanguageModelToolResultContent {
    fn from(output: CuratorClearAlgedonicLogOutput) -> Self {
        let permission = if output.authorized {
            "allowed"
        } else {
            "denied"
        };
        let text = format!(
            "Algedonic Log Clear: {}\nPermission: {}\nCleared: {}\nRemaining: {}",
            output.message, permission, output.cleared, output.remaining,
        );
        language_model::LanguageModelToolResultContent::Text(text.into())
    }
}

// ── Curator Directive Tool ───────────────────────────────────────────────────

/// Closed severity vocabulary for `EscalateDomain` at the agent boundary.
///
/// The agent crate intentionally does not depend on `hkask-types`; this
/// mirrors `EscalationSeverity` and the composition root converts it
/// exhaustively. Unknown strings are rejected by serde rather than silently
/// downgraded to Warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CuratorDirectiveSeverity {
    #[serde(alias = "Info", alias = "INFO")]
    Info,
    #[serde(alias = "Warning", alias = "WARNING")]
    Warning,
    #[serde(alias = "Critical", alias = "CRITICAL")]
    Critical,
}

/// A directive the Curator model issues to the cybernetics regulation loop.
///
/// This is a tool-local representation — the composition root converts it to
/// `hkask_types::CuratorDirective` before sending. Agent fields use names
/// (e.g. `"curator"`, `"kask-panel"`), not raw WebIDs, because the model
/// knows agents by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CuratorDirectiveRequest {
    /// Adjust a regulation threshold for a domain.
    CalibrateThreshold {
        /// Domain identifier (e.g., "inference", "storage", "variety").
        domain: String,
        /// New threshold value.
        new_threshold: u64,
    },
    /// Override an agent's energy budget beyond cybernetics set-points.
    OverrideEnergyBudget {
        /// Agent name.
        agent: String,
        /// New energy budget (call cap per window).
        new_budget: u64,
    },
    /// Replenish an agent's energy budget by a specific amount.
    ReplenishBudget {
        /// Agent name.
        agent: String,
        /// Amount to replenish.
        amount: u64,
        /// Priority weight for replenishment scaling (0.0–1.0). Defaults to 1.0.
        #[serde(default)]
        priority: Option<f64>,
    },
    /// Clear a curation override on an agent's energy budget.
    ClearOverride {
        /// Agent name.
        agent: String,
    },
    /// Escalate a domain-level concern to the user for human review.
    EscalateDomain {
        /// Domain identifier (e.g., "inference", "storage").
        domain: String,
        /// Severity level: "info", "warning", or "critical".
        severity: CuratorDirectiveSeverity,
        /// Human-readable evidence summary.
        evidence: String,
    },
}

/// Issue a CuratorDirective to the cybernetics regulation loop.
///
/// Directives adjust thresholds, energy budgets, or escalate domain-level
/// concerns. Non-escalation directives use the ordinary tool-permission gate;
/// at Level 1 the gate always prompts, while Levels 2/3 honor recorded grants.
/// `EscalateDomain` never requires permission so the human safety channel
/// cannot be suppressed. The bridge queues directives, so `accepted: true`
/// means queued, not applied or delivered. The cybernetics loop dampens
/// repeated directives asynchronously to prevent feedback oscillation and
/// persists an acknowledgment for each processed directive; a dampened
/// repeat produces no acknowledgment. When the directive channel is not
/// wired, or the Curator is disabled by `kask.curator.always_on=false`,
/// returns an error instead of queueing work that cannot run.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Clone, Copy, Default)]
pub struct CuratorDirectiveTool;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub struct CuratorDirectiveInput {
    /// The directive to issue.
    #[serde(deserialize_with = "deserialize_directive_field")]
    pub directive: CuratorDirectiveRequest,
}

/// Field-level teaching for `directive`, tolerating the stringified-JSON
/// transport: some agent transports stringify oneOf parameters, and until
/// the 2026-12-06 fix those emissions were rejected outright (two
/// well-formed `escalate_domain` calls lost to "did not match any allowed
/// schema variant"). Mirrors `onto_anchor`'s `relation_query` field.
fn deserialize_directive_field<'de, D>(deserializer: D) -> Result<CuratorDirectiveRequest, D::Error>
where
    D: serde::Deserializer<'de>,
{
    super::deserialize_teaching_field(
        deserializer,
        "directive",
        "a directive object like {\"escalate_domain\": {\"domain\": \"inference\", \"severity\": \"critical\", \"evidence\": \"...\"}} (stringified JSON also accepted)",
        true,
    )
}

#[derive(Debug, Serialize, Deserialize)]
pub struct CuratorDirectiveOutput {
    /// `true` if the directive was queued for the regulation loop; `false`
    /// if refused or synchronously dampened. It does not mean the directive
    /// was applied or delivered.
    pub accepted: bool,
    /// Human-readable status message.
    pub message: String,
    /// The directive variant name that was issued (for logging).
    pub directive_type: String,
}

/// The immediate tool response is a queue receipt, not an outcome claim.
/// The loop's persisted acknowledgment carries the later result.
fn queued_directive_message(directive_type: &str) -> String {
    let queued = if directive_type == "escalate_domain" {
        "queued for delivery to the review board; delivery is not yet confirmed"
    } else {
        "queued for application to live state; application is not yet confirmed and the directive is not replayed after restart"
    };
    format!(
        "directive '{directive_type}' {queued}. The regulation loop's directive acknowledgment is the outcome of record; a dampened repeat produces no acknowledgment."
    )
}

impl AgentTool for CuratorDirectiveTool {
    type Input = CuratorDirectiveInput;
    type Output = CuratorDirectiveOutput;

    const NAME: &'static str = "curator_directive";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Other
    }

    fn initial_title(
        &self,
        input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        let variant = input
            .ok()
            .map(|i| i.directive.variant_name())
            .unwrap_or("directive");
        format!("Curator Directive: {variant}").into()
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        let sink = curator_directive_sink();
        cx.spawn(async move |cx| {
            let input = input.recv().await.map_err(|_| CuratorDirectiveOutput {
                accepted: false,
                message: "error: invalid input".to_string(),
                directive_type: "unknown".to_string(),
            })?;

            let directive_type = input.directive.variant_name().to_string();

            // Escalating a concern to the human is always allowed: requiring
            // permission here would let a setting suppress the safety channel.
            // Every other directive is an action and passes the ordinary
            // permission gate. At Level 1 the gate always prompts, ignoring
            // standing allow rules; Levels 2/3 honor the recorded grant rules.
            if !matches!(input.directive, CuratorDirectiveRequest::EscalateDomain { .. }) {
                let authorize = cx.update(|cx| {
                    let context =
                        ToolPermissionContext::new(Self::NAME, vec![directive_type.clone()]);
                    if matches!(
                        current_interaction_mode(cx),
                        settings::CuratorInteractionMode::Control
                    ) {
                        event_stream.authorize_always_prompt(
                            format!("Curator Directive: {directive_type} (Level 1)"),
                            context,
                            cx,
                        )
                    } else {
                        event_stream.authorize(
                            format!("Curator Directive: {directive_type}"),
                            context,
                            cx,
                        )
                    }
                });
                if let Err(error) = authorize.await {
                    return Ok(CuratorDirectiveOutput {
                        accepted: false,
                        message: format!(
                            "directive '{directive_type}' authorization denied: {error}"
                        ),
                        directive_type,
                    });
                }
            }

            let Some(sink) = sink else {
                return Ok(CuratorDirectiveOutput {
                    accepted: false,
                    message: "directive sink not wired — the regulation loop is not running"
                        .to_string(),
                    directive_type,
                });
            };

            match sink.send_directive(input.directive) {
                Ok(true) => Ok(CuratorDirectiveOutput {
                    accepted: true,
                    message: queued_directive_message(&directive_type),
                    directive_type,
                }),
                Ok(false) => Ok(CuratorDirectiveOutput {
                    accepted: false,
                    message: format!(
                        "directive '{directive_type}' dampened — a similar directive was issued recently (cooldown active)"
                    ),
                    directive_type,
                }),
                Err(channel_err) => Ok(CuratorDirectiveOutput {
                    accepted: false,
                    message: format!("directive '{directive_type}' failed: {channel_err}"),
                    directive_type,
                }),
            }
        })
    }
}

impl CuratorDirectiveRequest {
    pub fn variant_name(&self) -> &'static str {
        match self {
            Self::CalibrateThreshold { .. } => "calibrate_threshold",
            Self::OverrideEnergyBudget { .. } => "override_energy_budget",
            Self::ReplenishBudget { .. } => "replenish_budget",
            Self::ClearOverride { .. } => "clear_override",
            Self::EscalateDomain { .. } => "escalate_domain",
        }
    }
}

impl From<CuratorDirectiveOutput> for language_model::LanguageModelToolResultContent {
    fn from(output: CuratorDirectiveOutput) -> Self {
        let status = if output.accepted {
            "accepted"
        } else {
            "not accepted"
        };
        let text = format!(
            "Curator Directive ({}): {}\n  {}",
            output.directive_type, status, output.message,
        );
        language_model::LanguageModelToolResultContent::Text(text.into())
    }
}

#[cfg(test)]
mod directive_input_tests {
    use super::*;

    /// The 2026-12-06 incident pin: a stringified oneOf emission parses.
    #[test]
    fn directive_accepts_stringified_json() {
        let input = serde_json::json!({
            "directive": "{\"escalate_domain\": {\"domain\": \"credentials\", \"severity\": \"critical\", \"evidence\": \"portal wedged\"}}"
        });
        let parsed: CuratorDirectiveInput = serde_json::from_value(input).unwrap();
        assert_eq!(
            parsed.directive,
            CuratorDirectiveRequest::EscalateDomain {
                domain: "credentials".to_string(),
                severity: CuratorDirectiveSeverity::Critical,
                evidence: "portal wedged".to_string(),
            }
        );
        assert_eq!(parsed.directive.variant_name(), "escalate_domain");
    }

    /// Unknown severity strings fail at the tool boundary instead of being
    /// silently downgraded to Warning by the bridge.
    #[test]
    fn directive_rejects_unknown_severity() {
        let input = serde_json::json!({
            "directive": {
                "escalate_domain": {
                    "domain": "inference",
                    "severity": "catastrophic",
                    "evidence": "unknown severity"
                }
            }
        });
        let err = serde_json::from_value::<CuratorDirectiveInput>(input)
            .expect_err("unknown severity must fail");
        let message = err.to_string();
        assert!(
            message.contains("directive:") && message.contains("escalate_domain"),
            "error teaches the directive shape: {message}"
        );
    }

    /// The immediate response is a queue receipt, not an application or
    /// delivery claim.
    #[test]
    fn queued_message_reports_queue_not_completion() {
        let calibrate = queued_directive_message("calibrate_threshold");
        assert!(calibrate.contains("queued for application to live state"));
        assert!(calibrate.contains("not yet confirmed"));
        assert!(calibrate.contains("acknowledgment is the outcome of record"));
        assert!(!calibrate.contains("applied to live state;"));

        let escalate = queued_directive_message("escalate_domain");
        assert!(escalate.contains("queued for delivery to the review board"));
        assert!(!escalate.contains("delivered to the review board"));
    }

    /// The canonical object form is unchanged.
    #[test]
    fn directive_object_form_round_trips() {
        let input = serde_json::json!({
            "directive": {
                "calibrate_threshold": { "domain": "inference", "new_threshold": 80 }
            }
        });
        let parsed: CuratorDirectiveInput = serde_json::from_value(input).unwrap();
        assert_eq!(
            parsed.directive,
            CuratorDirectiveRequest::CalibrateThreshold {
                domain: "inference".to_string(),
                new_threshold: 80,
            }
        );
    }

    /// A malformed stringified emission fails with the teaching message
    /// naming the field and the accepted shape — never raw serde position
    /// noise.
    #[test]
    fn directive_rejects_malformed_stringified_json_with_a_teaching_error() {
        let input = serde_json::json!({ "directive": "{\"escalate_domain\": {" });
        let err = serde_json::from_value::<CuratorDirectiveInput>(input)
            .expect_err("malformed stringified directive must fail");
        let msg = err.to_string();
        assert!(msg.contains("directive:"), "error names the field: {msg}");
        assert!(
            msg.contains("stringified JSON also accepted"),
            "error teaches the accepted shape: {msg}"
        );
    }
}

#[cfg(test)]
mod authority_characterization_tests {
    use super::*;
    use agent_client_protocol::v2::schema as acp_v2;
    use gpui::UpdateGlobal as _;
    use settings::Settings as _;

    fn set_default_permission(cx: &mut gpui::TestAppContext, mode: settings::ToolPermissionMode) {
        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.default = mode;
            agent_settings::AgentSettings::override_global(settings, cx);
        });
    }

    fn allow_tool_input(cx: &mut gpui::TestAppContext, tool_name: &str, input_pattern: &str) {
        cx.update(|cx| {
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.tools.insert(
                tool_name.into(),
                agent_settings::ToolRules {
                    default: Some(settings::ToolPermissionMode::Confirm),
                    always_allow: vec![
                        agent_settings::CompiledRegex::new(input_pattern, false)
                            .expect("test pattern compiles"),
                    ],
                    ..Default::default()
                },
            );
            agent_settings::AgentSettings::override_global(settings, cx);
        });
    }

    fn set_interaction_mode(cx: &mut gpui::TestAppContext, mode: settings::CuratorInteractionMode) {
        cx.update(|cx| {
            settings::SettingsStore::update_global(cx, |store, cx| {
                store.update_user_settings(cx, |settings| {
                    settings
                        .kask
                        .get_or_insert_default()
                        .curator
                        .get_or_insert_default()
                        .interaction_mode = Some(mode);
                });
            });
        });
    }

    fn permission_outcome(
        option_id: &str,
        kind: acp_v2::PermissionOptionKind,
    ) -> acp_thread::SelectedPermissionOutcome {
        acp_thread::SelectedPermissionOutcome::new(acp_v2::PermissionOptionId::new(option_id), kind)
    }

    /// S7b: escalation is the human-safety channel. It must reach the sink
    /// even under the strictest level and a standing deny default.
    #[gpui::test]
    async fn directive_tool_emits_no_authorization_request(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_interaction_mode(cx, settings::CuratorInteractionMode::Control);
        set_default_permission(cx, settings::ToolPermissionMode::Deny);

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorDirectiveTool).run(
                ToolInput::resolved(CuratorDirectiveInput {
                    directive: CuratorDirectiveRequest::EscalateDomain {
                        domain: "inference".to_string(),
                        severity: CuratorDirectiveSeverity::Warning,
                        evidence: "escalation reaches the human".to_string(),
                    },
                }),
                event_stream,
                cx,
            )
        });
        let output = task.await.expect("tool returns an output");
        assert!(
            output.message.contains("directive sink not wired"),
            "escalation must not be blocked by authorization; got: {}",
            output.message
        );
        assert!(
            !matches!(
                event_rx.try_recv(),
                Ok(Ok(crate::ThreadEvent::ToolCallAuthorization(_)))
            ),
            "escalation must not request authorization"
        );
    }

    /// S7b: a non-escalation directive under ordinary settings-driven
    /// permission prompts, and a denial is reported without reaching the sink.
    #[gpui::test]
    async fn non_escalation_directive_requires_authorization(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_interaction_mode(cx, settings::CuratorInteractionMode::Collaboration);
        set_default_permission(cx, settings::ToolPermissionMode::Confirm);

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorDirectiveTool).run(
                ToolInput::resolved(CuratorDirectiveInput {
                    directive: CuratorDirectiveRequest::CalibrateThreshold {
                        domain: "inference".to_string(),
                        new_threshold: 80,
                    },
                }),
                event_stream,
                cx,
            )
        });

        let authorization = event_rx.expect_authorization().await;
        authorization
            .response
            .send(permission_outcome(
                "deny",
                acp_v2::PermissionOptionKind::RejectOnce,
            ))
            .expect("authorization receiver is live");
        let output = task.await.expect("tool returns an output");
        assert!(!output.accepted);
        assert!(
            output.message.contains("authorization denied"),
            "denial is structured and explicit: {}",
            output.message
        );
    }

    /// S7b: Level 1 ignores a standing allow rule and requires an explicit
    /// decision on every non-escalation directive.
    #[gpui::test]
    async fn level_one_directive_prompts_despite_standing_allow(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_interaction_mode(cx, settings::CuratorInteractionMode::Control);
        set_default_permission(cx, settings::ToolPermissionMode::Confirm);
        allow_tool_input(cx, CuratorDirectiveTool::NAME, "^override_energy_budget$");

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorDirectiveTool).run(
                ToolInput::resolved(CuratorDirectiveInput {
                    directive: CuratorDirectiveRequest::OverrideEnergyBudget {
                        agent: "curator".to_string(),
                        new_budget: 20,
                    },
                }),
                event_stream,
                cx,
            )
        });

        let authorization = event_rx.expect_authorization().await;
        authorization
            .response
            .send(permission_outcome(
                "allow",
                acp_v2::PermissionOptionKind::AllowOnce,
            ))
            .expect("authorization receiver is live");
        let output = task.await.expect("tool returns an output");
        assert!(
            output.message.contains("directive sink not wired"),
            "an explicit once-only decision permits the action: {}",
            output.message
        );
    }

    /// S7b: at Levels 2/3 an allow rule is a recorded grant and avoids a
    /// redundant prompt.
    #[gpui::test]
    async fn collaboration_directive_honors_recorded_allow(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_interaction_mode(cx, settings::CuratorInteractionMode::Collaboration);
        set_default_permission(cx, settings::ToolPermissionMode::Confirm);
        allow_tool_input(cx, CuratorDirectiveTool::NAME, "^clear_override$");

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorDirectiveTool).run(
                ToolInput::resolved(CuratorDirectiveInput {
                    directive: CuratorDirectiveRequest::ClearOverride {
                        agent: "curator".to_string(),
                    },
                }),
                event_stream,
                cx,
            )
        });
        let output = task.await.expect("tool returns an output");
        assert!(
            output.message.contains("directive sink not wired"),
            "the allow rule must let the action reach the sink: {}",
            output.message
        );
        assert!(
            event_rx.try_recv().is_err(),
            "a recorded allow rule must not prompt"
        );
    }

    /// S7a: the hard reset uses ordinary permission. Denial leaves the log
    /// untouched and returns a structured denial.
    #[gpui::test]
    async fn clear_all_requires_authorization(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_default_permission(cx, settings::ToolPermissionMode::Confirm);

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorClearAlgedonicLogTool).run(
                ToolInput::resolved(CuratorClearAlgedonicLogInput { clear_all: true }),
                event_stream,
                cx,
            )
        });

        let authorization = event_rx.expect_authorization().await;
        authorization
            .response
            .send(permission_outcome(
                "deny",
                acp_v2::PermissionOptionKind::RejectOnce,
            ))
            .expect("authorization receiver is live");
        let output = task.await.expect("tool returns an output");
        assert!(!output.authorized);
        assert_eq!(output.cleared, 0);
        assert!(
            output.message.contains("authorization denied"),
            "denial is structured and explicit: {}",
            output.message
        );
    }

    /// S7a: reviewed-clear remains low-friction and does not consult the
    /// hard-reset permission gate, even under a deny default.
    #[gpui::test]
    async fn reviewed_clear_does_not_request_authorization(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_default_permission(cx, settings::ToolPermissionMode::Deny);

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorClearAlgedonicLogTool).run(
                ToolInput::resolved(CuratorClearAlgedonicLogInput { clear_all: false }),
                event_stream,
                cx,
            )
        });
        let output = task.await.expect("tool returns an output");
        assert!(output.authorized);
        assert!(
            output.message.contains("sink not wired"),
            "reviewed-clear must bypass the hard-reset gate: {}",
            output.message
        );
        assert!(
            event_rx.try_recv().is_err(),
            "reviewed-clear must not request authorization"
        );
    }

    /// S7a: an allow rule is the recorded grant for a hard reset and avoids
    /// the prompt.
    #[gpui::test]
    async fn clear_all_honors_recorded_allow(cx: &mut gpui::TestAppContext) {
        crate::tests::init_test(cx);
        set_default_permission(cx, settings::ToolPermissionMode::Confirm);
        allow_tool_input(cx, CuratorClearAlgedonicLogTool::NAME, "^clear_all$");

        let (event_stream, mut event_rx) = ToolCallEventStream::test();
        let task = cx.update(|cx| {
            Arc::new(CuratorClearAlgedonicLogTool).run(
                ToolInput::resolved(CuratorClearAlgedonicLogInput { clear_all: true }),
                event_stream,
                cx,
            )
        });
        let output = task.await.expect("tool returns an output");
        assert!(output.authorized);
        assert!(
            output.message.contains("sink not wired"),
            "the allow rule must let the action reach the sink: {}",
            output.message
        );
        assert!(
            event_rx.try_recv().is_err(),
            "a recorded allow rule must not prompt"
        );
    }
}
