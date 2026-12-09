//! Typed central regulation dispositions and evidence payloads.

use super::core::LoopId;
use super::signals::SignalMetric;
use hkask_types::EscalationSeverity;

/// Typed regulation data — replaces the previous `serde_json::Value` pass-through.
///
/// Each variant corresponds to a regulation reason. The `#[serde(tag = "reason")]`
/// encoding makes the serialized JSON self-describing — consumers read the
/// `reason` field directly.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum RegulationData {
    /// Variety deficit exceeded threshold.
    VarietyDeficitExceeded { deficit: f64, threshold: f64 },

    // Wallet and SeamCoverage data variants removed 2026-08-30 with their
    // policy rules — residuals of the deleted wallet module (219c74b180)
    // and a never-built seam watcher.
    /// Tool reliability degraded below threshold.
    ToolReliabilityDegraded { reliability: f64, threshold: f64 },
    /// Context-server fleet health degraded — some registered servers are
    /// stuck in `Starting` or `Error` instead of `Running`.
    ///
    /// Carries the fleet snapshot at escalation time as reviewable trigger
    /// evidence. `healthy_count` / `total_count` come from
    /// `ContextServerHealthSource` when the advisory is built.
    ContextServerFleetHealth {
        healthy_count: u64,
        total_count: u64,
    },
    /// OCR silent failures exceeded the set-point (0) — the corpus OCR
    /// endpoint returned empty output on page(s) within the recent window.
    ///
    /// Carries the count at escalation time as quantitative trigger evidence
    /// for the advisory. Subsequent sensing may show that the condition
    /// recovered, but recovery alone does not establish that advice worked.
    OcrSilentFailuresExceeded { count: f64, threshold: f64 },
    /// Stuck experiments exceeded the set-point (0) — running
    /// experiments unresolved past the stale set point (D-3) or with their
    /// whole declared budget recorded but no verdict.
    ///
    /// Carries the count at escalation time; the alert's error context
    /// carries the stuck experiment ids (re-read from
    /// `ExperimentationHealthSource` at delivery), so the board card names the
    /// experiments to unstick.
    ExperimentationStuckExperimentsExceeded { count: f64, threshold: f64 },
    /// Decode-only remnant of the retired native-first-rate alerting rule
    /// (2026-11-17). No policy rule constructs this variant; it remains so
    /// historical serialized `RegulationData` rows still deserialize.
    NativeFirstRateExceeded { rate: f64, threshold: f64 },

    /// No typed regulation data — used for non-regulation actions.
    #[serde(rename = "no_data")]
    #[default]
    NoData,
}

impl RegulationData {
    /// Whether this variant's deviation is the value falling *below* its
    /// threshold (a floor metric), as opposed to rising above it (a ceiling
    /// metric).
    ///
    /// Alert wording must follow the direction or the message lies about
    /// the deviation: tool reliability and energy remaining are floors, and
    /// the previous shared "exceeds" verb read a reliability of 0 against
    /// a 0.80 floor as "value 0 exceeds threshold 80". Only meaningful for
    /// variants that carry a threshold pair (those where
    /// `regulation_policy::extract_deficit_threshold` returns `Some`) —
    /// the rest never reach verb selection.
    pub fn below_threshold_is_bad(&self) -> bool {
        matches!(self, RegulationData::ToolReliabilityDegraded { .. })
    }
}

/// Typed parameters for a loop action.
///
/// Replaces `serde_json::Value` to make the required `reason` field
/// type-safe and compile-time verifiable. Extra structured data is
/// stored in `data` for observation/metrics. `reason` remains the
/// human-readable disposition identity; fidelity is computed from the
/// typed metric, never by parsing this string.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegulatoryActionParams {
    /// Human-readable reason for the action (required for observability).
    pub reason: String,
    /// Typed regulation data (non-regulation actions use `RegulationData::NoData`).
    #[serde(default)]
    pub data: RegulationData,
}

impl RegulatoryActionParams {
    /// Create parameters with just a reason (no regulation data).
    pub fn reason(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            data: RegulationData::NoData,
        }
    }

    /// Create parameters with reason + typed regulation data.
    pub fn with_data(reason: impl Into<String>, data: RegulationData) -> Self {
        Self {
            reason: reason.into(),
            data,
        }
    }
}

impl std::fmt::Display for RegulatoryActionParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.data {
            RegulationData::NoData => write!(f, "{}", self.reason),
            _ => write!(f, "{} {:?}", self.reason, self.data),
        }
    }
}

/// Central disposition produced by a loop's compute phase.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegulatoryAction {
    pub target: LoopId,
    pub action_type: ActionType,
    pub parameters: RegulatoryActionParams,
    /// The sensor metric this action targets, when the action arose from a
    /// measurable signal. `None` is deliberate for event-only escalations
    /// (for example an observation gap or permanent inference failure):
    /// they are manual-review conditions and must not acquire a recovery
    /// signal by parsing their reason string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<SignalMetric>,
    /// Severity carried by the policy disposition. Event-only escalations
    /// default to Critical; policy rules set their own severity.
    #[serde(default)]
    pub severity: EscalationSeverity,
}

impl RegulatoryAction {
    /// Create an event-only action with no measurable recovery metric.
    pub fn new(
        target: LoopId,
        action_type: ActionType,
        parameters: RegulatoryActionParams,
    ) -> Self {
        Self {
            target,
            action_type,
            parameters,
            metric: None,
            severity: EscalationSeverity::Critical,
        }
    }

    /// Set the disposition's severity.
    #[must_use]
    pub fn with_severity(mut self, severity: EscalationSeverity) -> Self {
        self.severity = severity;
        self
    }

    /// Create an action tied to the sensor metric that produced it.
    pub fn with_metric(
        target: LoopId,
        action_type: ActionType,
        parameters: RegulatoryActionParams,
        metric: SignalMetric,
    ) -> Self {
        Self {
            target,
            action_type,
            parameters,
            metric: Some(metric),
            severity: EscalationSeverity::Critical,
        }
    }
}

/// Truthful dispositions the central regulation loop can execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ActionType {
    /// Route an evidence-bearing condition to Curation/human review.
    Escalate,
    /// Record an informational observation without intervention.
    Notify,
}
