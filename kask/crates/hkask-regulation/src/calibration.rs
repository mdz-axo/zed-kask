//! Forecast calibration diagnostics — reliability bins and Brier score.
//!
//! This module computes calibration over recorded `(forecast, outcome)`
//! pairs. It does not collect forecasts, define outcomes, or set
//! `ForecastBasis::calibrated`. The shadow study must seal its criterion
//! (minimum samples, reliability-bin tolerance, Brier reference) before
//! scoring; a report computed here is evidence for that criterion, never a
//! license to choose the threshold after seeing the forecasts.

use serde::{Deserialize, Serialize};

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
}
