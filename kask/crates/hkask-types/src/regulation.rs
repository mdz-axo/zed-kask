//! Core Regulation (Cybernetic Nervous System) types for hKask
//!
//! Core spans: reg.curation.*, reg.memory.encode.*
//!
//! Domain-specific spans have moved to their respective domain crates.
//!
//! `CANONICAL_NAMESPACES` (in `event.rs`) is the single source of truth for
//! **canonical** Regulation spans — the essential, regulation record-eligible spans that are
//! `SpanNamespace`-validated, `SpanCategory`-categorized, and loop-connected.
//! The `reg.*` prefix is reserved for canonical spans: every `reg.*` tracing
//! target MUST be registered in `CANONICAL_NAMESPACES`. **Performative**
//! telemetry (per PRINCIPLES §9.1) uses `hkask.*` tracing targets (e.g.
//! `hkask.cli`, `hkask.training.job.submit`), NOT `reg.*`; those are observability
//! logs, not loop variables, and `SpanNamespace::new` rejects them.

use serde::{Deserialize, Serialize};

// Regulation Health — Observability data struct

/// Regulation health status
///
/// Pure data struct — construction logic (`reg_health_check`) lives in
/// hkask-regulation where it has access to `AlgedonicManager`.
#[derive(Debug, Clone)]
pub struct LedgerHealth {
    pub overall_deficit: u64,
    pub critical_count: usize,
    pub warning_count: usize,
    pub healthy: bool,
    /// Session-level EMA of domain variety (survives window resets).
    /// 0.0 when no domains have been tracked.
    pub variety_ema: f64,
    /// Number of alerts currently in the in-memory algedonic log.
    /// The log is a capped ring buffer (default 200); when this approaches
    /// `alert_log_cap`, the operator should run the `algedonic-review` skill
    /// to review and clear reviewed entries.
    pub alert_log_count: usize,
    /// The configured cap for the in-memory algedonic log.
    pub alert_log_cap: usize,
    /// `true` when the alert log is ≥ 80% of the cap. The cybernetics loop
    /// emits an `AlgedonicLogApproachingCap` signal when this is true so the
    /// operator (or the `algedonic-review` skill) can review before eviction.
    pub alert_log_approaching_cap: bool,
}

/// Regulation loop health — cycle count and latest-cycle deviation demand.
///
/// The former `accepted`/`staged`/`blocked` counters aggregated the retired
/// rollout-impact pathway's verdicts and were deleted (REF-02, P5.5) once that
/// pathway retired (2026-10-31, D79). Live fields: `total_cycles` (one per
/// completed cycle), the latest cycle's deviation/disposition outcome
/// (`last_cycle_deviations`, `last_cycle_undispositioned`) — the demand signal
/// the LoopView assembly reads to distinguish healthy homeostasis from a live
/// defect — and the latest cycle's delivery outcome
/// (`last_cycle_delivery_failures`), which keeps "action computed" distinct
/// from "feedback retained".
#[derive(Debug, Clone, Default)]
pub struct RegulationHealth {
    /// Total regulation cycles recorded.
    pub total_cycles: u64,
    /// Deviations detected on the most recent completed cycle — the live
    /// demand signal. `total_cycles` is history; this is the current state.
    pub last_cycle_deviations: u64,
    /// Deviations on the most recent cycle that received no typed
    /// disposition (no matching policy action). Zero is the healthy
    /// homeostasis/holding state — every deviation was dispositioned, or
    /// there were none. Positive is a live defect: the sensed-but-dropped
    /// class the LoopView assembly must read as Broken, never Unobserved.
    pub last_cycle_undispositioned: u64,
    /// Typed dispositions on the most recent cycle whose delivery was not
    /// retained by the board or the regulation archive. Notify counts as a
    /// handled observation; Escalate uses the routing boundary's retention
    /// result. Zero means every typed disposition was retained (or there
    /// were none); positive is a feedback-delivery failure the LoopView
    /// assembly must read as Broken, never Homeostatic.
    pub last_cycle_delivery_failures: u64,
    /// Fraction of the latest cycle's deviations whose typed disposition was
    /// retained. `None` before the first cycle. This is delivery coverage,
    /// not outcome coverage.
    pub last_cycle_delivery_coverage: Option<f64>,
    /// Cumulative verified fraction of the intervention surface:
    /// `verified / (verified + failed + pending)`, snapshotted at the latest
    /// cycle. `None` until a verified/failed outcome has been observed.
    pub last_cycle_outcome_coverage: Option<f64>,
    /// Retained interventions awaiting an outcome observation.
    pub last_cycle_outcome_pending: u64,
    /// Dispositions with no outcome path (Notify).
    pub last_cycle_outcome_not_applicable: u64,
    /// Interventions whose outcome became unobservable (for example, a
    /// bound review card disappeared from a successfully-read board).
    pub last_cycle_outcome_unknown: u64,
    /// When the latest cycle completed. `None` means no cycle has written
    /// this health record (or it predates the timestamp); a `Some` older
    /// than the staleness threshold means the tick has stopped and the
    /// LoopView must not read a stale Homeostatic.
    pub last_cycle_completed_at: Option<chrono::DateTime<chrono::Utc>>,
}

// ── RegulationSpan — Core Regulation Span Identifiers ────────────────────────────────────

/// Core Regulation span identifiers — spans that are constructed in 2+ crates from
/// different dependency domains (the "cross-cutting concern" test).
///
/// backup, ACP, curator, etc.) have moved to their respective domain crates
/// as enums with inherent `emit()` and `as_str()` methods.
///
/// `CANONICAL_NAMESPACES` (in `event.rs`) is the single source of truth for
/// **canonical** Regulation spans — essential spans that are `SpanNamespace`-validated,
/// `SpanCategory`-categorized, and connected to a cybernetic loop. The `reg.*`
/// prefix is reserved for these canonical spans: every `reg.*` tracing target
/// MUST be registered. Per PRINCIPLES §9.1, performative telemetry uses
/// `hkask.*` tracing targets (not `reg.*`); those are observability logs, not
/// loop variables, and `SpanNamespace::new` rejects them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RegulationSpan {
    /// Curation loop operations — registry sync, directive issuance.
    Curation,
    /// Memory encoding operations.
    MemoryEncode,
}

impl RegulationSpan {
    /// Emit a typed Regulation span event through the `tracing` infrastructure.
    ///
    /// Enforces the canonical Regulation emission convention (PRINCIPLES.md §9.2):
    /// - `target` = `"reg"` root namespace (full domain in `reg_domain` field)
    /// - `reg_domain` = `self.as_str()` (e.g. `"reg.tool.media"`)
    /// - `operation` = the verb describing what occurred (e.g. `"invoked"`)
    /// - message = `"REG"` (required for downstream regulation record parsing)
    ///
    /// Callers that need additional structured fields can attach them by
    /// entering a child [`mod@tracing::span`] before calling `emit()`.
    ///
    /// # Example
    ///
    /// ```rust,no_run
    /// use hkask_types::regulation::RegulationSpan;
    ///
    /// RegulationSpan::Curation.emit("invoked");
    /// ```
    pub fn emit(&self, operation: &str) {
        tracing::info!(
            target: "reg",
            reg_domain = %self.as_str(),
            operation = %operation,
            "REG",
        );
    }

    /// expect: "System types preserve semantic identity and are provenance-aware"
    /// pre:  self is a valid RegulationSpan variant
    /// post: returns the canonical namespace string (e.g. "reg.curation"); output matches CANONICAL_NAMESPACES byte-for-byte
    ///
    /// This output must match regulation record serialization strings byte-for-byte
    /// (P8 — Semantic Grounding).
    pub fn as_str(&self) -> &'static str {
        match self {
            RegulationSpan::Curation => "reg.curation",
            RegulationSpan::MemoryEncode => "reg.memory.encode",
        }
    }
}

impl std::fmt::Display for RegulationSpan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl std::str::FromStr for RegulationSpan {
    type Err = ();

    /// expect: "System types preserve semantic identity and are provenance-aware"
    /// pre:  s is a string matching a canonical RegulationSpan namespace
    /// post: returns Ok(RegulationSpan) for canonical strings; Err(()) for unknown strings
    ///
    /// Only strings matching canonical `RegulationSpan` namespaces parse
    /// successfully. Unknown strings return `Err(())`.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "reg.curation" => Ok(RegulationSpan::Curation),
            "reg.memory.encode" => Ok(RegulationSpan::MemoryEncode),
            _ => Err(()),
        }
    }
}
