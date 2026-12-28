//! Metacognition loop — the Curator's sense→compare→compute→act governance loop.
//!
//! This is a self-contained implementation. It reads from `RegulationLedger`
//! (already wired in zed-kask) and emits
//! health snapshots + escalation alerts.
//!
//! ## Architecture
//!
//! ```text
//! MetacognitionLoop
//! ├── sense()     — read RegulationLedger health, variety, and skill feedback
//! ├── compare()   — check variety/critical thresholds and skill-drift windows
//! └── act()       — log alerts, forward critical toasts, deliver skill-feedback
//!                   conditions to the review board
//! ```
//!
//! ## Thresholds
//!
//! - Variety deficit > 100 → escalation (warning)
//! - Critical alerts > 3 → escalation (critical)
//! - Outcome/operator drift and label-validity divergence → review-board
//!   conditions (never automatic self-calibration or remediation)
//!
//! ## Integration
//!
//! The loop runs as a background task with a configurable tick interval
//! (default: 30 seconds). It holds an `Arc<RegulationLedger>` for reading
//! and emits `reg.curator.metacognition.*` spans for observability.

use std::sync::Arc;
use std::time::Duration;

use hkask_types::curator::EscalationSeverity;
use hkask_types::regulation::{LedgerHealth, RegulationHealth};
use parking_lot::RwLock;
use serde_json::{Value, json};
use tokio::sync::RwLock as TokioRwLock;
use tokio::sync::mpsc;

use crate::algedonic::RuntimeAlert;
use crate::runtime::{OperatorFeedbackObservation, RegulationLedger, StoredSkillSpan};

/// Default tick interval for the metacognition loop (30 seconds).
pub(crate) const DEFAULT_TICK_INTERVAL: Duration = Duration::from_secs(30);

/// Three missed 10s cybernetics ticks: the regulation loop is no longer live.
const REGULATION_STALE_AFTER: chrono::Duration = chrono::Duration::seconds(30);

/// Default variety deficit threshold for escalation.
const DEFAULT_VARIETY_DEFICIT_THRESHOLD: u64 = 100;

/// Default critical alert count threshold for escalation.
const DEFAULT_CRITICAL_ALERT_THRESHOLD: usize = 3;

// CALIBRATION (P-judgments, owner: hkask-regulation maintainer): these
// thresholds are design choices documented in loop-register.md, not fitted
// values. Change them only with measured alert precision/recall over archived
// skill-outcome and operator-feedback spans; the current tests pin behavior,
// not calibration.
/// Minimum outcome spans before feedback-drift detection runs.
pub(crate) const DEFAULT_FEEDBACK_DRIFT_MIN_SAMPLES: usize = 10;
/// Rolling window size (recent outcome spans) for drift detection.
pub(crate) const DEFAULT_FEEDBACK_DRIFT_WINDOW: usize = 10;
/// Alert when the current success rate falls below this fraction of the
/// prior window's rate.
pub(crate) const DEFAULT_FEEDBACK_DRIFT_DECLINE_RATIO: f64 = 0.8;
/// Minimum automated outcome spans before label-validity divergence runs.
pub(crate) const DEFAULT_LABEL_VALIDITY_MIN_OUTCOME_SAMPLES: usize = 5;
/// Minimum operator-feedback spans before label-validity divergence runs.
pub(crate) const DEFAULT_LABEL_VALIDITY_MIN_OPERATOR_SAMPLES: usize = 3;

/// Outcome success-rate floor for a label-validity divergence alert.
const LABEL_VALIDITY_OUTCOME_RATE_FLOOR: f64 = 0.85;
/// Operator acceptance-rate ceiling for a label-validity divergence alert.
const LABEL_VALIDITY_OPERATOR_RATE_CEILING: f64 = 0.50;

/// A user-facing alert event forwarded by the metacognition loop.
///
/// The metacognition loop produces `EscalationAlert`s in its `compare`
/// phase and receives `RuntimeAlert`s from the `CyberneticsLoop`. Both are
/// collapsed into this minimal struct before being forwarded to an
/// `AlertSink`, so the sink implementation (e.g. a GPUI toast dispatcher)
/// doesn't depend on either internal type.
#[derive(Debug, Clone)]
pub struct AlertEvent {
    /// Short human-readable summary, suitable for a toast title.
    pub message: String,
    /// `true` for `Critical` severity, `false` for `Warning`/`Info`.
    /// The sink decides whether to surface non-critical alerts; the
    /// metacognition loop forwards every alert but only critical ones
    /// require user action.
    pub critical: bool,
}

/// Sink for user-facing alert events.
///
/// Implemented by the composition root to bridge metacognition-loop alerts
/// to a UI notification surface (e.g. a GPUI toast). The sink is called from
/// a background tokio task; implementations must be `Send + Sync` and must not
/// block on GPUI foreground state — they should dispatch onto the GPUI
/// foreground executor and return promptly.
pub trait AlertSink: Send + Sync {
    /// Forward an alert event to the user-facing surface.
    ///
    /// Errors are logged by the caller and never propagated — alert delivery
    /// is best-effort, never a correctness path.
    fn on_alert(&self, event: &AlertEvent);
}

/// A health snapshot captured by the metacognition loop.
#[derive(Debug, Clone)]
pub struct HealthSnapshot {
    pub timestamp: chrono::DateTime<chrono::Utc>,
    pub ledger_health: LedgerHealth,
    pub regulation_health: RegulationHealth,
    pub variety_deficit: u64,
    pub critical_alerts: usize,
    /// Number of escalation alerts produced by the most recent `compare`
    /// phase. Zero means no threshold was breached; a positive count means
    /// the Curator should self-calibrate or surface the breach to the user.
    pub escalation_count: usize,
    /// Skill-feedback dispositions whose board delivery was not confirmed
    /// on the most recent cycle. Zero means every computed skill alert was
    /// retained (or there were none); positive makes the LoopView `Stalled`
    /// so computed-but-undelivered feedback cannot read as healthy.
    pub metacognition_delivery_failures: u64,
    /// Latest cycle's retained-disposition fraction. `None` before the first
    /// cycle. Delivery only — not outcome.
    pub delivery_coverage: Option<f64>,
    /// Cumulative verified fraction of the intervention surface,
    /// snapshotted at the latest cycle. `None` when no verified/failed
    /// outcome has been observed; never a fabricated 0.0 or 1.0.
    pub outcome_coverage: Option<f64>,
    /// Retained interventions awaiting an outcome observation.
    pub outcome_pending: u64,
    /// Dispositions with no outcome path (Notify).
    pub outcome_not_applicable: u64,
    /// Interventions whose outcome became unobservable.
    pub outcome_unknown: u64,
    /// Trust/absence assembly verdict (Fermi `LoopView`). Composes liveness,
    /// loop_model, panel_absence, and outcome_trust into a single `Reading`
    /// that distinguishes wiring-closed from turning from working.
    pub loop_view: crate::loops::LoopView,
    /// Per-metric sense coverage behind `loop_view`. Kept alongside the
    /// composite reading so partial observation is named, not promoted to
    /// full health or collapsed into total non-observation.
    pub sensor_coverage: crate::loops::SensorCoverage,
    /// Latest advisory inference-health forecast, when the sensor is enabled.
    /// Advisory only; never an actuator.
    pub inference_forecast: Option<crate::InferenceHealthForecast>,
    /// Rolling native-first rate over completed substantive agent turns:
    /// `(rate, samples)` from `RegulationLedger::native_first_rate`. The
    /// drift reading the curator status surface renders — `None` when no
    /// substantive turn has been recorded, never a fabricated `0.0` (an
    /// empty window read as perfect instrument compliance would be the
    /// `unwrap_or(0)` trap).
    pub native_first_rate: Option<(f64, u64)>,
    /// Rolling neuro-symbolic oracle receipt summary from
    /// `RegulationLedger::neurosymbolic_summary`.
    pub neurosymbolic_summary: crate::NeurosymbolicSummary,
    /// Rolling turn execution-cost summary (tokens, duration, rework, and
    /// dimensionless baseline ratios) from `RegulationLedger::turn_cost_summary`.
    pub turn_cost_summary: crate::TurnCostSummary,
}

/// Escalation alert emitted when a threshold is breached.
#[derive(Debug, Clone)]
pub(crate) struct EscalationAlert {
    pub trigger: EscalationTrigger,
    pub severity: EscalationSeverity,
    pub value: f64,
    pub threshold: f64,
    pub message: String,
    /// Structured evidence for the review card. Threshold alerts that
    /// already carry their own context leave this null; skill-feedback
    /// alerts carry the rates/sample counts the reviewer needs.
    pub context: Value,
}

/// What triggered an escalation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EscalationTrigger {
    VarietyDeficit,
    CriticalAlerts,
    /// A skill's outcome success rate or operator acceptance rate is
    /// declining over the rolling window — the skill's outputs may be
    /// drifting.
    FeedbackDrift {
        skill_id: String,
    },
    /// Internal outcome success is high while operator acceptance is low:
    /// the rubric/label may not mean what it claims.
    LabelValidity {
        skill_id: String,
    },
}

/// Metacognition loop configuration.
#[derive(Debug, Clone)]
pub struct MetacognitionConfig {
    pub tick_interval: Duration,
    pub variety_deficit_threshold: u64,
    pub critical_alert_threshold: usize,
    /// Minimum number of outcome spans a skill must have before drift
    /// detection runs. Below this, there isn't enough data to trend.
    pub feedback_drift_min_samples: usize,
    /// Rolling window size (number of recent outcome spans) for computing
    /// the current acceptance rate.
    pub feedback_drift_window: usize,
    /// If the current window's success rate drops below this fraction of
    /// the prior window's rate, emit a FeedbackDrift alert. E.g. 0.8 means
    /// alert when current rate < 80% of prior rate.
    pub feedback_drift_decline_ratio: f64,
    /// Minimum automated `outcome` spans before S4 label-validity divergence
    /// sensing runs (separate from `feedback_drift_min_samples`).
    pub label_validity_min_outcome_samples: usize,
    /// Minimum `operator_feedback` spans before S4 label-validity divergence
    /// sensing runs. Kept low (default 3) because human gemba-walk reviews
    /// arrive far more slowly than automated tool outcomes.
    pub label_validity_min_operator_samples: usize,
}

impl Default for MetacognitionConfig {
    fn default() -> Self {
        Self {
            tick_interval: DEFAULT_TICK_INTERVAL,
            variety_deficit_threshold: DEFAULT_VARIETY_DEFICIT_THRESHOLD,
            critical_alert_threshold: DEFAULT_CRITICAL_ALERT_THRESHOLD,
            feedback_drift_min_samples: DEFAULT_FEEDBACK_DRIFT_MIN_SAMPLES,
            feedback_drift_window: DEFAULT_FEEDBACK_DRIFT_WINDOW,
            feedback_drift_decline_ratio: DEFAULT_FEEDBACK_DRIFT_DECLINE_RATIO,
            label_validity_min_outcome_samples: DEFAULT_LABEL_VALIDITY_MIN_OUTCOME_SAMPLES,
            label_validity_min_operator_samples: DEFAULT_LABEL_VALIDITY_MIN_OPERATOR_SAMPLES,
        }
    }
}

/// The metacognition loop — the Curator's governance mechanism.
///
/// Runs sense→compare→compute→act cycles on a background task. Each cycle:
/// 1. **Sense**: reads `RegulationLedger` for health, variety, observation acceptance
/// 2. **Compare**: checks thresholds (variety deficit, critical alerts, acceptance)
/// 3. **Compute**: decides whether to escalate, calibrate, or do nothing
/// 4. **Act**: emits `reg.curator.metacognition.*` spans and logs alerts
///
/// The loop is self-contained — it reads directly from `RegulationLedger`,
/// which is already wired in zed-kask's composition root.
pub struct MetacognitionLoop {
    ledger: Arc<TokioRwLock<RegulationLedger>>,
    config: MetacognitionConfig,
    last_snapshot: RwLock<Option<HealthSnapshot>>,
    /// Optional channel to receive alerts FROM the CyberneticsLoop.
    /// The CyberneticsLoop sends a `RuntimeAlert` when its algedonic manager
    /// detects variety deficits. The metacognition loop logs and forwards
    /// these to the user via the `curator_status` tool.
    alert_rx: Option<tokio::sync::Mutex<mpsc::UnboundedReceiver<RuntimeAlert>>>,
    /// Optional user-facing alert sink. When set, critical alerts produced
    /// by `compare` and forwarded by the `CyberneticsLoop` are dispatched to
    /// this sink so the composition root can surface them as a UI
    /// notification (e.g. a toast). Best-effort: errors are logged and
    /// swallowed.
    alert_sink: Option<Arc<dyn AlertSink>>,
    /// Optional durable escalation sink for skill-feedback alerts. The
    /// composition root wires the same board sink the CyberneticsLoop uses;
    /// only skill-drift/label-validity conditions go here so variety and
    /// critical alerts are not delivered twice.
    alert_escalation_sink: RwLock<Option<Arc<dyn crate::AlertEscalationSink>>>,
    /// Declared human doors for `Manual`/`Prompted` regulation stages
    /// (Fermi `STAGE_ACTIONS`). Populated by the composition root at startup.
    /// Surfaced via `curator_status` so the operator can see declared doors.
    stage_actions: crate::loops::StageActions,
    /// Shared readback slot written by the advisory forecast sensor.
    inference_forecast: Arc<parking_lot::RwLock<Option<crate::InferenceHealthForecast>>>,
    /// Latest per-metric sense coverage from CyberneticsLoop.
    sensor_coverage: Arc<parking_lot::RwLock<crate::loops::SensorCoverage>>,
}

impl MetacognitionLoop {
    /// Create a new metacognition loop.
    pub fn new(ledger: Arc<TokioRwLock<RegulationLedger>>) -> Self {
        Self::with_config(ledger, MetacognitionConfig::default())
    }

    /// Create with custom configuration.
    pub(crate) fn with_config(
        ledger: Arc<TokioRwLock<RegulationLedger>>,
        config: MetacognitionConfig,
    ) -> Self {
        Self {
            ledger,
            config,
            last_snapshot: RwLock::new(None),
            alert_rx: None,
            alert_sink: None,
            alert_escalation_sink: RwLock::new(None),
            stage_actions: crate::loops::StageActions::new(),
            inference_forecast: Arc::new(parking_lot::RwLock::new(None)),
            sensor_coverage: Arc::new(parking_lot::RwLock::new(
                crate::loops::SensorCoverage::default(),
            )),
        }
    }

    /// Share the advisory forecast readback slot with the cybernetics loop.
    #[must_use = "builder methods must be chained or assigned"]
    pub fn with_inference_forecast_source(
        mut self,
        source: Arc<parking_lot::RwLock<Option<crate::InferenceHealthForecast>>>,
    ) -> Self {
        self.inference_forecast = source;
        self
    }

    /// Share CyberneticsLoop's per-metric sense coverage so LoopView can
    /// distinguish a real zero from quiet or broken sources without letting
    /// one quiet metric mask another metric's defect.
    #[must_use = "builder methods must be chained or assigned"]
    pub fn with_sensor_coverage_source(
        mut self,
        source: Arc<parking_lot::RwLock<crate::loops::SensorCoverage>>,
    ) -> Self {
        self.sensor_coverage = source;
        self
    }

    /// Align this loop's homeostatic thresholds with the shared `SetPoints`
    /// used by `CyberneticsLoop` (REF-03 — single source of truth across VSM
    /// S3/S4 loops).
    pub fn with_set_points(mut self, set_points: &crate::set_points::SetPoints) -> Self {
        self.config.variety_deficit_threshold =
            set_points.variety_max_deficit.round().max(0.0) as u64;
        self
    }

    /// Wire a channel to receive alerts FROM the CyberneticsLoop.
    ///
    /// The CyberneticsLoop sends a `RuntimeAlert` when its algedonic manager
    /// detects variety deficits. The metacognition loop receives these
    /// alerts, logs them, and includes them in health snapshots.
    ///
    /// This closes the feedback loop: CyberneticsLoop senses → alerts →
    /// MetacognitionLoop receives → logs + surfaces to user via
    /// `curator_status` tool → user adjusts → CyberneticsLoop re-senses.
    pub fn with_alert_receiver(mut self, rx: mpsc::UnboundedReceiver<RuntimeAlert>) -> Self {
        self.alert_rx = Some(tokio::sync::Mutex::new(rx));
        self
    }

    /// Wire a user-facing alert sink. Critical alerts produced by `compare`
    /// and forwarded by the `CyberneticsLoop` are dispatched to this sink so
    /// the composition root can surface them as a UI notification.
    #[must_use = "builder methods must be chained or assigned"]
    pub fn with_alert_sink(mut self, sink: Arc<dyn AlertSink>) -> Self {
        self.alert_sink = Some(sink);
        self
    }

    /// Set the durable escalation sink after construction. The composition
    /// root wires it from the deferred task that owns the governed board
    /// channel; the loop may already be ticking, so this takes `&self`.
    pub fn set_alert_escalation_sink(&self, sink: Option<Arc<dyn crate::AlertEscalationSink>>) {
        *self.alert_escalation_sink.write() = sink;
    }

    /// Wire the declared human doors for `Manual`/`Prompted` regulation
    /// stages (Fermi `STAGE_ACTIONS`). The composition root populates this
    /// at startup — each `(trigger, stage)` pair maps to the MCP tool names
    /// that serve as its human door. Surfaced via `curator_status` so the
    /// operator can see which doors are declared.
    #[must_use = "builder methods must be chained or assigned"]
    pub fn with_stage_actions(mut self, actions: crate::loops::StageActions) -> Self {
        self.stage_actions = actions;
        self
    }

    /// Get a reference to the declared stage actions (for JSON serialization
    /// by the bridge provider).
    pub fn stage_actions(&self) -> &crate::loops::StageActions {
        &self.stage_actions
    }

    /// Run the loop as a background task. This method blocks (runs forever)
    /// until the task is cancelled or the ledger is dropped.
    ///
    /// Call this from `cx.background_spawn()`.
    pub async fn run(&self) {
        let mut interval = tokio::time::interval(self.config.tick_interval);
        interval.tick().await; // skip the first immediate tick

        loop {
            interval.tick().await;
            self.tick().await;
        }
    }

    /// Compute the `LoopView` (trust/absence assembly) from the current
    /// ledger health and regulation health.
    ///
    /// Derives the four module readings:
    /// - `liveness_trust`: `NeverRun` if `total_cycles == 0`, `Stale` when the
    ///   last cycle timestamp is missing or older than
    ///   [`REGULATION_STALE_AFTER`], otherwise `Live`.
    /// - `loop_model`: `NotProducing` if `total_cycles == 0`, `Stalled` when
    ///   the latest cycle left deviations with no typed disposition (the
    ///   sensed-but-dropped defect class) or when a typed disposition's
    ///   delivery was not retained (the computed-but-not-delivered defect
    ///   class), `Producing` otherwise — the chain met its cycle's demand,
    ///   which includes the zero-deviation homeostatic cycle. Skill-feedback
    ///   delivery failures from this loop's own act phase count as unmet
    ///   demand too: computed-but-undelivered feedback is a live defect.
    /// - `panel_absence`: `Idle` before the first cycle, otherwise the sensor
    ///   bus reading (`Empty` for full measurement, `Partial` for mixed
    ///   measurement/no-data coverage, `Idle` when every source is quiet,
    ///   `Fault` for a configured source that could not be read, `Unknown`
    ///   when the reading itself is unavailable).
    /// - `outcome_trust`: `Unverified`; acceptance cannot establish causal efficacy.
    fn compute_loop_view(
        regulation_health: &hkask_types::regulation::RegulationHealth,
        sensor_reading: crate::loops::SenseReading,
        delivery_failures: u64,
    ) -> crate::loops::LoopView {
        use crate::loops::{LivenessTrust, LoopModel, OutcomeTrust, SenseReading};

        let total_cycles = regulation_health.total_cycles;

        // Liveness: has the writer run recently? A timestamped cycle older than
        // the staleness threshold (or a legacy health record with none) is
        // not evidence of a live loop, so it cannot carry a healthy reading.
        let stale = total_cycles > 0
            && regulation_health
                .last_cycle_completed_at
                .as_ref()
                .is_none_or(|completed| {
                    chrono::Utc::now().signed_duration_since(*completed) > REGULATION_STALE_AFTER
                });
        let liveness_trust = if total_cycles == 0 {
            LivenessTrust::NeverRun
        } else if stale {
            LivenessTrust::Stale
        } else {
            LivenessTrust::Live
        };

        // Loop model: does the chain meet the cycle's demand? A cycle whose
        // deviations all received typed dispositions — including the
        // zero-deviation homeostatic cycle — met its demand only when those
        // dispositions were also retained. A sensed-but-dropped deviation or
        // a computed-but-undelivered alert is a live defect, not "not enough
        // data".
        let loop_model = if total_cycles == 0 {
            LoopModel::NotProducing
        } else if regulation_health.last_cycle_undispositioned > 0
            || regulation_health.last_cycle_delivery_failures > 0
            || delivery_failures > 0
        {
            LoopModel::Stalled
        } else if regulation_health.last_cycle_deviations > 0 {
            LoopModel::Escalating
        } else {
            LoopModel::Producing
        };

        // Panel absence: preserve the distinction the sensor bus reports.
        // Before the first cycle the loop has not ticked; after it, Fault,
        // Partial, or Idle must not be flattened into a real zero.
        let panel_absence = if total_cycles == 0 {
            SenseReading::Idle
        } else {
            sensor_reading
        };

        // Observational acceptance is not causal evidence that advice worked.
        let outcome_trust = OutcomeTrust::Unverified;

        crate::loops::LoopView::new(loop_model, panel_absence, outcome_trust, liveness_trust)
    }

    /// Execute one sense→compare→compute→act cycle.
    pub async fn tick(&self) {
        // ── Sense ──────────────────────────────────────────────────────
        let ledger = self.ledger.read().await;
        let ledger_health = ledger.health().await;
        let regulation_health = ledger.regulation_health().await;
        let drift_alerts = self.sense_feedback_drift(&ledger).await;
        let native_first_rate = ledger.native_first_rate().await;
        let neurosymbolic_summary = ledger.neurosymbolic_summary().await;
        let turn_cost_summary = ledger.turn_cost_summary().await;
        drop(ledger); // release the read lock before acting

        let sensor_coverage = self.sensor_coverage.read().clone();
        let sensor_reading = sensor_coverage.reading();
        let delivery_coverage = regulation_health.last_cycle_delivery_coverage;
        let outcome_coverage = regulation_health.last_cycle_outcome_coverage;
        let outcome_pending = regulation_health.last_cycle_outcome_pending;
        let outcome_not_applicable = regulation_health.last_cycle_outcome_not_applicable;
        let outcome_unknown = regulation_health.last_cycle_outcome_unknown;
        let mut snapshot = HealthSnapshot {
            timestamp: chrono::Utc::now(),
            inference_forecast: self.inference_forecast.read().clone(),
            variety_deficit: ledger_health.overall_deficit,
            critical_alerts: ledger_health.critical_count,
            loop_view: Self::compute_loop_view(&regulation_health, sensor_reading, 0),
            ledger_health,
            regulation_health,
            sensor_coverage,
            delivery_coverage,
            outcome_coverage,
            outcome_pending,
            outcome_not_applicable,
            outcome_unknown,
            // Filled in after `compare` produces the alerts below.
            escalation_count: 0,
            metacognition_delivery_failures: 0,
            native_first_rate,
            neurosymbolic_summary,
            turn_cost_summary,
        };

        // ── Compare + Compute ──────────────────────────────────────────
        let mut alerts = self.compare(&snapshot);
        alerts.extend(drift_alerts);
        snapshot.escalation_count = alerts.len();

        // ── Act ────────────────────────────────────────────────────────
        let delivery = self.act(&snapshot, &alerts).await;
        snapshot.metacognition_delivery_failures = delivery.lost;
        // The act phase can discover a delivery failure; recompute the
        // composite reading so the stored snapshot does not report healthy
        // feedback that never reached its review surface.
        snapshot.loop_view =
            Self::compute_loop_view(&snapshot.regulation_health, sensor_reading, delivery.lost);

        // Store the snapshot for external queries.
        *self.last_snapshot.write() = Some(snapshot);
    }

    /// Sense feedback drift by trending outcome span success rates per
    /// skill. For each skill with enough outcome spans, splits the recent
    /// history into a current window and a prior window, computes the
    /// success rate for each, and emits a `FeedbackDrift` alert if the
    /// current rate has declined below the configured ratio of the prior
    /// rate.
    ///
    /// This is the automated drift detection layer (Compiled AI gap 2).
    /// It uses the `reg.skill.<id>.outcome` spans emitted by
    /// the inference port (Step 0 of the revised plan).
    async fn sense_feedback_drift(&self, ledger: &RegulationLedger) -> Vec<EscalationAlert> {
        let skill_ids = ledger
            .skill_ids_with_feedback(crate::runtime::SkillPhase::Outcome)
            .await;
        let mut alerts = Vec::new();

        for skill_id in skill_ids {
            let spans = ledger
                .query_skill_feedback(&skill_id, crate::runtime::SkillPhase::Outcome)
                .await;
            let observations = outcome_success_observations(&spans);
            if observations.len() < self.config.feedback_drift_min_samples {
                continue;
            }

            let window = self.config.feedback_drift_window;
            if observations.len() < window * 2 {
                continue;
            }

            // Most recent `window` valid observations = current; the `window`
            // before that = prior. Malformed payloads never form a window.
            let split = observations.len() - window;
            let prior_observations = &observations[split - window..split];
            let current_observations = &observations[split..];

            let prior_rate = observed_rate(prior_observations);
            let current_rate = observed_rate(current_observations);

            // Alert when current rate drops below decline_ratio * prior rate.
            // Guard against prior_rate == 0 (all failures) — no decline to detect.
            if prior_rate > 0.0
                && current_rate < prior_rate * self.config.feedback_drift_decline_ratio
            {
                alerts.push(EscalationAlert {
                    trigger: EscalationTrigger::FeedbackDrift {
                        skill_id: skill_id.clone(),
                    },
                    severity: EscalationSeverity::Warning,
                    value: current_rate,
                    threshold: prior_rate * self.config.feedback_drift_decline_ratio,
                    message: format!(
                        "Skill '{skill_id}' outcome success rate declined from \
                         {:.0}% to {:.0}% (prior window → current window)",
                        prior_rate * 100.0,
                        current_rate * 100.0
                    ),
                    context: json!({
                        "kind": "skill_feedback_drift",
                        "skill_id": skill_id,
                        "channel": "outcome",
                        "prior_rate": prior_rate,
                        "current_rate": current_rate,
                        "threshold": prior_rate * self.config.feedback_drift_decline_ratio,
                        "window": window,
                        "prior_samples": prior_observations.len(),
                        "current_samples": current_observations.len(),
                    }),
                });
            }
        }

        // Also trend valid operator-feedback acceptance observations. A skill can have
        // 100% cascade success but declining operator acceptance (outputs are
        // technically successful but increasingly useless). This catches that
        // case — the outcome channel alone cannot (adversarial review finding 3).
        let op_skill_ids = ledger
            .skill_ids_with_feedback(crate::runtime::SkillPhase::OperatorFeedback)
            .await;
        for skill_id in &op_skill_ids {
            let spans = ledger
                .query_skill_feedback(skill_id, crate::runtime::SkillPhase::OperatorFeedback)
                .await;
            let observations = operator_acceptance_observations(&spans);
            let window = self.config.feedback_drift_window;
            if observations.len() < self.config.feedback_drift_min_samples
                || observations.len() < window * 2
            {
                continue;
            }
            let split = observations.len() - window;
            let prior_rate = observed_rate(&observations[split - window..split]);
            let current_rate = observed_rate(&observations[split..]);
            if prior_rate > 0.0
                && current_rate < prior_rate * self.config.feedback_drift_decline_ratio
            {
                alerts.push(EscalationAlert {
                    trigger: EscalationTrigger::FeedbackDrift {
                        skill_id: skill_id.clone(),
                    },
                    severity: EscalationSeverity::Warning,
                    value: current_rate,
                    threshold: prior_rate * self.config.feedback_drift_decline_ratio,
                    message: format!(
                        "Skill '{skill_id}' operator acceptance rate declined from \
                         {:.0}% to {:.0}% (prior window → current window)",
                        prior_rate * 100.0,
                        current_rate * 100.0
                    ),
                    context: json!({
                        "kind": "skill_feedback_drift",
                        "skill_id": skill_id,
                        "channel": "operator_acceptance",
                        "prior_rate": prior_rate,
                        "current_rate": current_rate,
                        "threshold": prior_rate * self.config.feedback_drift_decline_ratio,
                        "window": window,
                        "prior_samples": window,
                        "current_samples": window,
                    }),
                });
            }
        }

        // System 4 rubric label-validity divergence check (A5 / Sadi et al. 2026,
        // Notes on Architectural Grounding Implication 16): high internal outcome
        // pass rate paired with persistently low operator acceptance indicates
        // rubric/label invalidity rather than transient decline.
        for skill_id in &op_skill_ids {
            let outcome_spans = ledger
                .query_skill_feedback(skill_id, crate::runtime::SkillPhase::Outcome)
                .await;
            let op_spans = ledger
                .query_skill_feedback(skill_id, crate::runtime::SkillPhase::OperatorFeedback)
                .await;
            let op_obs = operator_acceptance_observations(&op_spans);
            let outcome_obs = outcome_success_observations(&outcome_spans);
            let min_out = self.config.label_validity_min_outcome_samples;
            let min_op = self.config.label_validity_min_operator_samples;
            if outcome_obs.len() < min_out || op_obs.len() < min_op {
                continue;
            }
            let recent_out_start = outcome_obs
                .len()
                .saturating_sub(self.config.feedback_drift_window.max(min_out));
            let recent_op_start = op_obs
                .len()
                .saturating_sub(self.config.feedback_drift_window.max(min_op));
            let out_rate = observed_rate(&outcome_obs[recent_out_start..]);
            let op_rate = observed_rate(&op_obs[recent_op_start..]);
            if out_rate >= LABEL_VALIDITY_OUTCOME_RATE_FLOOR
                && op_rate <= LABEL_VALIDITY_OPERATOR_RATE_CEILING
            {
                let already_alerted = alerts.iter().any(|a| {
                    matches!(&a.trigger, EscalationTrigger::LabelValidity { skill_id: id } if id == skill_id)
                });
                if !already_alerted {
                    alerts.push(EscalationAlert {
                        trigger: EscalationTrigger::LabelValidity {
                            skill_id: skill_id.clone(),
                        },
                        severity: EscalationSeverity::Warning,
                        value: op_rate,
                        threshold: LABEL_VALIDITY_OPERATOR_RATE_CEILING,
                        message: format!(
                            "Skill '{skill_id}' label-validity divergence: internal outcome rate \
                             {:.0}% vs operator acceptance {:.0}%",
                            out_rate * 100.0,
                            op_rate * 100.0
                        ),
                        context: json!({
                            "kind": "skill_label_validity",
                            "skill_id": skill_id,
                            "outcome_rate": out_rate,
                            "operator_acceptance_rate": op_rate,
                            "outcome_samples": outcome_obs.len(),
                            "operator_samples": op_obs.len(),
                            "outcome_window": self.config.feedback_drift_window.max(min_out),
                            "operator_window": self.config.feedback_drift_window.max(min_op),
                        }),
                    });
                }
            }
        }

        alerts
    }

    /// Compare the snapshot against thresholds and produce alerts.
    fn compare(&self, snapshot: &HealthSnapshot) -> Vec<EscalationAlert> {
        let mut alerts = Vec::new();

        // Variety deficit check
        if snapshot.variety_deficit > self.config.variety_deficit_threshold {
            let severity = if snapshot.variety_deficit > self.config.variety_deficit_threshold * 2 {
                EscalationSeverity::Critical
            } else {
                EscalationSeverity::Warning
            };
            alerts.push(EscalationAlert {
                trigger: EscalationTrigger::VarietyDeficit,
                severity,
                value: snapshot.variety_deficit as f64,
                threshold: self.config.variety_deficit_threshold as f64,
                message: format!(
                    "Variety deficit {} exceeds threshold {}",
                    snapshot.variety_deficit, self.config.variety_deficit_threshold
                ),
                context: Value::Null,
            });
        }

        // Critical alert count check
        if snapshot.critical_alerts > self.config.critical_alert_threshold {
            alerts.push(EscalationAlert {
                trigger: EscalationTrigger::CriticalAlerts,
                severity: EscalationSeverity::Critical,
                value: snapshot.critical_alerts as f64,
                threshold: self.config.critical_alert_threshold as f64,
                message: format!(
                    "Critical alert count {} exceeds threshold {}",
                    snapshot.critical_alerts, self.config.critical_alert_threshold
                ),
                context: Value::Null,
            });
        }

        alerts
    }

    /// Act on the snapshot and alerts — log, drain incoming CyberneticsLoop alerts.
    async fn act(
        &self,
        snapshot: &HealthSnapshot,
        alerts: &[EscalationAlert],
    ) -> crate::loops::core::DeliveryTally {
        // Log the health snapshot at `debug`. This tick fires every 30s
        // regardless of activity; the structured snapshot is diagnostic, not
        // an actionable signal. Actionable alerts (critical alerts, threshold
        // breaches) are surfaced to the operator via the `ToastAlertSink`,
        // which dispatches them as GPUI toasts independent of log level.
        tracing::debug!(
            target: "reg.curator.metacognition",
            variety_deficit = snapshot.variety_deficit,
            critical_alerts = snapshot.critical_alerts,
            healthy = snapshot.ledger_health.healthy,
            alerts = alerts.len(),
            "Curator metacognition tick"
        );

        // Snapshot the board sink once per tick; never hold the lock across the
        // async delivery call.
        let escalation_sink = self.alert_escalation_sink.read().clone();
        let mut delivery = crate::loops::core::DeliveryTally::default();

        // Log each alert produced by the metacognition loop's own threshold checks.
        for alert in alerts {
            let critical = matches!(alert.severity, EscalationSeverity::Critical);
            match alert.severity {
                EscalationSeverity::Critical => {
                    tracing::warn!(
                        target: "reg.curator.metacognition",
                        trigger = ?alert.trigger,
                        value = alert.value,
                        threshold = alert.threshold,
                        message = %alert.message,
                        "CRITICAL metacognition escalation alert"
                    );
                }
                EscalationSeverity::Warning => {
                    tracing::warn!(
                        target: "reg.curator.metacognition",
                        trigger = ?alert.trigger,
                        value = alert.value,
                        threshold = alert.threshold,
                        message = %alert.message,
                        "Metacognition escalation alert"
                    );
                }
                EscalationSeverity::Info => {
                    tracing::info!(
                        target: "reg.curator.metacognition",
                        trigger = ?alert.trigger,
                        message = %alert.message,
                        "Info alert"
                    );
                }
            }
            // Forward critical alerts to the user-facing sink. The sink
            // is best-effort; a missing or failing sink never breaks the
            // regulation loop.
            if critical && let Some(ref sink) = self.alert_sink {
                sink.on_alert(&AlertEvent {
                    message: alert.message.clone(),
                    critical: true,
                });
            }

            // Skill feedback belongs in the review backlog: it is a
            // human-verification condition, not a transient toast. The
            // condition key is stable per skill/kind so repeated ticks
            // converge on one card; the context carries the rates and
            // sample counts, and no recovery signal (manual review only).
            let board_condition = match &alert.trigger {
                EscalationTrigger::FeedbackDrift { skill_id } => Some((
                    format!("skill_feedback_drift:{skill_id}"),
                    "review the skill's feedback trend and rubric",
                )),
                EscalationTrigger::LabelValidity { skill_id } => Some((
                    format!("skill_label_validity:{skill_id}"),
                    "audit rubric/label validity against operator feedback",
                )),
                _ => None,
            };
            if let Some((condition, next_action)) = board_condition {
                let output = format!("{condition} — {}; {next_action}", alert.message);
                let mut retained = false;
                if let Some(sink) = escalation_sink.as_ref() {
                    let mut context = alert.context.clone();
                    if !context.is_object() {
                        context = json!({});
                    }
                    if let Some(object) = context.as_object_mut() {
                        object.insert("condition".to_string(), json!(condition.clone()));
                        object.insert("next_action".to_string(), json!(next_action));
                    }
                    let confidence = if critical { 1.0 } else { 0.5 };
                    match sink
                        .try_persist_alert(&output, confidence, &context.to_string())
                        .await
                    {
                        Ok(crate::AlertDeliveryOutcome::Confirmed(_)) => retained = true,
                        Ok(crate::AlertDeliveryOutcome::Attempted) => {
                            tracing::warn!(
                                target: "reg.curator.metacognition",
                                condition = %condition,
                                "Skill feedback alert was only attempted, not confirmed"
                            );
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "reg.curator.metacognition",
                                condition = %condition,
                                %error,
                                "Failed to deliver skill feedback alert to the review board"
                            );
                        }
                    }
                }
                delivery.record(retained);
            }
        }

        // Drain incoming alerts from the CyberneticsLoop (close the loop).
        // These are alerts the CyberneticsLoop's algedonic manager produced
        // during its own tick cycle — forwarded to the metacognition loop
        // for observability and user-facing surfacing.
        if let Some(ref rx) = self.alert_rx {
            let mut rx_guard = rx.lock().await;
            while let Ok(alert) = rx_guard.try_recv() {
                tracing::warn!(
                    target: "reg.curator.metacognition",
                    domain = %alert.domain,
                    deficit = alert.deficit,
                    threshold = alert.threshold,
                    severity = ?alert.severity,
                    message = %alert.message,
                    "CyberneticsLoop algedonic alert received"
                );
                // Forward critical CyberneticsLoop alerts to the same
                // user-facing sink so well exhaustion and variety
                // deficits escalate to the user, not just the logs.
                if alert.is_critical()
                    && let Some(ref sink) = self.alert_sink
                {
                    sink.on_alert(&AlertEvent {
                        message: alert.message,
                        critical: true,
                    });
                }
            }
        }

        delivery
    }

    /// Get the last health snapshot synchronously (blocking RwLock read).
    ///
    /// Uses `parking_lot::RwLock::read()` which parks the current thread
    /// until the lock is available. Safe to call from a sync context.
    pub fn last_snapshot_blocking(&self) -> Option<HealthSnapshot> {
        self.last_snapshot.read().clone()
    }
}

/// Extract valid automated outcome observations. The writer contract is
/// `{"success": bool, ...}`; malformed or missing values are unavailable,
/// never failed work, and do not enter windows or denominators.
fn outcome_success_observations(spans: &[StoredSkillSpan]) -> Vec<bool> {
    spans
        .iter()
        .filter_map(|span| {
            span.payload
                .get("success")
                .and_then(|value| value.as_bool())
        })
        .collect()
}

/// Compute the operator acceptance rate from valid operator-feedback spans.
/// The writer contract is `{"accepted": bool, "note"?: string}`. Malformed
/// payloads are unavailable observations and do not count as rejection or enter
/// the denominator. Returns `None` when no valid disposition was observed.
fn operator_acceptance_observations(spans: &[StoredSkillSpan]) -> Vec<bool> {
    spans
        .iter()
        .filter_map(|span| OperatorFeedbackObservation::from_payload(&span.payload))
        .map(|observation| observation.accepted)
        .collect()
}

fn observed_rate(observations: &[bool]) -> f64 {
    let observed = observations.iter().filter(|observed| **observed).count();
    observed as f64 / observations.len() as f64
}
#[cfg(test)]
mod tests;
