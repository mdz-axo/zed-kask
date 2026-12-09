//! RegulationPolicy — data-driven per-metric regulation rules
//!
//! Consolidates the per-metric action mappings, severity thresholds,
//! and classification thresholds that were previously scattered across
//! `cybernetics_loop.rs`. Each `RegulationRule` defines what actions
//! to take when a specific metric deviates in a specific direction.

use crate::loops::{
    ActionType, Deviation, DeviationDirection, LoopId, RegulationData, SignalMetric,
};

/// Identifies why a regulation action was proposed.
///
/// Replaces string matching in `build_regulation_action` — the compiler
/// now verifies that every policy-table entry has a corresponding dispatch
/// arm (or falls through to the generic `_` arm).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RegulationReason {
    VarietyDeficitExceeded,

    ToolReliabilityDegraded,
    /// The memory-store growth breach: sheddable-tier h_mem count (turn
    /// storage + goal events) above `triple_count_max` — the sheddable tiers
    /// have outgrown the ~3-day therapy forgetting-valve cadence. The
    /// additive-by-design knowledge layer is exempt (algedonic card
    /// 33b0eebb, option (A), 2026-10-18). Escalates through the standard
    /// algedonic path (card class `memory_store_growth`); see the
    /// `TripleCount` rule in `RegulationPolicy::default` and the ceiling's
    /// definition at `set_points::DEFAULT_TRIPLE_COUNT_MAX` (algedonic card
    /// c148d75d).
    MemoryStoreGrowth,
    LowConfidenceCountObserved,
    ConsolidationCandidatesObserved,
    PendingEscalationsObserved,
    AlgedonicEventsExceeded,
    /// The in-memory algedonic alert log is approaching its cap. The operator
    /// (or the `algedonic-review` skill) should review and clear reviewed
    /// entries before they are evicted unread.
    AlgedonicLogApproachingCap,
    MetacognitionCriticalAlerts,
    MemoryLifeLow,
    CircuitBreakerOpen,
    ModelUnavailable,
    InferenceHealthForecastAdvisory,
    ContextServerFleetDegraded,
    OcrSilentFailuresExceeded,
    ExperimentationStuckExperimentsExceeded,
}

impl RegulationReason {
    /// The wire-format string used in `RegulatoryActionParams` and logs.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::VarietyDeficitExceeded => "variety_deficit_exceeded",

            Self::ToolReliabilityDegraded => "tool_reliability_degraded",
            Self::MemoryStoreGrowth => "memory_store_growth",
            Self::LowConfidenceCountObserved => "low_confidence_count_observed",
            Self::ConsolidationCandidatesObserved => "consolidation_candidates_observed",
            Self::PendingEscalationsObserved => "pending_escalations_observed",
            Self::AlgedonicEventsExceeded => "algedonic_events_exceeded",
            Self::AlgedonicLogApproachingCap => "algedonic_log_approaching_cap",
            Self::MetacognitionCriticalAlerts => "metacognition_critical_alerts",
            Self::MemoryLifeLow => "memory_life_low",
            Self::CircuitBreakerOpen => "circuit_breaker_open",
            Self::ModelUnavailable => "model_unavailable",
            Self::InferenceHealthForecastAdvisory => "inference_health_forecast_advisory",
            Self::ContextServerFleetDegraded => "context_server_fleet_degraded",
            Self::OcrSilentFailuresExceeded => "ocr_silent_failures_exceeded",
            Self::ExperimentationStuckExperimentsExceeded => {
                "experimentation_stuck_experiments_exceeded"
            }
        }
    }
}

/// A typed regulation disposition selected for a deviation.
#[derive(Debug, Clone)]
pub(crate) struct ProposedAction {
    pub target: LoopId,
    pub action_type: ActionType,
    pub reason: RegulationReason,
}

impl ProposedAction {
    /// Severity for the disposition. Escalations that threaten viability or
    /// correctness are Critical; degradations are Warning; observational
    /// Notify reasons are Info. This replaces the former hardcoded Critical
    /// on every policy escalation.
    pub(crate) fn severity(&self) -> hkask_types::EscalationSeverity {
        use hkask_types::EscalationSeverity;
        match self.reason {
            RegulationReason::VarietyDeficitExceeded
            | RegulationReason::CircuitBreakerOpen
            | RegulationReason::ModelUnavailable
            | RegulationReason::MetacognitionCriticalAlerts => EscalationSeverity::Critical,
            RegulationReason::ToolReliabilityDegraded
            | RegulationReason::MemoryStoreGrowth
            | RegulationReason::AlgedonicEventsExceeded
            | RegulationReason::AlgedonicLogApproachingCap
            | RegulationReason::MemoryLifeLow
            | RegulationReason::ContextServerFleetDegraded
            | RegulationReason::OcrSilentFailuresExceeded
            | RegulationReason::ExperimentationStuckExperimentsExceeded => {
                EscalationSeverity::Warning
            }
            RegulationReason::LowConfidenceCountObserved
            | RegulationReason::ConsolidationCandidatesObserved
            | RegulationReason::PendingEscalationsObserved
            | RegulationReason::InferenceHealthForecastAdvisory => EscalationSeverity::Info,
        }
    }
}

/// A single regulation rule: when `metric` deviates in `direction`,
/// produce `proposed` actions with the given severity classification.
pub(crate) struct RegulationRule {
    pub metric: SignalMetric,
    pub direction: DeviationDirection,
    /// The proposed actions for this rule (a slice so a rule can propose
    /// more than one; every current rule proposes exactly one).
    pub proposed: &'static [ProposedAction],
}

/// Consolidates all per-metric regulation rules.
///
/// Fuel source: declaration of what actions to propose when a metric
/// deviates. Runtime concerns (substitution ladders, throttle modes)
/// are handled by the caller in `compute()`.
pub(crate) struct RegulationPolicy {
    rules: Vec<RegulationRule>,
}

impl RegulationPolicy {
    /// Build the default regulation policy with all currently-supported rules.
    ///
    /// Covers every `SignalMetric` variant a sensor can emit per ADR-056
    /// (Ashby's Law closure) — pinned by
    /// `every_signal_metric_has_a_rule_or_documented_allowlist_entry`, which
    /// also carries the no-producer variants with their reasons. Metrics
    /// are categorized by cybernetic role:
    /// - **Notify** (observational, no regulation needed)
    /// - **Escalate** (meta-regulatory, route to Curation)
    /// - **Domain-specific** (Calibrate/Throttle/CircuitBreak/Prune)
    pub fn default() -> Self {
        use ActionType::*;
        use DeviationDirection::*;
        use LoopId::*;
        // Explicit SignalMetric imports for the names that also exist as
        // RegulationReason variants — explicit imports shadow the glob and
        // resolve the ambiguity.
        use RegulationReason::*;
        use SignalMetric::{AlgedonicLogApproachingCap, MetacognitionCriticalAlerts, *};

        Self {
            rules: vec![
                // ── Variety (Cybernetics Loop 6) ──
                RegulationRule {
                    metric: VarietyDeficit,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: VarietyDeficitExceeded,
                    }],
                },
                // ── Wallet and Seam Coverage rules removed 2026-08-30 —
                // residuals of the deleted wallet module (219c74b180) and a
                // never-built seam watcher. No sensor ever emitted these
                // metrics; the rules could never fire.
                // ── Tool Reliability (Cybernetics Loop 6) ──
                RegulationRule {
                    metric: ToolReliability,
                    direction: BelowSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: ToolReliabilityDegraded,
                    }],
                },
                // ── Memory-store growth (the forgetting-valve breach) → Escalate ──
                // `TripleCount` is the memory-store growth sensor: SHEDDABLE-tier
                // h_mem count (turn storage + goal events — the tiers with
                // forgetting valves) above `triple_count_max` means a valve has
                // stalled past the ~3-day therapy forgetting-valve cadence (the
                // verified curator-process|therapy_forgetting_valve_cadence lesson,
                // confidence 0.891 — measured 2026-10-08: the store grew 218 →
                // 2,863 rows over ~30 days with the lesson unfollowed). The
                // additive-by-design knowledge layer is exempt — its growth is
                // distillation working, not a valve stall (algedonic card
                // 33b0eebb, option (A), 2026-10-18). The
                // breach escalates through the standard algedonic path (card
                // class `memory_store_growth`) so the operator sees it in the
                // next review walk and a therapy session runs — a Notify here
                // repeated the habit failure mode this sensor exists to close
                // (algedonic card c148d75d; cadence decision on card 1c02ef3c,
                // metric (a)). The sensor reads state (count vs ceiling), never
                // events, so a therapy session that reduces the count is the
                // response, not a new breach.
                RegulationRule {
                    metric: TripleCount,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: MemoryStoreGrowth,
                    }],
                },
                // ── Category A: Observational metrics → Notify (no regulation needed) ──
                RegulationRule {
                    metric: LowConfidenceCount,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Notify,
                        reason: LowConfidenceCountObserved,
                    }],
                },
                RegulationRule {
                    metric: ConsolidationCandidates,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Notify,
                        reason: ConsolidationCandidatesObserved,
                    }],
                },
                RegulationRule {
                    metric: PendingEscalations,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Notify,
                        reason: PendingEscalationsObserved,
                    }],
                },
                // ── Category B: Meta-regulatory metrics → Escalate to Curation ──
                RegulationRule {
                    metric: AlgedonicEvents,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: AlgedonicEventsExceeded,
                    }],
                },
                RegulationRule {
                    metric: AlgedonicLogApproachingCap,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: RegulationReason::AlgedonicLogApproachingCap,
                    }],
                },
                RegulationRule {
                    metric: MetacognitionCriticalAlerts,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: RegulationReason::MetacognitionCriticalAlerts,
                    }],
                },
                // MetacognitionVarietyDeficit / ActionIneffective /
                // RegulatoryPlateau / ActionDecisionBlocked rules removed
                // 2026-08-30 — superseded duplicates. MetacognitionVarietyDeficit
                // duplicated VarietyDeficit (same ledger overall_deficit,
                // same Escalate→Curation rule); the three action metrics were
                // superseded by direct plateau/blocked escalations persisted
                // to the review queue and sensed as PendingEscalations.
                // ── Category C: Domain-specific regulation ──
                // MemoryLife (Memory Loop 2) → Escalate
                RegulationRule {
                    metric: MemoryLife,
                    direction: BelowSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: MemoryLifeLow,
                    }],
                },
                // CircuitBreakerState (Inference Loop 1) → Escalate.
                // Fast correction already occurred at the dispatch boundary;
                // central regulation reports the persistent degraded state.
                RegulationRule {
                    metric: CircuitBreakerState,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: CircuitBreakerOpen,
                    }],
                },
                // A missing model is not locally calibratable; it requires an
                // operator configuration decision.
                RegulationRule {
                    metric: InferenceModelAvailable,
                    direction: BelowSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: ModelUnavailable,
                    }],
                },
                // InferenceHealthForecast (Inference Loop 1) → Notify only. The forecast
                // is advisory: it never opens/closes a circuit and never claims a
                // causal effect on failed calls.
                RegulationRule {
                    metric: InferenceHealthForecast,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Notify,
                        reason: InferenceHealthForecastAdvisory,
                    }],
                },
                // ContextServerHealth (Cybernetics Loop 6) → Escalate
                //
                // A degraded context-server fleet (servers stuck in Starting
                // or Error) is not something the loop can self-heal — it
                // indicates the foreground executor is starving the stdio
                // transport tasks, or a credential/config failure prevented
                // `initialize`. Escalate to Curation for operator attention.
                RegulationRule {
                    metric: ContextServerHealth,
                    direction: BelowSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: ContextServerFleetDegraded,
                    }],
                },
                // OcrSilentFailures (Cybernetics Loop 6) → Escalate
                //
                // A dead-but-responsive OCR endpoint (HTTP 200 with empty
                // content on every page) is not something the loop
                // can self-heal — the corpus pipeline fails the affected
                // pages with typed errors and quarantines the endpoint via
                // its circuit breaker (there is no fallback backend). Escalate to Curation for operator attention:
                // the endpoint needs fixing (prompt format, RAW_OPENAI_OUTPUT,
                // image encoding) or replacing.
                RegulationRule {
                    metric: OcrSilentFailures,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: OcrSilentFailuresExceeded,
                    }],
                },
                // ── Evolution registry health (Cybernetics Loop 6; §P8.9
                //    step 1) ── A stuck experiment (unresolved past the
                //    stale set point or budget-spent with no verdict) needs
                //    an operator/agent verdict — the loop cannot self-heal
                //                it (the corrective is the evolution protocol:
                //                record a selection or void the experiment).
                //                Escalate to Curation so the stuck ids reach
                //                the reviewable board.
                RegulationRule {
                    metric: ExperimentationStuckExperiments,
                    direction: AboveSetPoint,
                    proposed: &[ProposedAction {
                        target: Curation,
                        action_type: Escalate,
                        reason: ExperimentationStuckExperimentsExceeded,
                    }],
                },
            ],
        }
    }

    /// Find all proposed actions for a given deviation.
    ///
    /// Returns the typed dispositions matching a deviation's metric and direction.
    pub fn decide(&self, dev: &Deviation) -> Vec<&ProposedAction> {
        self.rules
            .iter()
            .filter(|r| r.metric == dev.signal.metric && r.direction == dev.direction)
            .flat_map(|r| r.proposed.iter())
            .collect()
    }
}

/// Extract the metric value and threshold from a `RegulationData` variant.
///
/// Returns `Some((value, threshold))` for variants that carry a quantitative
/// value/threshold pair, `None` for `NoData` and variants without quantitative
/// data. The caller uses the `None` case to fall back to the action's reason
/// string for the alert message — avoiding the misleading "Variety deficit 0
/// exceeds threshold 0" message that the previous `(0, 0)` fallback produced
/// for non-variety alerts.
///
/// Fractional scalars are unit-scaled before the u64 conversion — a bare
/// `as u64` cast truncates (0.80 → 0), which produced the live-observed
/// "tool_reliability_degraded — value 0 exceeds threshold 0" escalation:
/// a positive 0.80 floor displayed as 0. Rates and ratios scale to whole
/// percent (0.80 → 80), latency seconds to whole milliseconds, and
/// count-valued scalars round to the nearest integer.
pub(crate) fn extract_deficit_threshold(data: &RegulationData) -> Option<(u64, u64)> {
    match data {
        RegulationData::VarietyDeficitExceeded { deficit, threshold } => {
            Some((rounded_count(*deficit)?, rounded_count(*threshold)?))
        }

        RegulationData::ToolReliabilityDegraded {
            reliability,
            threshold,
        } => Some((percent_of(*reliability)?, percent_of(*threshold)?)),
        RegulationData::NativeFirstRateExceeded { rate, threshold } => {
            Some((percent_of(*rate)?, percent_of(*threshold)?))
        }

        RegulationData::ContextServerFleetHealth {
            healthy_count,
            total_count,
        } => Some((total_count.saturating_sub(*healthy_count), *total_count)),
        RegulationData::OcrSilentFailuresExceeded { count, threshold } => {
            Some((rounded_count(*count)?, rounded_count(*threshold)?))
        }
        RegulationData::ExperimentationStuckExperimentsExceeded { count, threshold } => {
            Some((rounded_count(*count)?, rounded_count(*threshold)?))
        }
        RegulationData::NoData => None,
    }
}

/// The alert's `deficit`/`threshold` pair — a true deficit, not the raw
/// reading. [`extract_deficit_threshold`] returns `(value, threshold)` —
/// its own tests pin `(0, 80)` for a 0% reading against an 80% floor,
/// because the extraction is about display magnitude — and the 2026-12-06
/// cascade then logged `deficit=0 threshold=80`: the field named
/// `deficit` carried the reading. Below-set-point domains report the gap
/// here; every other variant keeps the extraction verbatim.
pub(crate) fn alert_deficit_threshold(data: &RegulationData) -> Option<(u64, u64)> {
    match data {
        RegulationData::ToolReliabilityDegraded {
            reliability,
            threshold,
        } => {
            let value = percent_of(*reliability)?;
            let threshold = percent_of(*threshold)?;
            Some((threshold.saturating_sub(value), threshold))
        }
        other => extract_deficit_threshold(other),
    }
}

/// Compose the alert message for a native-Escalate action from its typed
/// data and reason — the single source of truth for this format.
///
/// `route_action_as_alert` delivers this string to the board; its condition
/// prefix identifies the open card for repeat comments. Callers use this
/// helper so alert identity cannot drift with formatting.
///
/// The verb follows the variant's bad direction (see
/// `RegulationData::below_threshold_is_bad`): floor metrics read
/// "fell below", ceiling metrics read "exceeds". Variants without a
/// threshold pair fall back to the advisory form.
pub(crate) fn alert_message(data: &RegulationData, reason: &str) -> String {
    match extract_deficit_threshold(data) {
        Some((deficit, threshold)) => {
            let verb = if data.below_threshold_is_bad() {
                "fell below"
            } else {
                "exceeds"
            };
            format!(
                "{} — value {} {} threshold {}",
                reason, deficit, verb, threshold
            )
        }
        None => format!("{} — regulatory escalation", reason),
    }
}

/// Extract the stable condition key from an alert message composed by
/// [`alert_message`].
///
/// `alert_message` embeds the per-cycle value ("{reason} — value {v} …" or
/// "{reason} — regulatory escalation"), so two messages for the same
/// persistently re-sensed condition differ every cycle and never
/// exact-match. Dedup, supersede, and auto-resolve must key on the
/// condition — the reason prefix before the " — " separator. Messages
/// without the separator are their own condition (exact match, the
/// previous behavior).
pub fn alert_condition(message: &str) -> &str {
    match message.find(" — ") {
        Some(idx) => &message[..idx],
        None => message,
    }
}

/// Scale a rate or ratio in [0.0, 1.0] to whole percent, rounding to
/// nearest.
///
/// A bare `as u64` cast truncates (0.80 → 0); percent scaling preserves
/// the set-point's magnitude so an alert never displays a threshold of 0
/// for a positive floor.
fn percent_of(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some((value * 100.0).round() as u64)
}

/// Round a count-valued f64 to the nearest integer.
fn rounded_count(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round() as u64)
}

#[cfg(test)]
mod tests;
