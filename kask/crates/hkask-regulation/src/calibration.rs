//! Forecast calibration diagnostics — reliability bins and Brier score.
//!
//! This module computes calibration over recorded `(forecast, outcome)`
//! pairs. It does not collect forecasts, define outcomes, or set
//! `ForecastBasis::calibrated`. The shadow study must seal its criterion
//! (minimum samples, reliability-bin tolerance, Brier reference) before
//! scoring; a report computed here is evidence for that criterion, never a
//! license to choose the threshold after seeing the forecasts.

use std::collections::VecDeque;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::forecast::{saturation_event, timeout_event};
use crate::inference_resilience::InferenceSnapshot;

/// Which forecast/outcome pair a calibration report scores.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForecastKind {
    Timeout,
    Saturation,
}

/// One advisory forecast recorded for the shadow calibration study.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowForecast {
    pub id: u64,
    pub issued_at: DateTime<Utc>,
    pub horizon_secs: u64,
    pub timeout_probability: f64,
    pub saturation_probability: f64,
}

/// One caller-asserted outcome for a recorded forecast. The recorder does
/// not define the outcome: `definition_id` names the sealed outcome
/// definition the caller applied, and scoring is always scoped to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShadowOutcome {
    pub forecast_id: u64,
    pub observed_at: DateTime<Utc>,
    pub timeout_occurred: bool,
    pub saturation_occurred: bool,
    pub definition_id: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ShadowRecordError {
    #[error("shadow recorder capacity must be positive")]
    ZeroCapacity,
    #[error("forecast probability must be finite and in [0,1], got {0}")]
    InvalidProbability(f64),
    #[error("outcome definition id must not be blank")]
    BlankDefinition,
    #[error("forecast {0} is not recorded (evicted or never recorded)")]
    ForecastNotFound(u64),
    #[error("forecast {0} already has an outcome")]
    DuplicateOutcome(u64),
    #[error("outcome for forecast {0} falls outside its horizon")]
    OutsideHorizon(u64),
}

/// Bounded shadow forecast/outcome recorder. It is a sink only: it does not
/// collect forecasts from the sensor, define outcomes, or set
/// `ForecastBasis::calibrated`. Forecasts without an outcome are missing,
/// never imputed; outcomes are scoped to the sealed definition that produced
/// them.
///
/// Deliberately `Serialize`-only: `Deserialize` would bypass the constructor
/// and mutation invariants (positive capacity, valid probabilities, one
/// outcome per live forecast). Add a validating `TryFrom` before any
/// persistence path.
#[derive(Debug, Clone, Serialize)]
pub struct ShadowRecorder {
    capacity: usize,
    forecasts: VecDeque<ShadowForecast>,
    outcomes: Vec<ShadowOutcome>,
    next_id: u64,
}

impl ShadowRecorder {
    pub fn new(capacity: usize) -> Result<Self, ShadowRecordError> {
        if capacity == 0 {
            return Err(ShadowRecordError::ZeroCapacity);
        }
        Ok(Self {
            capacity,
            forecasts: VecDeque::new(),
            outcomes: Vec::new(),
            next_id: 1,
        })
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.forecasts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.forecasts.is_empty()
    }

    pub fn outcome_count(&self) -> usize {
        self.outcomes.len()
    }

    pub fn pending_outcome_count(&self) -> usize {
        self.forecasts.len() - self.outcomes.len()
    }

    /// Record one advisory forecast, evicting the oldest forecast and its
    /// outcome when the bounded capacity is reached.
    pub fn record_forecast(
        &mut self,
        issued_at: DateTime<Utc>,
        horizon_secs: u64,
        timeout_probability: f64,
        saturation_probability: f64,
    ) -> Result<u64, ShadowRecordError> {
        for probability in [timeout_probability, saturation_probability] {
            if !probability.is_finite() || !(0.0..=1.0).contains(&probability) {
                return Err(ShadowRecordError::InvalidProbability(probability));
            }
        }
        if self.forecasts.len() == self.capacity {
            if let Some(evicted) = self.forecasts.pop_front() {
                self.outcomes
                    .retain(|outcome| outcome.forecast_id != evicted.id);
            }
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.forecasts.push_back(ShadowForecast {
            id,
            issued_at,
            horizon_secs,
            timeout_probability,
            saturation_probability,
        });
        Ok(id)
    }

    /// Record the caller-asserted outcome for a forecast. One outcome per
    /// forecast: a second outcome is refused rather than allowing a
    /// post-hoc choice among definitions.
    pub fn record_outcome(
        &mut self,
        forecast_id: u64,
        observed_at: DateTime<Utc>,
        timeout_occurred: bool,
        saturation_occurred: bool,
        definition_id: impl Into<String>,
    ) -> Result<(), ShadowRecordError> {
        let definition_id = definition_id.into();
        if definition_id.trim().is_empty() {
            return Err(ShadowRecordError::BlankDefinition);
        }
        let forecast = self
            .forecasts
            .iter()
            .find(|forecast| forecast.id == forecast_id)
            .ok_or(ShadowRecordError::ForecastNotFound(forecast_id))?;
        if self
            .outcomes
            .iter()
            .any(|outcome| outcome.forecast_id == forecast_id)
        {
            return Err(ShadowRecordError::DuplicateOutcome(forecast_id));
        }
        let deadline = forecast.issued_at
            + chrono::Duration::seconds(forecast.horizon_secs.min(i64::MAX as u64) as i64);
        if observed_at < forecast.issued_at || observed_at > deadline {
            return Err(ShadowRecordError::OutsideHorizon(forecast_id));
        }
        self.outcomes.push(ShadowOutcome {
            forecast_id,
            observed_at,
            timeout_occurred,
            saturation_occurred,
            definition_id,
        });
        Ok(())
    }

    /// Recorded `(forecast, outcome)` pairs for one kind and one sealed
    /// outcome definition. Forecasts without an outcome, and outcomes from
    /// another definition, are excluded — missing is never imputed.
    pub fn pairs(&self, kind: ForecastKind, definition_id: &str) -> Vec<(f64, bool)> {
        self.forecasts
            .iter()
            .filter_map(|forecast| {
                let outcome = self.outcomes.iter().find(|outcome| {
                    outcome.forecast_id == forecast.id && outcome.definition_id == definition_id
                })?;
                Some(match kind {
                    ForecastKind::Timeout => {
                        (forecast.timeout_probability, outcome.timeout_occurred)
                    }
                    ForecastKind::Saturation => {
                        (forecast.saturation_probability, outcome.saturation_occurred)
                    }
                })
            })
            .collect()
    }

    /// Calibration report over the recorded pairs, against a criterion that
    /// was fixed before scoring.
    pub fn report(
        &self,
        kind: ForecastKind,
        definition_id: &str,
        criterion: CalibrationCriterion,
    ) -> CalibrationReport {
        calibration_report(&self.pairs(kind, definition_id), criterion)
    }
}

/// The pre-declared calibration criterion. All fields are fixed before the
/// forecasts are scored.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CalibrationCriterion {
    /// Minimum recorded forecasts before a calibration claim is admissible.
    pub min_samples: usize,
    /// Number of equal-width reliability bins over `[0,1]`.
    pub bin_count: usize,
    /// Maximum count-weighted mean |forecast − observed frequency| across
    /// non-empty bins.
    pub max_mean_bin_error: f64,
    /// Brier reference (for example climatology). The score must be <= this.
    pub brier_reference: f64,
}

/// One equal-width reliability bin.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ReliabilityBin {
    pub lower: f64,
    pub upper: f64,
    pub count: usize,
    pub mean_forecast: f64,
    pub observed_frequency: f64,
}

/// Calibration diagnostics over recorded forecasts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CalibrationReport {
    pub sample_count: usize,
    pub brier_score: f64,
    pub brier_reference: f64,
    /// `1 − brier/reference`; positive means better than the reference.
    pub brier_skill_score: f64,
    /// Count-weighted mean absolute reliability error over non-empty bins.
    pub mean_reliability_error: f64,
    pub bins: Vec<ReliabilityBin>,
    /// True only when every pre-declared criterion condition holds.
    pub meets_criterion: bool,
}

/// Mean squared probability error. `None` for an empty sample.
pub fn brier_score(pairs: &[(f64, bool)]) -> Option<f64> {
    if pairs.is_empty() {
        return None;
    }
    let total: f64 = pairs
        .iter()
        .map(|(forecast, outcome)| {
            let observed = if *outcome { 1.0 } else { 0.0 };
            (forecast.clamp(0.0, 1.0) - observed).powi(2)
        })
        .sum();
    Some(total / pairs.len() as f64)
}

/// Equal-width reliability bins over `[0,1]`. A forecast of exactly 1.0 lands
/// in the last bin. Empty bins are retained with zero counts so the report
/// shape is stable.
pub fn reliability_bins(pairs: &[(f64, bool)], bin_count: usize) -> Vec<ReliabilityBin> {
    let bin_count = bin_count.max(1);
    let mut bins: Vec<ReliabilityBin> = (0..bin_count)
        .map(|index| ReliabilityBin {
            lower: index as f64 / bin_count as f64,
            upper: (index + 1) as f64 / bin_count as f64,
            count: 0,
            mean_forecast: 0.0,
            observed_frequency: 0.0,
        })
        .collect();
    let mut forecast_sums = vec![0.0; bin_count];
    let mut outcome_sums = vec![0.0; bin_count];

    for (forecast, outcome) in pairs {
        let forecast = forecast.clamp(0.0, 1.0);
        let index = ((forecast * bin_count as f64).floor() as usize).min(bin_count - 1);
        bins[index].count += 1;
        forecast_sums[index] += forecast;
        outcome_sums[index] += if *outcome { 1.0 } else { 0.0 };
    }

    for (index, bin) in bins.iter_mut().enumerate() {
        if bin.count > 0 {
            bin.mean_forecast = forecast_sums[index] / bin.count as f64;
            bin.observed_frequency = outcome_sums[index] / bin.count as f64;
        }
    }
    bins
}

/// Compute the report against a pre-declared criterion. The criterion is
/// never derived from `pairs`.
pub fn calibration_report(
    pairs: &[(f64, bool)],
    criterion: CalibrationCriterion,
) -> CalibrationReport {
    let bins = reliability_bins(pairs, criterion.bin_count);
    let sample_count = pairs.len();
    let brier = brier_score(pairs).unwrap_or(f64::NAN);
    let weighted_error: f64 = bins
        .iter()
        .filter(|bin| bin.count > 0)
        .map(|bin| bin.count as f64 * (bin.mean_forecast - bin.observed_frequency).abs())
        .sum();
    let mean_reliability_error = if sample_count == 0 {
        f64::NAN
    } else {
        weighted_error / sample_count as f64
    };
    let brier_skill_score = if criterion.brier_reference > 0.0 {
        1.0 - brier / criterion.brier_reference
    } else {
        f64::NAN
    };
    let meets_criterion = sample_count >= criterion.min_samples
        && sample_count > 0
        && brier.is_finite()
        && brier <= criterion.brier_reference
        && mean_reliability_error.is_finite()
        && mean_reliability_error <= criterion.max_mean_bin_error;

    CalibrationReport {
        sample_count,
        brier_score: brier,
        brier_reference: criterion.brier_reference,
        brier_skill_score,
        mean_reliability_error,
        bins,
        meets_criterion,
    }
}

/// The E4 baseline observation window's durable sink. Snapshots only: the
/// recorder does not enable the forecast sensor, score forecasts, or set
/// `ForecastBasis::calibrated`. The window is the disjoint pre-shadow history
/// the seal packet's climatology Brier reference is computed from.
pub trait BaselineSnapshotSink: Send + Sync {
    /// Append one snapshot. Implementations bound their own retention and
    /// surface failure; the caller (the cybernetics loop) logs and continues.
    fn append(&self, snapshot: &InferenceSnapshot) -> Result<(), BaselineSnapshotError>;

    /// Count and observed-time bounds of the stored window. Curator status
    /// and the seal packet read these so the baseline window is explicit,
    /// never implied.
    fn summary(&self) -> Result<BaselineWindowSummary, BaselineSnapshotError>;

    /// Every stored snapshot in observed-time order.
    fn snapshots(&self) -> Result<Vec<InferenceSnapshot>, BaselineSnapshotError>;
}

/// Count and observed-time bounds of a baseline observation window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaselineWindowSummary {
    pub snapshot_count: u64,
    pub first_observed_at: Option<DateTime<Utc>>,
    pub last_observed_at: Option<DateTime<Utc>>,
}

/// One event's baseline rate and the in-sample constant-rate Brier reference
/// `p(1-p)`. This is a reference candidate for the seal gate, not a shadow
/// score and not a calibration claim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventClimatology {
    pub event_count: u64,
    pub event_rate: Option<f64>,
    pub brier_reference: Option<f64>,
}

/// Provisional baseline climatology over per-snapshot forward horizon windows.
///
/// Windows overlap and follow the draft E4 outcome definition: `S0` is the
/// last snapshot at or before the issue time, `S1..Sn` lie in
/// `(t, t + horizon]`, timeout checks adjacent pairs from `S0` through `Sn`,
/// saturation checks `S1..Sn`, and a window with no future snapshot is
/// missing (never a non-event). The Brier reference is the in-sample
/// constant-rate score, not a score on shadow outcomes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BaselineClimatology {
    pub horizon_secs: u64,
    pub timeout_transition_count: u64,
    pub saturation_snapshot_count: u64,
    pub largest_observation_gap_secs: Option<u64>,
    pub scored_windows: u64,
    pub missing_windows: u64,
    pub timeout: EventClimatology,
    pub saturation: EventClimatology,
}

/// Compute the baseline event rates and in-sample Brier references for the
/// two draft E4 outcomes. `snapshots` must be in observed-time order, as
/// returned by `BaselineSnapshotSink::snapshots`.
#[must_use]
pub fn baseline_climatology(
    snapshots: &[InferenceSnapshot],
    horizon_secs: u64,
) -> BaselineClimatology {
    debug_assert!(
        snapshots
            .windows(2)
            .all(|pair| pair[0].observed_at <= pair[1].observed_at),
        "baseline_climatology requires snapshots in observed-time order"
    );
    let mut timeout_transition_count = 0u64;
    let mut saturation_snapshot_count = 0u64;
    let mut largest_observation_gap_secs = None;

    for snapshot in snapshots {
        if saturation_event(snapshot) {
            saturation_snapshot_count += 1;
        }
    }
    for pair in snapshots.windows(2) {
        if timeout_event(&pair[0], &pair[1]) {
            timeout_transition_count += 1;
        }
        let gap = pair[1]
            .observed_at
            .signed_duration_since(pair[0].observed_at)
            .num_seconds();
        if let Ok(gap) = u64::try_from(gap) {
            largest_observation_gap_secs =
                Some(largest_observation_gap_secs.map_or(gap, |current: u64| current.max(gap)));
        }
    }

    let horizon = chrono::Duration::from_std(std::time::Duration::from_secs(horizon_secs))
        .unwrap_or_else(|_| chrono::Duration::zero());
    let last_observed_at = snapshots.last().map(|last| last.observed_at);
    let mut scored_windows = 0u64;
    let mut missing_windows = 0u64;
    let mut timeout_events = 0u64;
    let mut saturation_events = 0u64;

    // Two-pointer sliding window over `(index, right)` where `snapshots[k].observed_at <= end`
    // for every `k` in `index + 1 .. right`. Because `snapshots` is in observed-time order,
    // `end = s0.observed_at + horizon` is monotonically non-decreasing, so each snapshot enters
    // and leaves the window at most once (O(N)).
    let mut right = 1usize;
    let mut window_timeouts = 0usize;
    let mut window_saturations = 0usize;

    for (index, s0) in snapshots.iter().enumerate() {
        if index > 0 {
            if right > index {
                window_timeouts -=
                    usize::from(timeout_event(&snapshots[index - 1], &snapshots[index]));
                window_saturations -= usize::from(saturation_event(&snapshots[index]));
            } else {
                right = index + 1;
            }
        }
        let Some(end) = s0.observed_at.checked_add_signed(horizon) else {
            missing_windows += 1;
            continue;
        };
        while right < snapshots.len() && snapshots[right].observed_at <= end {
            window_timeouts += usize::from(timeout_event(&snapshots[right - 1], &snapshots[right]));
            window_saturations += usize::from(saturation_event(&snapshots[right]));
            right += 1;
        }
        let has_future = right > index + 1;
        let covered_to_horizon = last_observed_at.is_some_and(|last| last >= end);
        if has_future && covered_to_horizon {
            scored_windows += 1;
            timeout_events += u64::from(window_timeouts > 0);
            saturation_events += u64::from(window_saturations > 0);
        } else {
            missing_windows += 1;
        }
    }

    BaselineClimatology {
        horizon_secs,
        timeout_transition_count,
        saturation_snapshot_count,
        largest_observation_gap_secs,
        scored_windows,
        missing_windows,
        timeout: event_climatology(timeout_events, scored_windows),
        saturation: event_climatology(saturation_events, scored_windows),
    }
}

fn event_climatology(event_count: u64, scored_windows: u64) -> EventClimatology {
    if scored_windows == 0 {
        return EventClimatology {
            event_count,
            event_rate: None,
            brier_reference: None,
        };
    }
    let rate = event_count as f64 / scored_windows as f64;
    EventClimatology {
        event_count,
        event_rate: Some(rate),
        brier_reference: Some(rate * (1.0 - rate)),
    }
}

#[derive(Debug, thiserror::Error)]
#[error("baseline snapshot store: {0}")]
pub struct BaselineSnapshotError(pub String);

#[cfg(test)]
mod tests {
    use super::*;

    fn criterion() -> CalibrationCriterion {
        CalibrationCriterion {
            min_samples: 4,
            bin_count: 2,
            max_mean_bin_error: 0.1,
            brier_reference: 0.25,
        }
    }

    #[test]
    fn empty_sample_has_no_brier_score() {
        assert_eq!(brier_score(&[]), None);
        let report = calibration_report(&[], criterion());
        assert!(!report.meets_criterion);
        assert!(report.brier_score.is_nan());
    }

    #[test]
    fn perfect_forecasts_score_zero() {
        let pairs = [(1.0, true), (0.0, false), (1.0, true), (0.0, false)];
        assert_eq!(brier_score(&pairs), Some(0.0));
        let report = calibration_report(&pairs, criterion());
        assert!(report.meets_criterion);
        assert_eq!(report.mean_reliability_error, 0.0);
        assert_eq!(report.brier_skill_score, 1.0);
    }

    #[test]
    fn constant_half_forecast_has_reference_brier() {
        let pairs = [(0.5, true), (0.5, false), (0.5, true), (0.5, false)];
        assert_eq!(brier_score(&pairs), Some(0.25));
        let report = calibration_report(&pairs, criterion());
        assert!(report.meets_criterion, "0.25 meets a 0.25 reference");
        assert_eq!(report.brier_skill_score, 0.0);
    }

    #[test]
    fn bins_are_equal_width_and_include_one_in_the_last_bin() {
        let pairs = [(0.0, false), (0.49, false), (0.5, true), (1.0, true)];
        let bins = reliability_bins(&pairs, 2);
        assert_eq!(bins.len(), 2);
        assert_eq!(bins[0].count, 2);
        assert_eq!(bins[1].count, 2);
        assert_eq!(bins[0].lower, 0.0);
        assert_eq!(bins[0].upper, 0.5);
        assert_eq!(bins[1].lower, 0.5);
        assert_eq!(bins[1].upper, 1.0);
        assert_eq!(bins[1].observed_frequency, 1.0);
    }

    #[test]
    fn insufficient_samples_fail_the_criterion() {
        let pairs = [(0.9, true), (0.1, false)];
        let report = calibration_report(&pairs, criterion());
        assert!(!report.meets_criterion);
    }

    #[test]
    fn miscalibration_fails_the_bin_tolerance() {
        // Forecasts are confidently wrong: Brier 1.0 and maximal bin error.
        let pairs = [(0.9, false), (0.9, false), (0.1, true), (0.1, true)];
        let report = calibration_report(&pairs, criterion());
        assert!(!report.meets_criterion);
        assert!(report.mean_reliability_error > 0.1);
    }

    fn at(secs: i64) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(secs, 0).expect("timestamp")
    }

    fn baseline_snapshot(secs: i64, timeouts: u64, in_flight: usize) -> InferenceSnapshot {
        InferenceSnapshot {
            observed_at: at(secs),
            in_flight,
            max_concurrency: 10,
            recent_timeout_count: timeouts,
            circuit_state: crate::inference_resilience::InferenceCircuitState::Closed,
        }
    }

    #[test]
    fn baseline_climatology_counts_horizon_events_and_missing_windows() {
        let snapshots = vec![
            baseline_snapshot(0, 0, 0),
            baseline_snapshot(10, 1, 10),
            baseline_snapshot(20, 1, 0),
            baseline_snapshot(30, 2, 10),
        ];
        let climatology = baseline_climatology(&snapshots, 10);

        assert_eq!(climatology.timeout_transition_count, 2);
        assert_eq!(climatology.saturation_snapshot_count, 2);
        assert_eq!(climatology.largest_observation_gap_secs, Some(10));
        assert_eq!(climatology.scored_windows, 3);
        assert_eq!(climatology.missing_windows, 1);
        assert_eq!(climatology.timeout.event_count, 2);
        assert_eq!(climatology.saturation.event_count, 2);
        assert_eq!(climatology.timeout.event_rate, Some(2.0 / 3.0));
        assert_eq!(climatology.saturation.event_rate, Some(2.0 / 3.0));
        let expected_brier = 2.0 / 9.0;
        assert!(
            (climatology.timeout.brier_reference.expect("reference") - expected_brier).abs()
                < f64::EPSILON
        );
        assert!(
            (climatology.saturation.brier_reference.expect("reference") - expected_brier).abs()
                < f64::EPSILON
        );
    }

    #[test]
    fn zero_event_baseline_has_zero_brier_reference_not_no_data() {
        let snapshots = vec![
            baseline_snapshot(0, 0, 0),
            baseline_snapshot(10, 0, 0),
            baseline_snapshot(20, 0, 0),
        ];
        let climatology = baseline_climatology(&snapshots, 10);

        assert_eq!(climatology.scored_windows, 2);
        assert_eq!(climatology.missing_windows, 1);
        assert_eq!(climatology.timeout.event_count, 0);
        assert_eq!(climatology.timeout.event_rate, Some(0.0));
        assert_eq!(climatology.timeout.brier_reference, Some(0.0));
        assert_eq!(climatology.saturation.event_rate, Some(0.0));
        assert_eq!(climatology.saturation.brier_reference, Some(0.0));

        let empty = baseline_climatology(&[], 60);
        assert_eq!(empty.scored_windows, 0);
        assert_eq!(empty.timeout.event_rate, None);
        assert_eq!(empty.timeout.brier_reference, None);
    }

    #[test]
    fn baseline_climatology_sliding_window_matches_reference_scan() {
        fn reference_climatology(
            snapshots: &[InferenceSnapshot],
            horizon_secs: u64,
        ) -> (u64, u64, u64, u64) {
            let horizon = chrono::Duration::from_std(std::time::Duration::from_secs(horizon_secs))
                .unwrap_or_else(|_| chrono::Duration::zero());
            let mut scored = 0u64;
            let mut missing = 0u64;
            let mut timeout_events = 0u64;
            let mut saturation_events = 0u64;
            for (index, s0) in snapshots.iter().enumerate() {
                let Some(end) = s0.observed_at.checked_add_signed(horizon) else {
                    missing += 1;
                    continue;
                };
                let mut previous = s0;
                let mut has_future = false;
                let mut timeout_occurred = false;
                let mut saturation_occurred = false;
                for current in &snapshots[index + 1..] {
                    if current.observed_at > end {
                        break;
                    }
                    has_future = true;
                    if timeout_event(previous, current) {
                        timeout_occurred = true;
                    }
                    if saturation_event(current) {
                        saturation_occurred = true;
                    }
                    previous = current;
                }
                let covered = snapshots.last().is_some_and(|last| last.observed_at >= end);
                if has_future && covered {
                    scored += 1;
                    timeout_events += u64::from(timeout_occurred);
                    saturation_events += u64::from(saturation_occurred);
                } else {
                    missing += 1;
                }
            }
            (scored, missing, timeout_events, saturation_events)
        }

        let cases: &[(&str, Vec<InferenceSnapshot>, &[u64])] = &[
            ("empty", vec![], &[0, 10, 60]),
            ("single", vec![baseline_snapshot(0, 0, 10)], &[0, 10, 60]),
            (
                "duplicates_and_gaps",
                vec![
                    baseline_snapshot(0, 0, 0),
                    baseline_snapshot(0, 1, 10),
                    baseline_snapshot(5, 1, 0),
                    baseline_snapshot(120, 1, 0),
                    baseline_snapshot(130, 2, 0),
                    baseline_snapshot(130, 2, 10),
                    baseline_snapshot(145, 0, 0),
                    baseline_snapshot(155, 1, 0),
                    baseline_snapshot(200, 1, 10),
                ],
                &[0, 5, 10, 30, 60, 150],
            ),
            (
                "dense_burst",
                (0..40)
                    .map(|i| {
                        baseline_snapshot(i * 10, (i / 7) as u64, if i % 9 == 0 { 10 } else { 2 })
                    })
                    .collect(),
                &[0, 10, 25, 60, 120],
            ),
            (
                "timestamp_overflow_tail",
                vec![
                    baseline_snapshot(0, 0, 0),
                    baseline_snapshot(10, 1, 10),
                    InferenceSnapshot {
                        observed_at: chrono::DateTime::<Utc>::MAX_UTC,
                        in_flight: 10,
                        max_concurrency: 10,
                        recent_timeout_count: 2,
                        circuit_state: crate::inference_resilience::InferenceCircuitState::Closed,
                    },
                ],
                &[10, 60],
            ),
        ];

        for (name, snapshots, horizons) in cases {
            for &horizon_secs in *horizons {
                let actual = baseline_climatology(snapshots, horizon_secs);
                let (scored, missing, timeout_events, saturation_events) =
                    reference_climatology(snapshots, horizon_secs);
                assert_eq!(
                    (
                        actual.scored_windows,
                        actual.missing_windows,
                        actual.timeout.event_count,
                        actual.saturation.event_count,
                    ),
                    (scored, missing, timeout_events, saturation_events),
                    "parity mismatch on case {name} horizon={horizon_secs}"
                );
            }
        }
    }

    #[test]
    fn recorder_pairs_by_kind_and_definition() {
        let mut recorder = ShadowRecorder::new(8).expect("recorder");
        let first = recorder
            .record_forecast(at(0), 60, 0.8, 0.2)
            .expect("forecast");
        let second = recorder
            .record_forecast(at(10), 60, 0.3, 0.7)
            .expect("forecast");
        recorder
            .record_outcome(first, at(30), true, false, "e4-outcome-v1")
            .expect("outcome");
        recorder
            .record_outcome(second, at(40), false, true, "e4-outcome-v1")
            .expect("outcome");

        assert_eq!(
            recorder.pairs(ForecastKind::Timeout, "e4-outcome-v1"),
            vec![(0.8, true), (0.3, false)]
        );
        assert_eq!(
            recorder.pairs(ForecastKind::Saturation, "e4-outcome-v1"),
            vec![(0.2, false), (0.7, true)]
        );
        assert!(
            recorder
                .pairs(ForecastKind::Timeout, "another-definition")
                .is_empty(),
            "outcomes are scoped to the definition that produced them"
        );
        assert_eq!(recorder.pending_outcome_count(), 0);
    }

    #[test]
    fn recorder_does_not_impute_missing_outcomes() {
        let mut recorder = ShadowRecorder::new(8).expect("recorder");
        let scored = recorder
            .record_forecast(at(0), 60, 0.9, 0.1)
            .expect("forecast");
        recorder
            .record_forecast(at(1), 60, 0.2, 0.8)
            .expect("unscored forecast");
        recorder
            .record_outcome(scored, at(30), true, false, "e4-outcome-v1")
            .expect("outcome");

        assert_eq!(
            recorder.pairs(ForecastKind::Timeout, "e4-outcome-v1"),
            vec![(0.9, true)]
        );
        assert_eq!(recorder.pending_outcome_count(), 1);
    }

    #[test]
    fn recorder_refuses_invalid_input() {
        assert!(matches!(
            ShadowRecorder::new(0),
            Err(ShadowRecordError::ZeroCapacity)
        ));
        let mut recorder = ShadowRecorder::new(2).expect("recorder");
        assert!(matches!(
            recorder.record_forecast(at(0), 60, 1.5, 0.0),
            Err(ShadowRecordError::InvalidProbability(_))
        ));
        assert!(matches!(
            recorder.record_forecast(at(0), 60, f64::NAN, 0.0),
            Err(ShadowRecordError::InvalidProbability(_))
        ));
        let id = recorder
            .record_forecast(at(0), 60, 0.5, 0.5)
            .expect("forecast");
        assert!(matches!(
            recorder.record_outcome(id, at(1), true, false, "  "),
            Err(ShadowRecordError::BlankDefinition)
        ));
        assert!(matches!(
            recorder.record_outcome(999, at(1), true, false, "e4-outcome-v1"),
            Err(ShadowRecordError::ForecastNotFound(999))
        ));
    }

    #[test]
    fn recorder_refuses_duplicate_and_out_of_horizon_outcomes() {
        let mut recorder = ShadowRecorder::new(2).expect("recorder");
        let id = recorder
            .record_forecast(at(100), 60, 0.5, 0.5)
            .expect("forecast");
        assert!(matches!(
            recorder.record_outcome(id, at(99), true, false, "e4-outcome-v1"),
            Err(ShadowRecordError::OutsideHorizon(_))
        ));
        assert!(matches!(
            recorder.record_outcome(id, at(161), true, false, "e4-outcome-v1"),
            Err(ShadowRecordError::OutsideHorizon(_))
        ));
        recorder
            .record_outcome(id, at(160), true, false, "e4-outcome-v1")
            .expect("boundary outcome");
        assert!(matches!(
            recorder.record_outcome(id, at(120), false, true, "e4-outcome-v1"),
            Err(ShadowRecordError::DuplicateOutcome(_))
        ));
    }

    #[test]
    fn recorder_evicts_oldest_forecast_and_its_outcome_at_capacity() {
        let mut recorder = ShadowRecorder::new(2).expect("recorder");
        let first = recorder
            .record_forecast(at(0), 60, 0.1, 0.1)
            .expect("first");
        recorder
            .record_outcome(first, at(10), false, false, "e4-outcome-v1")
            .expect("outcome");
        recorder
            .record_forecast(at(1), 60, 0.2, 0.2)
            .expect("second");
        recorder
            .record_forecast(at(2), 60, 0.3, 0.3)
            .expect("third evicts first");

        assert_eq!(recorder.len(), 2);
        assert_eq!(recorder.outcome_count(), 0, "evicted outcome is removed");
        assert!(matches!(
            recorder.record_outcome(first, at(10), false, false, "e4-outcome-v1"),
            Err(ShadowRecordError::ForecastNotFound(_))
        ));
    }

    #[test]
    fn recorder_report_uses_the_predeclared_criterion() {
        let mut recorder = ShadowRecorder::new(8).expect("recorder");
        for (index, (forecast, outcome)) in [(1.0, true), (0.0, false), (1.0, true), (0.0, false)]
            .into_iter()
            .enumerate()
        {
            let id = recorder
                .record_forecast(at(index as i64), 60, forecast, 0.0)
                .expect("forecast");
            recorder
                .record_outcome(id, at(index as i64 + 1), outcome, false, "e4-outcome-v1")
                .expect("outcome");
        }
        let report = recorder.report(ForecastKind::Timeout, "e4-outcome-v1", criterion());
        assert!(report.meets_criterion);
        assert_eq!(report.sample_count, 4);
        assert_eq!(report.brier_score, 0.0);
    }
}
