//! Signal types — metrics, afferent signals, deviations, and deviation direction.
//!
//! These types depend only on the loop-view `LoopId`/`SenseReading` vocabulary,
//! serde, and chrono.

use super::core::LoopId;

/// Declare the metric enum, its wire name, and its exhaustive test iteration
/// order from one table. The table is the single source of truth: the serde
/// name, `as_str`, and the wire-name consistency test cannot drift apart.
macro_rules! signal_metric {
    (
        $(
            $(#[$meta:meta])*
            $variant:ident => $name:literal
        ),+ $(,)?
    ) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        pub enum SignalMetric {
            $(
                $(#[$meta])*
                #[serde(rename = $name)]
                $variant,
            )+
        }

        impl SignalMetric {
            /// Every metric in declaration order, for exhaustive tests.
            #[cfg(test)]
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Returns the snake_case wire name for this metric.
            pub const fn as_str(&self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }
        }
    };
}

signal_metric! {
    /// Raw variety deficit count (Cybernetics Loop 6)
    VarietyDeficit => "variety_deficit",
    // StorageUsage removed 2026-09-08 with the budget teardown (operator
    // ruling 2026-09-04): it was h_mem_count / storage_budget — a budget-framed
    // duplicate of TripleCount (h_mem_count vs an absolute set-point), and the
    // budget constant backed deprecated count-based enforcement.
    /// Memory life S in days (Memory Loop 2).
    /// Wozniak-Gorzelanczyk (1995) forgetting curve: R(t) = exp(-t/S).
    /// Default 90 days (`hkask_memory::DEFAULT_MEMORY_LIFE_DAYS`).
    /// Configurable via HKASK_MEMORY_LIFE_DAYS.
    MemoryLife => "memory_life",
    /// h_mem count (Memory Loop 2)
    TripleCount => "triple_count",
    /// Low-confidence h_mem count (Memory Loop 2)
    LowConfidenceCount => "low_confidence_count",

    /// Circuit breaker state 0.0/1.0 (Inference Loop 1)
    CircuitBreakerState => "circuit_breaker_state",

    /// Model availability 0.0/1.0 (Inference Loop 1)
    InferenceModelAvailable => "inference_model_available",
    /// Advisory inference-health forecast score 0.0/1.0 (Inference Loop 1).
    /// Lower is healthier; Notify-only, never an actuator.
    InferenceHealthForecast => "inference_health_forecast",
    /// Context server health fraction 0.0/1.0 (Cybernetics Loop 6).
    /// 1.0 = all registered context servers are Running; 0.0 = all are
    /// stuck in Starting, Error, or AuthRequired. The set-point is 1.0.
    /// Without this metric the loop reports `signal_count=0` while every
    /// MCP server is hung on `initialize` — the blind-feedback-loop trap.
    ContextServerHealth => "context_server_health",
    /// OCR silent-failure count in the recent window (Cybernetics Loop 6).
    /// Empty LLM OCR output on a page — the dead-but-responsive-endpoint
    /// signature (HTTP 200 with empty content). Sensed from the corpus
    /// server's cross-process health file. Set-point 0.0; any positive
    /// count is a deviation. Without this metric the loop reports
    /// `signal_count=0` during an OCR silent-failure storm because the
    /// warns live in the corpus subprocess's tracing, not the loop's
    /// ledger/DB state — the same blind-feedback-loop trap.
    OcrSilentFailures => "ocr_silent_failures",
    /// Actionable algedonic alert count — Warning or Critical entries in
    /// the in-memory log (Cybernetics Loop 6). Info diagnostics don't count.
    AlgedonicEvents => "algedonic_events",
    /// Algedonic log approaching cap (Cybernetics Loop 6).
    /// 1.0 when the in-memory alert log is ≥ 80% of its cap, 0.0 otherwise.
    /// The operator (or the `gemba-walk` skill) should review and clear
    /// reviewed entries before they are evicted unread.
    AlgedonicLogApproachingCap => "algedonic_log_approaching_cap",
    /// Pending escalation count (Curation Loop 5)
    PendingEscalations => "pending_escalations",
    /// Consolidation candidate count (Memory consolidation bridge)
    ConsolidationCandidates => "consolidation_candidates",
    /// Metacognition critical alert count (Curation Loop 5)
    MetacognitionCriticalAlerts => "metacognition_critical_alerts",
    /// Stuck experimentation-registry experiment count (Cybernetics Loop 6; §P8.9 step 1).
    /// Running experiments unresolved past the stale set point (D-3:
    /// 7 days) or with their whole declared budget recorded but no verdict.
    /// Sensed from the experimentation registry's health snapshot via the bridge
    /// source. Set-point 0.0; any positive count is a deviation — without
    /// this metric the loop reports `signal_count=0` while experiments sit
    /// unresolved forever (the blind-feedback-loop trap).
    ExperimentationStuckExperiments => "experimentation_stuck_experiments",

    // MetacognitionVarietyDeficit removed 2026-08-30 — a pure duplicate of
    // VarietyDeficit (same ledger `overall_deficit`, same Escalate→Curation
    // rule); wiring it would have double-escalated the same number.
    // ActionIneffective / RegulatoryPlateau / ActionDecisionBlocked removed
    // with it — superseded by direct plateau/blocked escalations persisted to
    // the review queue and sensed as PendingEscalations.
    /// Tool reliability: success probability has dropped below threshold.
    /// 0.0 = 0% success rate, 1.0 = 100% success rate.
    /// Set-point: reliability_threshold (default 0.80).
    ToolReliability => "tool_reliability",
    /// Native-first rate: the fraction of completed substantive agent turns
    /// that used zero kask instruments — no context-server (MCP) tool call
    /// and none of the host default instruments (`lisp_eval`,
    /// `render_template`, `skill`). Report-only since 2026-11-17: the
    /// alerting rule was retired so ordinary editor-native coding does not
    /// page the operator. The metric stays decodable for historical spans
    /// and the `curator_status` readout.
    NativeFirstRate => "native_first_rate",
}

impl std::fmt::Display for SignalMetric {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Per-metric sense coverage for one sensor-bus pass.
///
/// The three lists are mutually exclusive because `SensorBus` registers one
/// provider per metric. Keeping the metric identities prevents a quiet
/// channel from being confused with a broken one and lets the status surface
/// name exactly what was measured.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SensorCoverage {
    /// Providers that returned a real measurement, including a healthy zero.
    pub measured: Vec<SignalMetric>,
    /// Providers that legitimately had nothing to report in this window,
    /// each carrying the one reason its sensor could actually determine.
    pub no_data: Vec<UnobservedMetric>,
    /// Configured providers whose source could not be read.
    pub unavailable: Vec<SignalMetric>,
}

/// Why one metric appears in [`SensorCoverage::no_data`].
///
/// The vocabulary is limited to what a sensor can distinguish where it reports.
/// `NoData` is emitted in three places: the tool-reliability aggregate, the
/// context-server health sensor with no registered servers, and the
/// inference-health forecaster before it has `min_samples` (which also covers an
/// ignored out-of-order snapshot). All three can say that no observation was
/// available; only the tool-reliability aggregate can also say that
/// observations existed and fell below the sample floor. A sensor must not claim
/// a cause it did not determine — in particular "the sensor is not wired" is
/// not observable here: an unregistered metric is absent from every coverage
/// list rather than present as `NoData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoDataReason {
    /// No observation was available this cycle: zero operations, no registered
    /// subjects, insufficient history, or an ignored out-of-order snapshot.
    NoObservationsAvailable,
    /// Observations exist, but none met the required minimum-sample floor.
    BelowSampleFloor,
}

impl NoDataReason {
    /// Every reason in declaration order, for exhaustive tests.
    #[cfg(test)]
    pub const ALL: &'static [Self] = &[Self::NoObservationsAvailable, Self::BelowSampleFloor];

    /// Returns the snake_case wire name for this reason.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::NoObservationsAvailable => "no_observations_available",
            Self::BelowSampleFloor => "below_sample_floor",
        }
    }
}

/// One metric with no current measurement, and the reason that held.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnobservedMetric {
    pub metric: SignalMetric,
    pub reason: NoDataReason,
}

impl SensorCoverage {
    /// Collapse coverage to the aggregate sense-input reading. `Fault` is
    /// conservative: any unreadable configured source wins. `Partial` keeps
    /// mixed measurement/no-data coverage distinct from both a fully measured
    /// set and a wholly quiet one.
    pub fn reading(&self) -> super::core::SenseReading {
        if !self.unavailable.is_empty() {
            super::core::SenseReading::Fault
        } else if self.measured.is_empty() {
            super::core::SenseReading::Idle
        } else if self.no_data.is_empty() {
            super::core::SenseReading::Empty
        } else {
            super::core::SenseReading::Partial
        }
    }
}

/// Afferent signal from a loop's sensing phase.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Signal {
    pub source: LoopId,
    pub metric: SignalMetric,
    pub value: f64,
    pub set_point: f64,
    pub timestamp: chrono::DateTime<chrono::Utc>,
}

impl Signal {
    /// Evidence must describe the current observation window, not an old sample
    /// or a future timestamp. Missing data is represented by no Signal.
    pub fn is_fresh_at(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.value.is_finite()
            && self.set_point.is_finite()
            && self.timestamp <= now
            && self.timestamp
                >= now - chrono::Duration::seconds(crate::OBSERVATION_WINDOW_SECS as i64)
    }

    pub fn is_recovery_trigger(&self) -> bool {
        Deviation::from_signal(self).is_some()
    }

    /// Whether a fresh observation crosses this original trigger's threshold
    /// back toward health. Neither missing nor non-finite data proves recovery.
    pub fn recovered_by(&self, current: &Signal) -> bool {
        self.is_recovery_trigger()
            && self.metric == current.metric
            && current.timestamp >= self.timestamp
            && current.value.is_finite()
            && self.set_point.is_finite()
            && if self.value < self.set_point {
                current.value >= self.set_point
            } else if self.value > self.set_point {
                current.value <= self.set_point
            } else {
                false
            }
    }

    pub fn new(source: LoopId, metric: SignalMetric, value: f64, set_point: f64) -> Self {
        Self {
            source,
            metric,
            value,
            set_point,
            timestamp: chrono::Utc::now(),
        }
    }
}

/// Deviation detected when comparing a signal against its set-point.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Deviation {
    pub signal: Signal,
    pub magnitude: f64,
    pub direction: DeviationDirection,
}

impl Deviation {
    pub fn from_signal(signal: &Signal) -> Option<Self> {
        if !signal.value.is_finite() || !signal.set_point.is_finite() {
            return None;
        }
        let diff = signal.value - signal.set_point;
        // Exhaustive with no `_` arm: a new SignalMetric variant fails this
        // match until its healthy side is declared. The former `_ => false`
        // fallthrough read ANY non-zero diff — in either direction — as a
        // deviation for every metric outside the two named groups, which
        // misread the HEALTHY side of higher-is-worse ratios as deviations:
        // a native-first rate below its threshold produced a permanent
        // BelowSetPoint deviation that no policy rule could disposition
        // (the weeks-long `deviations: 1, advisories_computed: 0,
        // delivery_coverage 0.0` signature, observed live through
        // 2026-11-02), and a count under a configured tolerance did the
        // same for the count family.
        let healthy = match signal.metric {
            // Higher-is-healthy: value at or above the set point is healthy;
            // a shortfall deviates BelowSetPoint.
            SignalMetric::ContextServerHealth
            | SignalMetric::ToolReliability
            | SignalMetric::InferenceModelAvailable
            | SignalMetric::MemoryLife => diff >= 0.0,
            // Lower-is-healthy: value at or below the set point is healthy.
            // For the count family (set point 0) only zero is healthy; for
            // higher-is-worse ratios (NativeFirstRate) readings BELOW the
            // threshold are the healthy side, never a deviation.
            SignalMetric::VarietyDeficit
            | SignalMetric::OcrSilentFailures
            | SignalMetric::TripleCount
            | SignalMetric::LowConfidenceCount
            | SignalMetric::ConsolidationCandidates
            | SignalMetric::AlgedonicEvents
            | SignalMetric::AlgedonicLogApproachingCap
            | SignalMetric::PendingEscalations
            | SignalMetric::MetacognitionCriticalAlerts
            | SignalMetric::ExperimentationStuckExperiments
            | SignalMetric::NativeFirstRate
            | SignalMetric::CircuitBreakerState
            | SignalMetric::InferenceHealthForecast => diff <= 0.0,
        };
        if healthy || diff.abs() < f64::EPSILON {
            return None;
        }
        Some(Self {
            signal: signal.clone(),
            magnitude: diff.abs(),
            direction: if diff > 0.0 {
                DeviationDirection::AboveSetPoint
            } else {
                DeviationDirection::BelowSetPoint
            },
        })
    }
}

/// Direction of a deviation relative to the set-point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum DeviationDirection {
    AboveSetPoint,
    BelowSetPoint,
}

#[cfg(test)]
mod tests;
