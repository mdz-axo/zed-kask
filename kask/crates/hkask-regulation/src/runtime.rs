//! Regulation Runtime — minimal observability
//!
//! RegulationLedger is the single entry point for all Regulation operations:
//! - Variety counting (Ashby's Law)
//! - Algedonic alerts (deficit > threshold → escalate)
//!
//! # Epistemic grounding (TASK 0)
//! - **crt:certainty** = Declarative (direct sensor readings)
//! - **crt:force** = Evidence (IS statement, measured from runtime state)
//! - **mode** = IS
//!
//! # Cybernetic role (TASK 1)
//! - Sensor: VarietyMonitor.counters() — count distinct agent states
//! - Comparator: AlgedonicManager.check() — compares deficit to threshold
//! - Effector: algedonic alerts are forwarded to the `MetacognitionLoop`
//!   via the alert channel; durable span persistence goes through the
//!   `RegulationSink` wired at the composition root (`RegulationArchive`
//!   on the curator's curator.db in zed-kask).

use crate::algedonic::{
    AlgedonicManager, DEFAULT_EXPECTED_VARIETY, RuntimeAlert, reg_health_check,
};
use crate::loops::LoopMetrics;
use crate::set_points::DEFAULT_VARIETY_MAX_DEFICIT;
use serde::{Deserialize, Serialize};

use hkask_types::event::{RegulationRecord, RegulationSink};
use hkask_types::regulation::{LedgerHealth, RegulationHealth};
use parking_lot::RwLock as ParkingRwLock;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Minimum recorded operations in a domain before an outcome alert is
/// meaningful. Below this, the success rate is too noisy to act on.
const MIN_OUTCOME_OPERATIONS_FOR_ALERT: u64 = 5;
use tracing;

// ── Skill feedback span storage ───────────────────────────────────────────
// Stores individual reg.skill.<id>.outcome and reg.skill.<id>.operator_feedback
// span payloads so skills can query their own prior feedback (self-improvement
// τ_t / e_t signals). Complements VarietyTracker (counts) and OutcomeTracker
// (success/failure rates) by retaining the actual field payloads that skills
// need to refine their recommendations.

/// Whether an operator-feedback observation came from a human-authenticated
/// action or was reported by a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackProvenance {
    /// A human-authenticated action produced the verdict.
    HumanAuthenticated,
    /// A model reported an operator's verdict; no native human authentication
    /// was performed.
    ModelReported,
}

/// The closed phase vocabulary for `reg.skill.<id>.<phase>` spans.
///
/// The archive path is built from this enum, so a typo cannot create a
/// silently-unread phase. `tool_failure` is the mechanical always-on
/// capture; `outcome` and `operator_feedback` feed drift sensing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkillPhase {
    Outcome,
    OperatorFeedback,
    ToolFailure,
}

impl SkillPhase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Outcome => "outcome",
            Self::OperatorFeedback => "operator_feedback",
            Self::ToolFailure => "tool_failure",
        }
    }
}

/// A stored skill feedback span with its field payload.
///
/// `StoredSkillSpan` is the bounded in-process working view used by drift
/// sensing. Production operator-feedback records are restored into this view
/// from the durable RegulationArchive after restart.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OperatorFeedbackObservation {
    pub accepted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<FeedbackProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict_ref: Option<String>,
}

impl OperatorFeedbackObservation {
    /// A legacy/unlabeled observation. The payload keeps its original
    /// `{accepted, note}` shape when no provenance is supplied.
    #[must_use]
    pub fn new(accepted: bool, note: Option<String>) -> Self {
        Self {
            accepted,
            note,
            provenance: None,
            verdict_ref: None,
        }
    }

    /// A verdict reported by the model through `record_skill_feedback`, with
    /// an optional review-card or verdict reference. No native human
    /// authentication is claimed.
    #[must_use]
    pub fn model_reported(
        accepted: bool,
        note: Option<String>,
        verdict_ref: Option<String>,
    ) -> Self {
        Self {
            accepted,
            note,
            provenance: Some(FeedbackProvenance::ModelReported),
            verdict_ref,
        }
    }

    #[must_use]
    pub fn into_payload(self) -> serde_json::Value {
        let mut payload = serde_json::json!({
            "accepted": self.accepted,
            "note": self.note,
        });
        if let Some(provenance) = self.provenance {
            payload["provenance"] = serde_json::json!(provenance);
        }
        if let Some(verdict_ref) = self.verdict_ref {
            payload["verdict_ref"] = serde_json::json!(verdict_ref);
        }
        payload
    }

    #[must_use]
    pub fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        serde_json::from_value(payload.clone()).ok()
    }
}

#[derive(Debug, Clone)]
pub struct StoredSkillSpan {
    /// Skill ID extracted from the invocation (e.g., "code-review").
    pub skill_id: String,
    /// The closed phase vocabulary.
    pub phase: SkillPhase,
    /// Structured field payload (e.g., {"success": true, "error": "..."}).
    pub payload: serde_json::Value,
}

/// Bounded storage for skill feedback spans, keyed by (skill_id, phase).
/// Retains the last `max_history` spans per key.
#[derive(Debug)]
pub(crate) struct SkillSpanStore {
    spans: HashMap<String, VecDeque<StoredSkillSpan>>,
    last_seen: HashMap<String, Instant>,
    max_history: usize,
}

impl Default for SkillSpanStore {
    fn default() -> Self {
        Self {
            spans: HashMap::new(),
            last_seen: HashMap::new(),
            max_history: crate::set_points::DEFAULT_MAX_SKILL_SPAN_HISTORY,
        }
    }
}

impl SkillSpanStore {
    fn key(skill_id: &str, phase: SkillPhase) -> String {
        format!("{skill_id}:{}", phase.as_str())
    }

    pub(crate) fn with_capacity(max_history: usize) -> Self {
        Self {
            spans: HashMap::new(),
            last_seen: HashMap::new(),
            max_history,
        }
    }

    pub(crate) fn record(&mut self, span: StoredSkillSpan) {
        self.prune_idle();
        let key = Self::key(&span.skill_id, span.phase);
        self.last_seen.insert(key.clone(), Instant::now());
        let deque = self.spans.entry(key).or_default();
        if deque.len() >= self.max_history {
            deque.pop_front();
        }
        deque.push_back(span);
    }

    fn prune_idle(&mut self) {
        let ttl = idle_key_ttl();
        let stale: Vec<String> = self
            .last_seen
            .iter()
            .filter(|(_, seen)| seen.elapsed() > ttl)
            .map(|(key, _)| key.clone())
            .collect();
        for key in stale {
            self.last_seen.remove(&key);
            self.spans.remove(&key);
        }
    }

    pub(crate) fn query(&self, skill_id: &str, phase: SkillPhase) -> Vec<StoredSkillSpan> {
        let key = Self::key(skill_id, phase);
        self.spans
            .get(&key)
            .map(|deque| deque.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// Return the set of skill IDs that have at least one span for the given
    /// phase. Used by the metacognition loop to enumerate skills for drift
    /// detection without scanning all possible skill names.
    pub(crate) fn skill_ids_with_phase(&self, phase: SkillPhase) -> Vec<String> {
        self.spans
            .keys()
            .filter(|key| {
                self.last_seen
                    .get(*key)
                    .is_none_or(|seen| seen.elapsed() <= idle_key_ttl())
            })
            .filter_map(|key| {
                key.split_once(':')
                    .filter(|(_, p)| *p == phase.as_str())
                    .map(|(id, _)| id.to_string())
            })
            .collect()
    }
}

// ── Variety counter infrastructure ────────────────────────────────────────
// Relocated from variety.rs (TASK 2 deletion test — VarietyMonitor only used
// by RegulationLedger, so depth increases when co-located).

/// Current observation window for variety, outcomes, and advice evidence (1 minute).
pub const OBSERVATION_WINDOW_SECS: u64 = 60;

/// Idle domain/skill keys are evicted after this many observation windows
/// without a write. A returning domain/skill is recreated on its next record.
const IDLE_KEY_WINDOWS: u32 = 10;

fn idle_key_ttl() -> Duration {
    Duration::from_secs(OBSERVATION_WINDOW_SECS.saturating_mul(u64::from(IDLE_KEY_WINDOWS)))
}

/// Half-life of the tool-reliability reporting estimate, expressed in
/// observation windows. Derived from the window rather than invented: 60
/// windows (one hour) is roughly the scale at which a recorded outcome stops
/// describing "now" for a review that happens later in the same working
/// session. Combined with the minimum-domain-samples floor, this is what
/// retires a stale estimate — no separate staleness constant is introduced.
const RELIABILITY_ESTIMATE_HALF_LIFE_WINDOWS: u64 = 60;

/// Cap on outcomes folded into the surviving estimate. Without it a
/// long-lived domain would keep a full-weight estimate forever by brute
/// accumulation rather than by freshness.
const RELIABILITY_ESTIMATE_SAMPLE_CAP: u64 = 64;

fn reliability_estimate_half_life() -> Duration {
    Duration::from_secs(
        OBSERVATION_WINDOW_SECS.saturating_mul(RELIABILITY_ESTIMATE_HALF_LIFE_WINDOWS),
    )
}

/// Variety counter for tracking state diversity in a domain.
///
/// # Epistemic grounding
/// - **crt:certainty** = Subjunctive (sampling, not complete observation)
/// - **crt:force** = Hypothesis (counter is an estimate, not a ground truth)
/// - **mode** = IS
#[derive(Debug, Clone)]
pub(crate) struct VarietyTracker {
    counts: HashMap<String, u64>,
    window_start: Instant,
    window_duration: Duration,
    /// Exponential moving average of variety over the session.
    /// Decay factor α = 0.1 per window-reset. Survives the 60s hard-reset
    /// so the health check can distinguish "spiked and died" from sustained low variety.
    ema: f64,
}

impl VarietyTracker {
    pub(crate) fn new() -> Self {
        Self {
            counts: HashMap::new(),
            window_start: Instant::now(),
            window_duration: Duration::from_secs(OBSERVATION_WINDOW_SECS),
            ema: 0.0,
        }
    }

    pub(crate) fn increment(&mut self, key: &str) {
        self.check_window();
        *self.counts.entry(key.to_string()).or_insert(0) += 1;
    }

    pub(crate) fn variety(&self) -> u64 {
        if self.window_start.elapsed() >= self.window_duration {
            0
        } else {
            self.counts.len() as u64
        }
    }

    /// Session-level exponential moving average of variety.
    /// Survives window resets — decays slowly (α = 0.1 per reset).
    pub(crate) fn variety_ema(&self) -> f64 {
        self.ema
    }

    pub(crate) fn deficit(&self, expected_variety: u64) -> u64 {
        // An empty window means the domain is idle — no states observed
        // since the last reset. Idle is not deficit: counting a resting
        // domain at full deficit made quiet periods read as maximal
        // variety loss (the OutcomeTracker's not-tool-fault exclusion
        // (`is_not_tool_fault_kind`) excludes environment gaps from
        // success-rate math for the same reason — a missing observation
        // is not a negative one).
        if self.variety() == 0 {
            return 0;
        }
        expected_variety.saturating_sub(self.variety())
    }

    fn check_window(&mut self) {
        if self.window_start.elapsed() > self.window_duration {
            self.reset();
        }
    }

    pub(crate) fn reset(&mut self) {
        // Blend current raw variety into the EMA before clearing.
        // α = 0.1: new EMA = 0.9 × old EMA + 0.1 × current variety.
        let current = self.counts.len() as f64;
        const ALPHA: f64 = 0.1;
        self.ema = (1.0 - ALPHA) * self.ema + ALPHA * current;
        self.counts.clear();
        self.window_start = Instant::now();
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.window_start.elapsed() > idle_key_ttl()
    }
}

impl Default for VarietyTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Outcome quality tracker — success/failure distribution per domain.
///
/// Complements `VarietyTracker` by tracking not just *what* was done
/// (distinct tool names) but *how well* (success rate). A system calling
/// 47 distinct tools that all fail would show variety=47 ("healthy") while
/// being completely broken. Outcome tracking closes this blind spot.
///
/// # Epistemic grounding
/// - **crt:certainty** = Declarative (direct measurement of tool outcomes)
/// - **crt:force** = Evidence (IS statement, measured from runtime state)
/// - **mode** = IS
#[derive(Debug, Clone)]
pub(crate) struct OutcomeTracker {
    total: u64,
    successes: u64,
    failures: u64,
    /// Per-error-kind breakdown for diagnosis.
    error_kinds: HashMap<String, u64>,
    window_start: Instant,
    window_duration: Duration,
    /// The last `RELIABILITY_ESTIMATE_SAMPLE_CAP` tool-fault outcomes, oldest
    /// first (`true` = success). This is the estimate that survives the
    /// observation-window reset — the same failure mode `VarietyTracker::ema`
    /// solves for variety, where the hard reset would otherwise erase the
    /// signal so a reader sees a reading only mid-burst.
    ///
    /// A bounded ring rather than an EMA: an EMA seeded on the first outcome is
    /// badly biased while the sample is small — one failure then four successes
    /// reads 0.34 against an observed 0.80 — which inflates an alert's severity
    /// in exactly the quiet-window regime the five-sample floor exists to guard.
    rel_recent: VecDeque<bool>,
    /// When `rel_recent` last absorbed an outcome; drives the read-time decay.
    rel_updated: Option<Instant>,
}

impl OutcomeTracker {
    pub(crate) fn new() -> Self {
        Self {
            total: 0,
            successes: 0,
            failures: 0,
            error_kinds: HashMap::new(),
            window_start: Instant::now(),
            window_duration: Duration::from_secs(OBSERVATION_WINDOW_SECS),
            rel_recent: VecDeque::new(),
            rel_updated: None,
        }
    }

    pub(crate) fn record_success(&mut self) {
        self.check_window();
        self.total += 1;
        self.successes += 1;
        self.absorb_into_estimate(true);
    }

    pub(crate) fn record_failure(&mut self, error_kind: &str) {
        self.check_window();
        // Not-tool-fault kinds don't count toward the success rate — see
        // `hkask_types::tool_response::is_not_tool_fault_kind`: environment
        // gaps (a binary not installed, a credential not provisioned) are
        // operator-actionable signals, and `invalid_argument` rejections are
        // caller-caused — the tool behaved as designed by rejecting malformed
        // arguments (the model-caused classes: truncated tool-call JSON,
        // dropped parameters). Counting either made healthy servers read as
        // failing (a media server without yt-dlp degraded the whole media
        // domain) and fired false `ToolReliabilityDegraded` alerts. They still
        // land in the per-kind breakdown so diagnosis can see them.
        if !hkask_types::tool_response::is_not_tool_fault_kind(error_kind) {
            self.total += 1;
            self.failures += 1;
            // The surviving estimate follows the same exclusion as the live
            // rate: a not-tool-fault kind is not evidence that the tool is
            // unreliable, so it must not pull the estimate down either.
            self.absorb_into_estimate(false);
        }
        *self.error_kinds.entry(error_kind.to_string()).or_insert(0) += 1;
    }

    /// No current sample is not a success or a failure.
    pub(crate) fn success_rate(&self) -> Option<f64> {
        let total = self.total_operations();
        (total > 0).then(|| self.successes as f64 / total as f64)
    }

    pub(crate) fn total_operations(&self) -> u64 {
        if self.window_start.elapsed() >= self.window_duration {
            0
        } else {
            self.total
        }
    }

    /// Raw success count. Callers reporting a domain snapshot must gate on
    /// `total_operations() > 0` — these counters go stale between window
    /// expiry and the next write.
    pub(crate) fn successes(&self) -> u64 {
        self.successes
    }

    /// Raw failure count of tool-fault failures only (not-tool-fault kinds
    /// never increment it). Same window-expiry caveat as `successes`.
    pub(crate) fn failures(&self) -> u64 {
        self.failures
    }

    /// Record one tool-fault outcome in the estimate that survives window
    /// resets. Callers apply the not-tool-fault exclusion themselves, so this
    /// estimate follows the same population as the live rate.
    fn absorb_into_estimate(&mut self, success: bool) {
        if self.rel_recent.len() == RELIABILITY_ESTIMATE_SAMPLE_CAP as usize {
            self.rel_recent.pop_front();
        }
        self.rel_recent.push_back(success);
        self.rel_updated = Some(Instant::now());
    }

    /// The surviving success-rate estimate, or `None` when this domain has
    /// never recorded a tool-fault outcome.
    ///
    /// Deliberately NOT gated on `window_live()` — that is the point. The
    /// recency gate lives in [`Self::estimate_effective_samples`], so a stale
    /// estimate loses weight instead of the signal disappearing entirely.
    pub(crate) fn reliability_estimate(&self) -> Option<f64> {
        if self.rel_recent.is_empty() {
            return None;
        }
        let successes = self.rel_recent.iter().filter(|success| **success).count();
        Some(successes as f64 / self.rel_recent.len() as f64)
    }

    /// `rel_recent`'s length decayed by how long ago it last absorbed an
    /// outcome. A domain that stops reporting decays below the
    /// minimum-sample floor and drops out of the aggregate, so the same rule
    /// that excludes small samples also retires stale ones.
    pub(crate) fn estimate_effective_samples(&self) -> f64 {
        let Some(updated) = self.rel_updated else {
            return 0.0;
        };
        if self.rel_recent.is_empty() {
            return 0.0;
        }
        let half_lives =
            updated.elapsed().as_secs_f64() / reliability_estimate_half_life().as_secs_f64();
        self.rel_recent.len() as f64 * 0.5_f64.powf(half_lives)
    }

    /// Per-error-kind counts for diagnosis, most frequent first, then by
    /// kind name for deterministic output. Includes not-tool-fault kinds —
    /// the breakdown is the visibility surface for kinds excluded from the
    /// success-rate math.
    pub(crate) fn error_kind_counts(&self) -> Vec<(String, u64)> {
        let mut counts: Vec<(String, u64)> = self
            .error_kinds
            .iter()
            .map(|(kind, count)| (kind.clone(), *count))
            .collect();
        counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        counts
    }

    fn check_window(&mut self) {
        if self.window_start.elapsed() > self.window_duration {
            self.total = 0;
            self.successes = 0;
            self.failures = 0;
            self.error_kinds.clear();
            self.window_start = Instant::now();
        }
    }

    /// Whether the observation window is still live (has not expired
    /// without a write). Expired trackers report no data — their counters
    /// are stale until the next write resets them. Note a LIVE tracker can
    /// still have `total_operations() == 0`: a domain whose only in-window
    /// calls failed with not-tool-fault kinds (e.g. `invalid_argument`)
    /// counts nothing toward the rate but its per-kind breakdown is real
    /// diagnosis data.
    pub(crate) fn window_live(&self) -> bool {
        self.window_start.elapsed() < self.window_duration
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.window_start.elapsed() > idle_key_ttl()
    }
}

/// One domain's outcome-tracker state, serialized into the tool-reliability
/// diagnosis surfaces: the `reg.outcome.tool_domains` span and the
/// board card's alert context. This names the
/// failing domain — the aggregate success rate the sensor reports cannot.
#[derive(Debug, Clone, serde::Serialize)]
pub(crate) struct DomainOutcomeSnapshot {
    pub domain: String,
    pub successes: u64,
    /// Tool-fault failures only — not-tool-fault kinds never increment it.
    pub failures: u64,
    pub total_operations: u64,
    pub success_rate: Option<f64>,
    /// (kind, count) pairs, most frequent first. Includes not-tool-fault
    /// kinds — the breakdown is the visibility surface for kinds excluded
    /// from the success-rate math.
    pub error_kinds: Vec<(String, u64)>,
    /// Success-rate estimate that survives the observation-window reset, with
    /// `reliability_samples` already decayed by recency. `None` when the
    /// domain has never recorded a tool-fault outcome. Deliberately separate
    /// from `success_rate`: the live-window field keeps its tuned alert
    /// semantics, and only the reporting path falls back to this.
    pub reliability_estimate: Option<f64>,
    /// Recency-decayed count of outcomes behind `reliability_estimate`.
    pub reliability_samples: f64,
}

impl Default for OutcomeTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod reliability_estimate_tests {
    use super::*;

    fn tracker_with(successes: usize, failures: usize) -> OutcomeTracker {
        let mut tracker = OutcomeTracker::new();
        for _ in 0..successes {
            tracker.record_success();
        }
        for _ in 0..failures {
            tracker.record_failure("internal");
        }
        tracker
    }

    fn rewind(tracker: &mut OutcomeTracker, by: Duration) {
        tracker.window_start = Instant::now()
            .checked_sub(by)
            .expect("the test clock is far enough from the epoch");
    }

    #[test]
    fn cold_tracker_has_no_estimate_and_never_reads_healthy() {
        let tracker = OutcomeTracker::new();
        assert!(
            tracker.reliability_estimate().is_none(),
            "a tracker with no recorded outcome must not invent a rate"
        );
        assert_eq!(tracker.estimate_effective_samples(), 0.0);
    }

    #[test]
    fn estimate_survives_the_window_reset() {
        let mut tracker = tracker_with(6, 2);
        rewind(
            &mut tracker,
            Duration::from_secs(OBSERVATION_WINDOW_SECS + 1),
        );
        assert_eq!(tracker.total_operations(), 0, "the live window expired");
        assert!(
            tracker.success_rate().is_none(),
            "no live window, no live rate"
        );
        let estimate = tracker
            .reliability_estimate()
            .expect("the surviving estimate outlives the window reset");
        assert!(
            (0.0..=1.0).contains(&estimate),
            "the estimate is a rate, got {estimate}"
        );
    }

    #[test]
    fn effective_samples_decay_by_half_life() {
        let mut tracker = tracker_with(8, 0);
        let fresh = tracker.estimate_effective_samples();
        assert!(
            fresh >= 7.9,
            "8 outcomes fold in at full weight, got {fresh}"
        );
        tracker.rel_updated = Instant::now().checked_sub(
            reliability_estimate_half_life()
                .checked_mul(2)
                .expect("two half-lives fit in a Duration"),
        );
        let decayed = tracker.estimate_effective_samples();
        assert!(
            (decayed - fresh / 4.0).abs() < 1e-6,
            "two half-lives quarter the effective count: fresh {fresh}, decayed {decayed}"
        );
    }

    #[test]
    fn not_tool_fault_kinds_do_not_pull_the_estimate_down() {
        let mut tracker = OutcomeTracker::new();
        for _ in 0..5 {
            tracker.record_success();
        }
        tracker.record_failure("invalid_argument");
        let estimate = tracker.reliability_estimate().expect("successes folded in");
        assert!(
            estimate > 0.9,
            "an invalid_argument rejection is caller-caused, not tool unreliability: {estimate}"
        );
    }
}

/// Variety monitor for multiple domains — Ashby's Law tracking at the Regulation level.
///
/// # Epistemic grounding
/// - **crt:certainty** = Subjunctive
/// - **crt:force** = Hypothesis
/// - **mode** = IS
///
/// # Cybernetic role (TASK 1)
/// This is the **sensor** in the variety regulation feedback loop:
/// ```text
/// (MCP tool dispatch) → [VarietyMonitor.counter().increment()]
///     → [AlgedonicManager.check()] → [RuntimeAlert]
///     → [emit_critical_depletion()] → (agent behavior change)
/// ```
#[derive(Debug)]
pub(crate) struct VarietyMonitor {
    counters: HashMap<String, VarietyTracker>,
}

impl VarietyMonitor {
    /// Create a new variety monitor.
    ///
    /// expect: "The system creates variety monitors to track state diversity across domains"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — the monitor enables feedback loops
    /// \[P5\] Constraining: Essentialism — minimal defaults, empty counters
    /// post: returns VarietyMonitor with empty counters
    pub fn new() -> Self {
        Self {
            counters: HashMap::new(),
        }
    }

    pub(crate) fn counter(&mut self, domain: &str) -> &mut VarietyTracker {
        self.counters.entry(domain.to_string()).or_default()
    }

    /// Drop domain keys that have seen no write for several observation
    /// windows. Idle is not a deficit, and a returning domain is recreated.
    pub(crate) fn prune_idle(&mut self) {
        self.counters.retain(|_, tracker| !tracker.is_idle());
    }

    /// Get variety count for a domain.
    ///
    /// expect: "I can query variety counts for any tracked domain"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — variety measurement drives loop closure
    /// \[P8\] Constraining: Semantic Grounding — pure measurement, no transformation
    /// pre:  domain is non-empty
    /// post: returns variety count, 0 if domain not tracked
    ///
    /// Degradation: an untracked domain is indistinguishable from a tracked
    /// domain with zero variety to the caller (both yield 0). To keep the two
    /// cases distinguishable to an operator reading logs, an untracked domain
    /// emits a `tracing::warn!` naming the stale signal before returning 0.
    /// A regulation loop that reads 0 here cannot tell whether the domain
    /// genuinely has no variety or was never registered; the warn is the only
    /// effector that surfaces the difference.
    pub fn variety_for_domain(&self, domain: &str) -> u64 {
        match self.counters.get(domain) {
            Some(counter) => counter.variety(),
            None => {
                tracing::warn!(
                    target: "hkask.regulation",
                    domain = %domain,
                    "variety_for_domain: domain is not tracked; returning 0 (stale signal — \
                     indistinguishable from a tracked domain with zero variety)",
                );
                0
            }
        }
    }

    /// All tracked domains with their live trackers — the feed's landing
    /// surface. Read by `RegulationLedger::health` (current deficit level)
    /// and `variety` (query surface).
    pub(crate) fn counters(&self) -> &HashMap<String, VarietyTracker> {
        &self.counters
    }
}

impl Default for VarietyMonitor {
    fn default() -> Self {
        Self::new()
    }
}

/// Regulation state shared between threads
struct RegState {
    algedonic: Arc<ParkingRwLock<AlgedonicManager>>,
    tracker: VarietyMonitor,
    outcome: HashMap<String, OutcomeTracker>,
    regulation_health: RegulationHealth,
    skill_spans: SkillSpanStore,
    native_first: NativeFirstWindow,
    neurosymbolic_receipts: NeurosymbolicReceiptWindow,
    turn_costs: TurnCostWindow,
}

/// The 2x2 syntax/semantic x deterministic/probabilistic routing regions
/// (`region-routing` SKILL.md, P8.4 entropy-matched computation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RoutingRegion {
    /// Syntactic x Deterministic (`SD`).
    Sd,
    /// Syntactic x Probabilistic (`SP`).
    Sp,
    /// Semantic x Deterministic (`Sem-D`).
    SemD,
    /// Semantic x Probabilistic (`Sem-P`).
    SemP,
}

/// Deterministic or symbolic oracle invoked at a neuro-symbolic seam
/// (`neurosymbolic-master-loop-reference-model.md`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NeurosymbolicOracle {
    OntoAnchor,
    LispEval,
    LeanCheck,
    Cargo,
    RenderTemplate,
    Other(String),
}

/// One typed receipt recorded at a neuro-symbolic `P -> D` or `D` boundary.
///
/// Separates structural oracle pass/fail from the two Belle & Marcus (AAAI-26)
/// failure signals: `translation_gap` (informal-to-formal mismatch) and
/// `shortcut_risk` (structural pass without semantic grounding).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeurosymbolicReceipt {
    pub region: RoutingRegion,
    pub oracle: NeurosymbolicOracle,
    pub passed: bool,
    pub translation_gap: bool,
    pub shortcut_risk: bool,
    pub note: Option<String>,
}

/// Summary of the bounded neuro-symbolic receipt window.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeurosymbolicSummary {
    pub total: usize,
    pub passed: usize,
    pub failed: usize,
    pub translation_gaps: usize,
    pub shortcut_risks: usize,
    pub sd: usize,
    pub sp: usize,
    pub sem_d: usize,
    pub sem_p: usize,
}

const NEUROSYMBOLIC_RECEIPT_WINDOW_CAP: usize = 256;

#[derive(Default)]
struct NeurosymbolicReceiptWindow {
    records: std::collections::VecDeque<NeurosymbolicReceipt>,
}

impl NeurosymbolicReceiptWindow {
    fn record(&mut self, receipt: NeurosymbolicReceipt) {
        if self.records.len() >= NEUROSYMBOLIC_RECEIPT_WINDOW_CAP {
            self.records.pop_front();
        }
        self.records.push_back(receipt);
    }

    fn summary(&self) -> NeurosymbolicSummary {
        let mut s = NeurosymbolicSummary {
            total: self.records.len(),
            ..Default::default()
        };
        for r in &self.records {
            if r.passed {
                s.passed += 1;
            } else {
                s.failed += 1;
            }
            if r.translation_gap {
                s.translation_gaps += 1;
            }
            if r.shortcut_risk {
                s.shortcut_risks += 1;
            }
            match r.region {
                RoutingRegion::Sd => s.sd += 1,
                RoutingRegion::Sp => s.sp += 1,
                RoutingRegion::SemD => s.sem_d += 1,
                RoutingRegion::SemP => s.sem_p += 1,
            }
        }
        s
    }
}

/// Rolling record of substantive agent turns for the native-first rate
/// sensor: one boolean per completed substantive turn (true = native-first,
/// zero kask instruments used). Non-substantive turns (short prompts) are
/// not recorded — the sensor measures drift on real work, not
/// acknowledgments. Capped to a rolling window so the ledger's memory stays
/// bounded.
const NATIVE_FIRST_WINDOW_CAP: usize = 200;

#[derive(Default)]
struct NativeFirstWindow {
    records: std::collections::VecDeque<bool>,
}

impl NativeFirstWindow {
    fn record(&mut self, native_first: bool) {
        if self.records.len() >= NATIVE_FIRST_WINDOW_CAP {
            self.records.pop_front();
        }
        self.records.push_back(native_first);
    }

    /// The rolling rate: (native-first fraction, samples). `None` when the
    /// window is empty — the no-data state, never a fabricated 0.0 (the
    /// `.rules` `unwrap_or(0)` trap: an empty window would read as perfect
    /// instrument compliance while nothing has been measured).
    fn rate(&self) -> Option<(f64, u64)> {
        let total = self.records.len();
        if total == 0 {
            return None;
        }
        let native = self.records.iter().filter(|&&native| native).count() as f64;
        Some((native / total as f64, total as u64))
    }
}

/// Terminal outcome of one agent turn for execution-cost accounting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnEndOutcome {
    Completed,
    Cancelled,
    Failed,
}

/// Raw orthogonal execution-cost vector for one agent turn.
///
/// Stores measured quantities directly (tokens, wall-clock duration, rework
/// friction, and provenance) without collapsing them into a single weighted
/// scalar at write time. Derived dimensionless baseline ratios live on
/// [`TurnCostSummary`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnCostRecord {
    pub agent_id: String,
    pub model_id: Option<String>,
    pub is_local_model: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_creation_tokens: u64,
    pub usage_reported: bool,
    pub duration_ms: u64,
    pub tool_calls_total: u64,
    pub tool_calls_failed: u64,
    pub retry_warnings: u64,
    pub retry_refusals: u64,
    pub end_state: TurnEndOutcome,
}

impl TurnCostRecord {
    pub fn total_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_creation_tokens)
    }

    pub fn rework_events(&self) -> u64 {
        self.tool_calls_failed
            .saturating_add(self.retry_warnings)
            .saturating_add(self.retry_refusals)
    }
}

/// Dimensionless baseline ratios for the latest turn relative to the prior
/// turns in its matching model cohort (Option N1 normalization: `1.0` = prior
/// cohort median, `< 1.0` = lower cost than baseline).
///
/// Each dimension is gated on at least 2 prior cohort observations in that
/// dimension (excluding `latest` itself so a single spike cannot dampen its own
/// baseline or fabricate `1.0x`). When prior cohort median rework is `0.0` and
/// `latest` has nonzero rework, `rework_ratio` stays `None` (no divide-by-zero)
/// and `rework_above_zero_baseline` surfaces the exact rework event count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TurnCostBaselineRatios {
    pub cohort_prior_turns: usize,
    pub tokens_ratio: Option<f64>,
    pub duration_ratio: Option<f64>,
    pub rework_ratio: Option<f64>,
    pub rework_above_zero_baseline: Option<u64>,
    pub action_dimensions: u8,
    pub equal_weight_action: Option<f64>,
}

/// Rolling summary over recorded turn execution costs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct TurnCostSummary {
    pub turns_recorded: usize,
    pub usage_reported_turns: usize,
    pub completed_turns: usize,
    pub cancelled_turns: usize,
    pub failed_turns: usize,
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
    pub latest_baseline_ratios: Option<TurnCostBaselineRatios>,
}

const TURN_COST_WINDOW_CAP: usize = 200;

#[derive(Default)]
struct TurnCostWindow {
    records: std::collections::VecDeque<TurnCostRecord>,
}

fn median_f64(values: &mut [u64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        Some(values[mid] as f64)
    } else {
        Some((values[mid - 1] as f64 + values[mid] as f64) / 2.0)
    }
}

fn median_u64(values: &mut [u64]) -> Option<u64> {
    median_f64(values).map(|m| m.round() as u64)
}

fn ratio_against_baseline(value: u64, prior_values: &mut [u64]) -> Option<f64> {
    if prior_values.len() < 2 {
        return None;
    }
    let base = median_f64(prior_values)?;
    if base <= 0.0 {
        return None;
    }
    Some(value as f64 / base)
}

fn same_model_cohort(candidate: &TurnCostRecord, latest: &TurnCostRecord) -> bool {
    candidate.is_local_model == latest.is_local_model && candidate.model_id == latest.model_id
}

impl TurnCostWindow {
    fn record(&mut self, record: TurnCostRecord) {
        if self.records.len() >= TURN_COST_WINDOW_CAP {
            self.records.pop_front();
        }
        self.records.push_back(record);
    }

    fn summary(&self) -> TurnCostSummary {
        let mut s = TurnCostSummary {
            turns_recorded: self.records.len(),
            ..Default::default()
        };
        if self.records.is_empty() {
            return s;
        }

        let mut reported_tokens = Vec::new();
        let mut durations = Vec::with_capacity(self.records.len());
        let mut reworks = Vec::with_capacity(self.records.len());

        for r in &self.records {
            match r.end_state {
                TurnEndOutcome::Completed => s.completed_turns += 1,
                TurnEndOutcome::Cancelled => s.cancelled_turns += 1,
                TurnEndOutcome::Failed => s.failed_turns += 1,
            }
            if r.usage_reported {
                s.usage_reported_turns += 1;
                s.total_input_tokens = s.total_input_tokens.saturating_add(r.input_tokens);
                s.total_output_tokens = s.total_output_tokens.saturating_add(r.output_tokens);
                s.total_cache_read_tokens = s
                    .total_cache_read_tokens
                    .saturating_add(r.cache_read_tokens);
                s.total_cache_creation_tokens = s
                    .total_cache_creation_tokens
                    .saturating_add(r.cache_creation_tokens);
                reported_tokens.push(r.total_tokens());
            }
            s.total_duration_ms = s.total_duration_ms.saturating_add(r.duration_ms);
            s.total_tool_calls = s.total_tool_calls.saturating_add(r.tool_calls_total);
            s.total_tool_failures = s.total_tool_failures.saturating_add(r.tool_calls_failed);
            s.total_retry_warnings = s.total_retry_warnings.saturating_add(r.retry_warnings);
            s.total_retry_refusals = s.total_retry_refusals.saturating_add(r.retry_refusals);

            durations.push(r.duration_ms);
            reworks.push(r.rework_events());
        }

        s.median_tokens = median_u64(&mut reported_tokens);
        s.median_duration_ms = median_u64(&mut durations);
        s.median_rework_events = median_u64(&mut reworks);

        if let Some(latest) = self.records.back() {
            let prior_len = self.records.len().saturating_sub(1);
            let mut cohort_tokens = Vec::new();
            let mut cohort_durations = Vec::new();
            let mut cohort_reworks = Vec::new();
            for r in self.records.iter().take(prior_len) {
                if !same_model_cohort(r, latest) {
                    continue;
                }
                if r.usage_reported {
                    cohort_tokens.push(r.total_tokens());
                }
                cohort_durations.push(r.duration_ms);
                cohort_reworks.push(r.rework_events());
            }

            if cohort_durations.len() >= 2 {
                let tokens_ratio = if latest.usage_reported {
                    ratio_against_baseline(latest.total_tokens(), &mut cohort_tokens)
                } else {
                    None
                };
                let duration_ratio =
                    ratio_against_baseline(latest.duration_ms, &mut cohort_durations);
                let prior_rework_median = median_f64(&mut cohort_reworks);
                let rework_ratio =
                    ratio_against_baseline(latest.rework_events(), &mut cohort_reworks);
                let rework_above_zero_baseline =
                    if prior_rework_median == Some(0.0) && latest.rework_events() > 0 {
                        Some(latest.rework_events())
                    } else {
                        None
                    };
                let available: Vec<f64> = [tokens_ratio, duration_ratio, rework_ratio]
                    .into_iter()
                    .flatten()
                    .collect();
                let action_dimensions = available.len() as u8;
                let equal_weight_action = if available.is_empty() {
                    None
                } else {
                    Some(available.iter().sum::<f64>() / available.len() as f64)
                };
                s.latest_baseline_ratios = Some(TurnCostBaselineRatios {
                    cohort_prior_turns: cohort_durations.len(),
                    tokens_ratio,
                    duration_ratio,
                    rework_ratio,
                    rework_above_zero_baseline,
                    action_dimensions,
                    equal_weight_action,
                });
            }
        }

        s
    }
}

impl RegState {
    fn new(threshold: u64) -> Self {
        Self::with_history_caps(
            threshold,
            crate::set_points::DEFAULT_MAX_SKILL_SPAN_HISTORY,
            crate::set_points::DEFAULT_MAX_ALERTS,
        )
    }

    fn with_history_caps(threshold: u64, max_skill_span_history: usize, max_alerts: usize) -> Self {
        let algedonic = Arc::new(ParkingRwLock::new(AlgedonicManager::with_max_alerts(
            threshold,
            DEFAULT_EXPECTED_VARIETY,
            max_alerts,
        )));
        let tracker = VarietyMonitor::new();
        let outcome = HashMap::new();
        let regulation_health = RegulationHealth::default();
        let skill_spans = SkillSpanStore::with_capacity(max_skill_span_history);

        Self {
            algedonic,
            tracker,
            outcome,
            regulation_health,
            skill_spans,
            native_first: NativeFirstWindow::default(),
            neurosymbolic_receipts: NeurosymbolicReceiptWindow::default(),
            turn_costs: TurnCostWindow::default(),
        }
    }
}

/// Regulation runtime — single entry point for observability and regulation
///
/// Cheaply clonable: the state is `Arc`-wrapped, so cloning only bumps the
/// reference count. All clones share the same inner state (variety tracker,
/// algedonic manager).
#[derive(Clone)]
pub struct RegulationLedger {
    state: Arc<RwLock<RegState>>,
}

impl RegulationLedger {
    /// Create a Regulation runtime with a custom threshold.
    ///
    /// expect: "I can create a Regulation runtime with a configurable variety threshold"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — runtime creation enables regulation
    /// \[P7\] Constraining: Evolutionary Architecture — threshold config emerged from real usage
    /// pre:  threshold > 0
    /// post: returns RegulationLedger with configured threshold
    pub fn with_threshold(threshold: u64) -> Self {
        Self {
            state: Arc::new(RwLock::new(RegState::new(threshold))),
        }
    }

    /// Create a Regulation runtime with history caps and outcome thresholds from `SetPoints`.
    ///
    /// expect: "My configured outcome thresholds control alerts from startup"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — operator configuration controls sensitivity
    /// pre: set_points passed SetPoints::validate (as enforced by load_set_points)
    /// post: history caps and outcome thresholds are applied before any observations
    pub fn with_set_points(threshold: u64, set_points: &crate::set_points::SetPoints) -> Self {
        let state = RegState::with_history_caps(
            threshold,
            set_points.max_skill_span_history,
            set_points.max_alerts,
        );
        state.algedonic.write().set_outcome_thresholds(
            set_points.outcome_warning_threshold,
            set_points.outcome_critical_threshold,
        );
        Self {
            state: Arc::new(RwLock::new(state)),
        }
    }

    // ── Health & Alerts ──

    /// Get Regulation health status.
    ///
    /// expect: "I can query the cybernetic health status of the entire Regulation"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — health query drives loop decisions
    /// \[P8\] Constraining: Semantic Grounding — pure measurement, no transformation
    /// post: returns LedgerHealth with current state
    pub async fn health(&self) -> LedgerHealth {
        let state = self.state.read().await;
        // Compute sum of EMA variety across all tracked domains.
        let ema_sum: f64 = state
            .tracker
            .counters()
            .values()
            .map(|t| t.variety_ema())
            .sum();
        {
            let mgr = state.algedonic.read();
            // Current deficit from the live trackers — a level. The previous
            // implementation summed the alert log, which accumulates an
            // entry per check cycle and can only grow: any threshold
            // compared against it tripped forever, and outcome-quality
            // alerts (deficit = failure-rate %) leaked into the variety
            // metric through the shared log.
            let overall_deficit = mgr.current_total_deficit(state.tracker.counters());
            reg_health_check(&mgr, ema_sum, overall_deficit)
        }
    }

    /// Record that one regulation cycle ran — the per-cycle counter behind
    /// the Loop Cycles status observable.
    ///
    /// The cycle's Accept/Stage/Block impact-decision counts were fed here by
    /// the retired rollout-impact pathway (removed 2026-10-31 with the
    /// swarm-era event store). `RegulationHealth` now carries only the
    /// latest cycle's deviation/disposition/delivery demand; impact
    /// efficacy is unverified by construction, not by a missing sample.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// pre:  called once per completed cycle with that cycle's deviation
    ///       count, the subset that received no typed disposition, and the
    ///       cycle's computed LoopMetrics
    /// post: regulation health cycle counter and the latest cycle's
    ///       deviation/disposition/delivery/outcome state updated
    pub(crate) async fn record_cycle(
        &self,
        deviations: u64,
        undispositioned: u64,
        metrics: &LoopMetrics,
    ) {
        let mut state = self.state.write().await;
        state.regulation_health.total_cycles += 1;
        state.regulation_health.last_cycle_deviations = deviations;
        state.regulation_health.last_cycle_undispositioned = undispositioned;
        state.regulation_health.last_cycle_delivery_failures = metrics.delivery_failures;
        state.regulation_health.last_cycle_delivery_coverage = Some(metrics.delivery_coverage);
        state.regulation_health.last_cycle_outcome_coverage = metrics.outcome_coverage;
        state.regulation_health.last_cycle_outcome_pending = metrics.outcome_pending;
        state.regulation_health.last_cycle_outcome_not_applicable = metrics.outcome_not_applicable;
        state.regulation_health.last_cycle_outcome_unknown = metrics.outcome_unknown;
        state.regulation_health.last_cycle_completed_at = Some(chrono::Utc::now());
    }

    /// Get regulation health summary for metacognition.
    ///
    /// Returns the accumulated Accept/Stage/Block counts and effectiveness ratio
    /// across all recorded regulation cycles.
    ///
    /// expect: "The system provides observability into Regulation regulation state"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — health query drives loop decisions
    /// \[P8\] Constraining: Semantic Grounding — pure measurement, no transformation
    /// post: returns RegulationHealth with current Accept/Stage/Block counts
    pub async fn regulation_health(&self) -> RegulationHealth {
        let state = self.state.read().await;
        state.regulation_health.clone()
    }

    /// Get the active runtime alerts.
    ///
    /// expect: "I can retrieve all active runtime alerts for loop response"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — alert retrieval enables loop response
    /// \[P8\] Constraining: Semantic Grounding — pure observation, no transformation
    /// post: returns Vec of RuntimeAlert
    pub async fn alerts(&self) -> Vec<RuntimeAlert> {
        let state = self.state.read().await;
        state.algedonic.read().alerts().to_vec()
    }

    /// Get the configured default threshold from the algedonic manager.
    /// Get the configured default threshold.
    ///
    /// expect: "I can query the default variety threshold for loop tuning"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — threshold config enables loop tuning
    /// \[P7\] Constraining: Evolutionary Architecture — threshold emerged from real usage
    /// post: returns threshold value from algedonic manager
    pub async fn default_threshold(&self) -> u64 {
        let state = self.state.read().await;
        state.algedonic.read().default_threshold()
    }

    /// Get critical alerts only.
    ///
    /// expect: "I can filter alerts to only critical severity for prioritized response"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — critical alert filtering enables prioritised response
    /// \[P8\] Constraining: Semantic Grounding — pure observation, no transformation
    /// post: returns Vec of critical RuntimeAlert
    pub async fn critical_alerts(&self) -> Vec<RuntimeAlert> {
        let state = self.state.read().await;
        {
            state
                .algedonic
                .read()
                .critical_alerts()
                .into_iter()
                .cloned()
                .collect()
        }
    }

    /// Clear reviewed alerts from the in-memory algedonic log.
    ///
    /// Separate log-maintenance operation; the review workflow neither calls
    /// it nor uses it to verify a board card. Retains every Critical alert
    /// so the live signal is not lost.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — clearing reviewed alerts closes the review loop
    /// post: reviewed alerts cleared from the in-memory log; every Critical alert retained
    pub async fn clear_reviewed_alerts(&self) {
        let state = self.state.write().await;
        let mut mgr = state.algedonic.write();
        mgr.clear_reviewed(true);
    }

    /// Clear ALL alerts from the in-memory log, including Critical alerts.
    /// Use with caution — this loses live signals. The operator should only
    /// call this only for a separately authorized log reset.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — hard reset clears the log for a fresh session
    /// post: all alerts cleared from the in-memory log
    pub async fn clear_all_alerts(&self) {
        let state = self.state.write().await;
        let mut mgr = state.algedonic.write();
        mgr.clear_reviewed(false);
    }

    /// Whether the in-memory algedonic log is approaching its cap.
    ///
    /// When true, the cybernetics loop emits an `AlgedonicLogApproachingCap`
    /// signal so the operator (or the `gemba-walk` skill) can review
    /// inspect the board and log before entries self-evict.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// post: returns true iff the log is ≥ 80% of the cap
    pub async fn alert_log_approaching_cap(&self) -> bool {
        let state = self.state.read().await;
        state.algedonic.read().log_approaching_cap()
    }

    /// Number of alerts currently in the in-memory algedonic log.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// post: returns the current alert count
    pub async fn alert_log_count(&self) -> usize {
        let state = self.state.read().await;
        state.algedonic.read().alert_count()
    }

    /// Number of actionable (Warning or Critical) alerts currently in the
    /// in-memory algedonic log. Sensed by the cybernetics loop as
    /// `AlgedonicEvents` — Info diagnostics don't count toward the review
    /// demand.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// post: returns the current actionable alert count
    pub async fn actionable_alert_count(&self) -> usize {
        let state = self.state.read().await;
        state.algedonic.read().actionable_alert_count()
    }

    /// Number of escalated alerts still in the in-memory diagnostic log.
    /// This is not the board's awaiting-review count; that count is read
    /// from cards not yet Done. Sensed as `PendingEscalations`.
    ///
    /// expect: "The system provides homeostatic self-regulation through variety tracking, algedonic alerting, and regulation record observation"
    /// post: returns the current escalated-alert count
    pub async fn escalated_alert_count(&self) -> usize {
        let state = self.state.read().await;
        state.algedonic.read().escalated_alert_count()
    }

    // ── Variety ──

    /// Get variety counts across all tracked domains.
    ///
    /// Domains are MCP server names — the tool-dispatch feed taxonomy shared
    /// with outcome tracking (`record_outcome` / `record_variety`). The
    /// previous `SpanNamespace::parse` filter accepted only canonical span
    /// namespaces, hiding every server-named domain from this query and
    /// making it useless against the live feed.
    ///
    /// expect: "I can query variety measurements across all tracked domains"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — variety measurement drives loop closure
    /// \[P8\] Constraining: Semantic Grounding — pure measurement, no transformation
    /// post: returns HashMap of domain → distinct-state count for the current window
    pub async fn variety(&self) -> HashMap<String, u64> {
        let state = self.state.read().await;
        state
            .tracker
            .counters()
            .iter()
            .map(|(domain, tracker)| (domain.clone(), tracker.variety()))
            .collect()
    }

    /// Get variety for a specific domain.
    ///
    /// expect: "I can query domain-specific variety counts"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — domain-specific variety measurement
    /// \[P8\] Constraining: Semantic Grounding — pure observation, no transformation
    /// pre:  domain is non-empty
    /// post: returns variety count for domain
    pub async fn variety_for_domain(&self, domain: &str) -> u64 {
        let state = self.state.read().await;
        state.tracker.variety_for_domain(domain)
    }

    // ── Outcome Quality Tracking ──

    // ── Skill Feedback Span Storage ──

    /// Record a skill feedback span for later query by the same skill.
    ///
    /// Stores `reg.skill.<skill_id>.<phase>` span payloads in the bounded
    /// working view so skills can query prior feedback (self-improvement τ_t /
    /// e_t signals). Production operator feedback is persisted to the
    /// RegulationArchive before this method is called and rehydrated here
    /// after restart.
    ///
    /// pre:  skill_id is non-empty; phase is a SkillPhase variant
    /// post: span stored in SkillSpanStore, bounded to the configured max_skill_span_history per key
    pub async fn record_skill_span(
        &self,
        skill_id: &str,
        phase: SkillPhase,
        payload: serde_json::Value,
    ) {
        let span = StoredSkillSpan {
            skill_id: skill_id.to_string(),
            phase,
            payload,
        };
        let mut state = self.state.write().await;
        state.skill_spans.record(span);
    }

    /// Query prior skill feedback spans for a given skill and phase.
    ///
    /// Returns the stored spans (most recent last) for `reg.skill.<skill_id>.<phase>`.
    /// Returns an empty Vec if no spans have been recorded.
    ///
    /// pre:  skill_id is non-empty; phase is a SkillPhase variant
    /// post: returns Vec<StoredSkillSpan> (may be empty)
    pub(crate) async fn query_skill_feedback(
        &self,
        skill_id: &str,
        phase: SkillPhase,
    ) -> Vec<StoredSkillSpan> {
        let state = self.state.read().await;
        state.skill_spans.query(skill_id, phase)
    }

    /// Return skill IDs that have at least one recorded span for the given
    /// phase. Used by the metacognition loop to enumerate skills for drift
    /// detection.
    pub async fn skill_ids_with_feedback(&self, phase: SkillPhase) -> Vec<String> {
        let state = self.state.read().await;
        state.skill_spans.skill_ids_with_phase(phase)
    }

    /// Record a tool outcome (success or failure) for outcome quality tracking.
    ///
    /// Complements variety tracking by measuring not just *what* was done
    /// but *how well*. After recording, checks outcome thresholds and emits
    /// alerts if success rate drops below warning/critical levels.
    /// Record an outcome (success/failure) for a domain.
    ///
    /// expect: "The system records tool outcomes for quality-based regulation"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — outcome tracking enables quality-based regulation
    /// \[P4\] Constraining: Clear Boundaries — domain isolation enforces OCAP boundary
    /// pre:  domain is non-empty
    /// post: outcome tracked for domain
    pub async fn record_outcome(&self, domain: &str, success: bool, error_kind: Option<&str>) {
        {
            let mut state = self.state.write().await;
            state.outcome.retain(|_, tracker| !tracker.is_idle());
            let tracker = state.outcome.entry(domain.to_string()).or_default();
            if success {
                tracker.record_success();
            } else {
                tracker.record_failure(error_kind.unwrap_or("unknown"));
            }
        }
        self.check_outcome(domain).await;
    }

    /// Check outcome quality thresholds and emit alerts if degraded.
    ///
    /// Uses the configured outcome thresholds (defaults: < 0.50 → Warning,
    /// < 0.25 → Critical).
    /// Only checks when at least 5 operations have been recorded (avoids
    /// alert storms from small sample sizes).
    /// Check outcome health for a domain.
    ///
    /// expect: "I can check outcome quality to drive loop decisions"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — outcome check drives loop decisions
    /// \[P4\] Constraining: Clear Boundaries — threshold gating enforces boundary
    /// pre:  domain is non-empty
    /// post: returns Some(alert) if success rate below threshold, None if healthy
    pub async fn check_outcome(&self, domain: &str) -> Option<RuntimeAlert> {
        let (success_rate, total_ops) = {
            let state = self.state.read().await;
            let tracker = state.outcome.get(domain).cloned().unwrap_or_default();
            (tracker.success_rate(), tracker.total_operations())
        };

        // Only alert when we have enough data to be meaningful
        if total_ops < MIN_OUTCOME_OPERATIONS_FOR_ALERT {
            return None;
        }

        let state = self.state.write().await;
        let mut mgr = state.algedonic.write();
        mgr.check_outcome(domain, success_rate?, total_ops).cloned()
    }

    /// Per-domain outcome snapshots for the tool-reliability diagnosis
    /// surfaces, ordered by domain name for deterministic output. A domain
    /// whose window has expired reports zero operations and no error kinds
    /// — stale counters never leak into a snapshot. A live domain whose
    /// only in-window calls failed with not-tool-fault kinds reports
    /// `total_operations: 0` with its per-kind counts intact: the rate
    /// excludes those failures, the breakdown must not.
    pub(crate) async fn outcome_breakdown(&self) -> Vec<DomainOutcomeSnapshot> {
        let state = self.state.read().await;
        let mut snapshots: Vec<DomainOutcomeSnapshot> = state
            .outcome
            .iter()
            .map(|(domain, tracker)| {
                let live = tracker.window_live();
                DomainOutcomeSnapshot {
                    domain: domain.clone(),
                    successes: if live { tracker.successes() } else { 0 },
                    failures: if live { tracker.failures() } else { 0 },
                    total_operations: tracker.total_operations(),
                    success_rate: tracker.success_rate(),
                    error_kinds: if live {
                        tracker.error_kind_counts()
                    } else {
                        Vec::new()
                    },
                    // Not gated on `live`: surviving the window reset is the
                    // whole purpose of these two fields.
                    reliability_estimate: tracker.reliability_estimate(),
                    reliability_samples: tracker.estimate_effective_samples(),
                }
            })
            .collect();
        snapshots.sort_by(|a, b| a.domain.cmp(&b.domain));
        snapshots
    }

    /// Increment variety counter for a domain.
    ///
    /// expect: "The system increments variety counters to drive loop closure"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — variety counter drives loop closure
    /// \[P4\] Constraining: Clear Boundaries — domain isolation enforces OCAP boundary
    /// pre:  domain and state_name are non-empty
    /// post: variety counter incremented
    pub async fn increment_variety(&self, domain: &str, state_name: &str) {
        {
            let mut state = self.state.write().await;
            state.tracker.prune_idle();
            state.tracker.counter(domain).increment(state_name);
        }
        self.check_variety(domain).await;
    }

    /// Record a completed agent turn for the native-first rate sensor.
    ///
    /// Non-substantive turns (short prompts, acknowledgments, mode
    /// toggles) are the legitimate skip, not an error — the sensor measures
    /// drift on real work only.
    ///
    /// expect: "Regulation senses instrument absence on agent turns, not only tool failures"
    /// [P9] Motivating: Homeostatic Self-Regulation — closes the drift feedback loop's unsensed leg
    /// pre:  none
    /// post: substantive turns are recorded into the rolling window; non-substantive turns leave the window unchanged
    pub async fn record_agent_turn(&self, substantive: bool, native_first: bool) {
        if !substantive {
            return;
        }
        let mut state = self.state.write().await;
        state.native_first.record(native_first);
    }

    /// The rolling native-first rate over recorded substantive turns:
    /// (rate, samples). Returns `None` when no substantive turns have been
    /// recorded — the no-data state, never a fabricated 0.0 (which would
    /// read as perfect instrument compliance while nothing has been
    /// measured).
    pub async fn native_first_rate(&self) -> Option<(f64, u64)> {
        let state = self.state.read().await;
        state.native_first.rate()
    }

    /// Record a typed neuro-symbolic receipt from an oracle boundary
    /// (`onto_anchor`, `lisp_eval`, `lean_check`, `cargo`, `render_template`).
    ///
    /// expect: "Regulation senses P->D translation gaps and shortcut risks alongside oracle pass/fail"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — closes the S1->S4 neuro-symbolic telemetry seam
    /// \[P8\] Constraining: Semantic Grounding — keeps structural pass distinct from translation/shortcut flags
    /// pre:  none
    /// post: receipt appended to the bounded neuro-symbolic window (oldest evicted at capacity)
    pub async fn record_neurosymbolic_receipt(&self, receipt: NeurosymbolicReceipt) {
        let mut state = self.state.write().await;
        state.neurosymbolic_receipts.record(receipt);
    }

    /// Summarize the rolling window of neuro-symbolic receipts.
    ///
    /// An empty window returns zero counts (never fabricated rates).
    pub async fn neurosymbolic_summary(&self) -> NeurosymbolicSummary {
        let state = self.state.read().await;
        state.neurosymbolic_receipts.summary()
    }

    /// Record raw orthogonal execution costs for one completed/cancelled/failed
    /// agent turn into the bounded rolling window.
    pub async fn record_turn_cost(&self, record: TurnCostRecord) {
        let mut state = self.state.write().await;
        state.turn_costs.record(record);
    }

    /// Summarize the rolling window of turn execution costs, including
    /// dimensionless baseline ratios for the latest turn when at least two
    /// turns have been recorded.
    pub async fn turn_cost_summary(&self) -> TurnCostSummary {
        let state = self.state.read().await;
        state.turn_costs.summary()
    }

    /// Check variety health for a domain.
    ///
    /// expect: "I can check variety levels to determine if an alert is needed"
    /// \[P9\] Motivating: Homeostatic Self-Regulation — variety check drives loop closure
    /// \[P4\] Constraining: Clear Boundaries — threshold gating enforces boundary
    /// pre:  domain is non-empty
    /// post: returns Some(alert) if variety below threshold, None if healthy
    pub async fn check_variety(&self, domain: &str) -> Option<RuntimeAlert> {
        let counter = {
            let state = self.state.read().await;
            state
                .tracker
                .counters()
                .get(domain)
                .cloned()
                .unwrap_or_else(VarietyTracker::new)
        };

        let state = self.state.write().await;
        let mut mgr = state.algedonic.write();
        mgr.check(&counter, domain).cloned()
    }

    /// Calibrate the variety threshold for a domain.
    ///
    /// expect: "I can calibrate variety thresholds from real usage patterns"
    /// \[P7\] Motivating: Evolutionary Architecture — threshold parameter emerged from real usage
    /// \[P4\] Constraining: Clear Boundaries — threshold gating enforces boundary
    /// pre:  domain is non-empty, new_threshold > 0
    /// post: threshold updated for domain; returns false when the effective
    /// threshold was already `new_threshold`
    pub async fn calibrate_threshold(&self, domain: &str, new_threshold: u64) -> bool {
        let state = self.state.write().await;
        let changed = state
            .algedonic
            .write()
            .set_expected_variety(domain, new_threshold);
        drop(state);
        changed
    }
}

impl Default for RegulationLedger {
    fn default() -> Self {
        Self::with_threshold(DEFAULT_VARIETY_MAX_DEFICIT as u64)
    }
}

/// Placeholder event sink used before a durable `RegulationArchive` is wired
/// or in contexts where Regulation event persistence is intentionally absent.
///
/// Drops events and returns `Err` so regulation callers never mistake a dropped
/// record for confirmed SQLCipher persistence or mark archive retention in
/// the pending-alert ledger before `curator.db` opens.
pub struct NoopEventSink;

impl RegulationSink for NoopEventSink {
    fn persist(&self, _event: &RegulationRecord) -> Result<(), hkask_types::InfrastructureError> {
        Err(hkask_types::InfrastructureError::database(
            "NoopEventSink: durable RegulationArchive is not configured",
        ))
    }

    fn persist_if_absent(
        &self,
        _source_event_id: &str,
        event: &RegulationRecord,
    ) -> Result<bool, hkask_types::InfrastructureError> {
        self.persist(event)?;
        Ok(true)
    }
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
