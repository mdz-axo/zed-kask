#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! Shared superforecasting computation engine (Tetlock GJP methodology).
//!
//! Canonical implementations used by both `hkask-mcp-scenarios` and
//! the domain MCP servers (`hkask-mcp-scenarios`). No MCP or server dependencies — pure math.
//!
//! Pipeline:
//! 1. Fermi decomposition — confidence-weighted sub-question averaging
//! 2. Bayesian updating — P(H|E) = P(E|H) × P(H) / P(E)
//! 3. Brier scoring — (prediction - outcome)²

use thiserror::Error;

// ── Posterior engine (promoted from hkask-graph-widget, PR-08) ──────────
// The shared evidence-posterior engine: the scenarios server's
// `scenario_recompute_posteriors` tool and the graph widget's interactive
// re-propagation both delegate here — one implementation, no drift.
pub mod posterior;
pub use posterior::{
    Evidence, MAX_EXACT_MARGINALIZATION_PARENTS, PosteriorDependency, PosteriorNode,
    forward_marginals, is_polytree, recompute_posteriors,
};

// ── Error type ──────────────────────────────────────────────────────────────

#[derive(Debug, Error)]
pub enum ForecastError {
    #[error("probability {0} not in [0, 1] for '{1}'")]
    InvalidProbability(f64, String),

    #[error("brier: probabilities and outcomes have different lengths ({0} vs {1})")]
    BrierLengthMismatch(usize, usize),

    #[error("brier: no data provided")]
    BrierNoData,

    #[error("fermi: no confidence-weighted evidence")]
    NoFermiEvidence,
}

// ── Sub-question type (minimal — no serde dependency needed here) ───────────

/// A Fermi sub-question with an estimate and confidence weight.
#[derive(Debug, Clone)]
pub struct FermiQuestion {
    pub question: String,
    pub estimate: f64,
    pub confidence: f64,
}

impl FermiQuestion {
    pub fn new(question: String, estimate: f64, confidence: f64) -> Self {
        Self {
            question,
            estimate,
            confidence,
        }
    }
}

// ── Fermi decomposition ────────────────────────────────────────────────────

/// Fermi decomposition calibration. Weighted average of sub-question
/// estimates by confidence. Returns Err if any sub-question has an estimate
/// or confidence outside [0, 1], or if there is no confidence-weighted
/// evidence (empty input or all-zero confidence). The neutral 0.5 is never
/// synthesized: a missing anchor is an evidence gap, not a prior.
#[must_use = "calibration result should be used or the error handled"]
pub fn calibrate_from_fermi(questions: &[FermiQuestion]) -> Result<f64, ForecastError> {
    if questions.is_empty() {
        return Err(ForecastError::NoFermiEvidence);
    }
    for q in questions {
        if !q.estimate.is_finite() || !(0.0..=1.0).contains(&q.estimate) {
            return Err(ForecastError::InvalidProbability(
                q.estimate,
                q.question.clone(),
            ));
        }
        if !q.confidence.is_finite() || !(0.0..=1.0).contains(&q.confidence) {
            return Err(ForecastError::InvalidProbability(
                q.confidence,
                format!("confidence for '{}'", q.question),
            ));
        }
    }
    let total_weight: f64 = questions.iter().map(|q| q.confidence).sum();
    if total_weight == 0.0 {
        return Err(ForecastError::NoFermiEvidence);
    }
    let weighted_sum: f64 = questions.iter().map(|q| q.estimate * q.confidence).sum();
    Ok(weighted_sum / total_weight)
}

// ── Bayesian updating ──────────────────────────────────────────────────────

/// Bayes' rule with total probability over `{H, not H}`:
/// https://www.probabilitycourse.com/chapter1/1_4_3_bayes_rule.php
/// With `joint = P(E|H) P(H)`, the feasible evidence rate is
/// `joint <= P(E) <= joint + P(not H)`, with `P(E) > 0`.
/// Allow roundoff of four machine epsilons relative to the violated bound,
/// never an absolute tolerance that could swamp rare evidence. Normalize any
/// roundoff at the lower bound to a posterior of 1.
#[must_use = "posterior probability should be used"]
pub fn bayesian_update(
    prior: f64,
    evidence_likelihood: f64,
    evidence_base_rate: f64,
) -> Option<f64> {
    let unit = |p: f64| p.is_finite() && (0.0..=1.0).contains(&p);
    if !unit(prior)
        || !unit(evidence_likelihood)
        || !unit(evidence_base_rate)
        || evidence_base_rate == 0.0
    {
        return None;
    }
    if prior == 1.0 {
        return (evidence_base_rate == evidence_likelihood).then_some(1.0);
    }
    let upper = evidence_likelihood.mul_add(prior, 1.0 - prior);
    const RELATIVE_ROUNDOFF: f64 = 4.0 * f64::EPSILON;
    if evidence_base_rate - upper > RELATIVE_ROUNDOFF * upper {
        return None;
    }
    // Scale both sides before multiplication when the evidence is tiny.
    // Multiplying first can round a subnormal joint all the way to zero or
    // to the entire evidence mass, even when the posterior is ordinary.
    let scale = if evidence_base_rate < f64::EPSILON {
        1.0 / f64::EPSILON
    } else {
        1.0
    };
    let evidence_mass = evidence_base_rate * scale;
    let joint = (evidence_likelihood * scale) * prior;
    if joint - evidence_mass > RELATIVE_ROUNDOFF * joint {
        return None;
    }
    Some(joint / evidence_mass.max(joint))
}

// ── Conditional-tree marginalization ────────────────────────────────────────

/// Marginalize a conditional probability table over independent parents.
///
/// P(E) = Σ_a P(E|a) · Π_i P(p_i)^a_i · (1 − P(p_i))^(1 − a_i)
///
/// where `a` ranges over the `2^n` bitmap of parent truth assignments
/// (`n = parent_marginals.len()`), bit `j` of `a` corresponds to
/// `parent_marginals[j]`, and `conditionals[a] = P(E | a)`. Missing
/// `conditionals` entries contribute 0 (matching the scenarios server's
/// `compute_marginal_probabilities`). The result is the raw marginal — callers
/// clamp to `[0, 1]`.
///
/// Cost is `O(2^n)`; callers must ensure `parent_marginals.len()` is small
/// (the scenarios server's event validation and the posterior engine both
/// refuse more than 20 parents in one group).
/// This is the single source of truth for the joint-marginalization formula —
/// `hkask-mcp-scenarios::superforecast::compute_marginal_probabilities` and
/// `hkask-graph-widget::propagate::recompute_marginals` both delegate here so the
/// math cannot drift between them.
#[must_use = "marginal probability should be used"]
pub fn marginalize(parent_marginals: &[f64], conditionals: &[f64]) -> f64 {
    let n_parents = parent_marginals.len();
    let n_assignments = 1usize << n_parents;
    let mut marginal = 0.0;
    for assignment in 0..n_assignments {
        let mut assignment_prob = 1.0;
        for (j, &parent_marginal) in parent_marginals.iter().enumerate() {
            let bit_set = (assignment >> j) & 1 == 1;
            assignment_prob *= if bit_set {
                parent_marginal
            } else {
                1.0 - parent_marginal
            };
        }
        if let Some(&conditional) = conditionals.get(assignment) {
            marginal += conditional * assignment_prob;
        }
    }
    marginal
}

/// Noisy-OR combination of independent causal channels:
/// `P(E) = 1 − Π_g (1 − P_g(E))`.
///
/// For a single channel this is (approximately) the identity: `1−(1−p)`
/// differs from `p` by at most 1 ULP in IEEE-754. The scenarios server's
/// multi-group marginalization and the posterior engine's group
/// combination share this one implementation (PR-08) so the interactive
/// re-propagation cannot drift from `scenario_quantify`.
#[must_use = "combined probability should be used"]
pub fn combine_independent_channels(channel_probabilities: &[f64]) -> f64 {
    channel_probabilities
        .iter()
        .fold(0.0, |combined, &probability| {
            // P(previous union) + P(next and none of the previous channels).
            probability.mul_add(1.0 - combined, combined)
        })
}

/// The MAIA three-level certainty tier for a probability, matching the
/// scenarios server's `CertaintyTier::from_probability` (which delegates here):
/// proximate (≥67%), probable (33–66%), possible (<33%). Single source of truth
/// for the thresholds so the server's tiering and the graph widget's node
/// coloring cannot drift.
#[must_use = "certainty tier should be used"]
pub fn certainty_tier(probability: f64) -> &'static str {
    if probability >= 0.67 {
        "proximate"
    } else if probability >= 0.33 {
        "probable"
    } else {
        "possible"
    }
}

// ── Brier scoring ──────────────────────────────────────────────────────────

/// Brier loss for a single binary forecast: (prediction - outcome)².
/// The caller must supply finite p in [0,1]. Raw loss alone does not
/// establish calibration, skill or usefulness.
#[must_use = "score should be used or recorded"]
pub fn brier_score(probability: f64, outcome_occurred: bool) -> f64 {
    (probability - if outcome_occurred { 1.0 } else { 0.0 }).powi(2)
}

// ── Hit-rate intervals ──────────────────────────────────────────────────────

/// Minimum resolved sample size before a bare hit-rate percentage may be
/// quoted as a headline. Below this the point estimate is unquotable without
/// its Wilson interval — "49% accurate" from three forecasts is noise
/// wearing a number (the Hodgson trap: a best result of 49% with a 95% CI of
/// [0, 100]).
pub const MIN_N_FOR_HEADLINE: usize = 30;

/// Wilson score interval (95%) for a binomial hit rate: `hits` successes in
/// `trials` attempts. Returns `None` when `trials == 0` — an absent sample is
/// not a zero rate. Served alongside every hit-rate percentage so the
/// estimate is never quoted without its uncertainty.
#[must_use = "an interval without its rate is as unquotable as a rate without its interval"]
pub fn wilson_bounds(hits: usize, trials: usize) -> Option<(f64, f64)> {
    if trials == 0 {
        return None;
    }
    // z = 1.95996 for a 95% two-sided interval.
    let z = 1.95996;
    let z_squared = z * z;
    let n = trials as f64;
    let p_hat = hits as f64 / n;
    let denominator = 1.0 + z_squared / n;
    let centre = p_hat + z_squared / (2.0 * n);
    let spread = z * (p_hat * (1.0 - p_hat) / n + z_squared / (4.0 * n * n)).sqrt();
    Some((
        ((centre - spread) / denominator).max(0.0),
        ((centre + spread) / denominator).min(1.0),
    ))
}

/// Natural log-odds (logit) of a probability. Interpolation and regression
/// over bounded probabilities happen in log-odds space — linear in p would
/// leak outside [0,1]. Input clamped to [1e-6, 1-1e-6] to keep the log finite.
#[must_use]
pub fn log_odds(probability: f64) -> f64 {
    let p = probability.clamp(1e-6, 1.0 - 1e-6);
    (p / (1.0 - p)).ln()
}

// ── Scenario risk core ────────────────────────────────────────────────
//
// The risk axis of the three-axes specification: probability-weighted risk
// measures over scenario-tree branches. Pure math over caller-supplied branch
// returns. Time and return stay simple by design; the complexity budget
// lives here.

/// One branch of a scenario tree with its probability and the company's
/// implied return under that branch.
///
/// `probability` is the branch's joint probability (product of path
/// conditionals); `branch_return` is the company's annualized return if the
/// branch realizes (from re-evaluating the DCF/RIM under the branch's
/// assumptions — the `branch_return` step of the risk core).
#[derive(Debug, Clone, Copy)]
pub struct BranchOutcome {
    pub probability: f64,
    pub branch_return: f64,
}

/// Probability-weighted risk measure over scenario branches.
#[derive(Debug, Clone, Copy)]
pub struct ScenarioRiskMeasure {
    /// Probability-weighted mean branch return (the scenario-implied
    /// expected return).
    pub expected_return: f64,
    /// σ_scenario: probability-weighted standard deviation of branch returns.
    pub sigma_scenario: f64,
    /// Number of branches.
    pub branch_count: usize,
    /// Sum of branch probabilities (diagnostic — 1.0 for a complete tree).
    pub probability_mass: f64,
}

/// Compute the scenario risk measure over a set of branches.
///
/// Branches need not sum to probability 1 (an incomplete tree is measurable —
/// the mass is reported so the caller can decide whether the residual is a
/// hold-out branch). Returns None when no branch has positive probability —
/// a risk measure over zero mass is undefined, never fabricated.
#[must_use = "risk measure should feed valuation"]
pub fn scenario_risk_measure(branches: &[BranchOutcome]) -> Option<ScenarioRiskMeasure> {
    let mass: f64 = branches.iter().map(|b| b.probability).sum();
    if mass <= 0.0 {
        return None;
    }
    let expected: f64 = branches
        .iter()
        .map(|b| b.probability * b.branch_return)
        .sum::<f64>()
        / mass;
    let variance: f64 = branches
        .iter()
        .map(|b| b.probability * (b.branch_return - expected).powi(2))
        .sum::<f64>()
        / mass;
    Some(ScenarioRiskMeasure {
        expected_return: expected,
        sigma_scenario: variance.sqrt(),
        branch_count: branches.len(),
        probability_mass: mass,
    })
}

/// Fuse realized market volatility with scenario-implied volatility.
///
/// Graceful degradation (per the three-axes spec): when `sigma_scenario` is
/// None (no tree, or a zero-mass tree), the fused value IS the realized
/// volatility — the simple path is the default and the detailed path is an
/// earned upgrade (analyst maturity ladder).
///
/// When both exist, the fusion is the root-sum-square: the two sources are
/// treated as independent risk channels (market microstructure noise vs
/// event-driven scenario uncertainty), so their variances add. `scenario_weight`
/// in [0,1] scales the scenario channel's contribution — 1.0 for a fully
/// validated tree, less for partial coverage.
#[must_use = "fused volatility should replace the single-source estimate"]
pub fn fuse_volatility(
    realized_volatility: f64,
    sigma_scenario: Option<f64>,
    scenario_weight: f64,
) -> f64 {
    match sigma_scenario {
        None => realized_volatility,
        Some(sigma) => {
            let weight = scenario_weight.clamp(0.0, 1.0);
            (realized_volatility.powi(2) + (weight * sigma).powi(2)).sqrt()
        }
    }
}

#[cfg(test)]
mod property_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    // ── Hit-rate intervals ─────────────────────────────────────────

    #[test]
    fn an_absent_sample_is_not_a_zero_rate() {
        assert_eq!(wilson_bounds(0, 0), None);
    }

    #[test]
    fn a_single_hit_is_not_a_hundred_percent_headline() {
        // 1 of 1: the Wilson interval is [0.21, 1.00] — quoting "100%"
        // from one trial is the Hodgson trap this function exists to end.
        let (low, high) = wilson_bounds(1, 1).expect("n=1 has bounds");
        assert!(close(low, 0.206549981));
        assert!(close(high, 1.0));
    }

    #[test]
    fn wilson_bounds_bracket_a_small_sample() {
        // 5 of 10: [0.237, 0.763] — the interval is what makes a small
        // bin quotable, not the 50% point estimate.
        let (low, high) = wilson_bounds(5, 10).expect("n=10 has bounds");
        assert!(close(low, 0.236593477));
        assert!(close(high, 0.763406523));
    }

    #[test]
    fn wilson_bounds_narrow_as_the_sample_grows() {
        let (small_low, small_high) = wilson_bounds(15, 30).expect("n=30 has bounds");
        let (large_low, large_high) = wilson_bounds(150, 300).expect("n=300 has bounds");
        assert!(large_high - large_low < small_high - small_low);
        assert!(large_low > small_low);
        assert!(large_high < small_high);
    }

    #[test]
    fn the_headline_gate_refuses_small_samples() {
        // The gate is the const itself: a headline percentage below this
        // count is unquotable without its interval.
        assert_eq!(MIN_N_FOR_HEADLINE, 30);
    }

    // ── Brier scoring ───────────────────────────────────────────────

    #[test]
    fn brier_perfect_and_worst() {
        assert_eq!(brier_score(1.0, true), 0.0);
        assert_eq!(brier_score(0.0, false), 0.0);
        assert_eq!(brier_score(0.0, true), 1.0);
        assert_eq!(brier_score(1.0, false), 1.0);
    }

    #[test]
    fn brier_is_quadratic_penalty() {
        // 0.8 predicted, occurred → (0.2)² = 0.04.
        assert!(close(brier_score(0.8, true), 0.04));
        // 0.5 is the no-skill anchor regardless of outcome.
        assert!(close(brier_score(0.5, true), 0.25));
        assert!(close(brier_score(0.5, false), 0.25));
    }

    // ── Bayesian update ─────────────────────────────────────────────

    #[test]
    fn bayesian_update_is_exact_bayes() {
        // prior 0.5, likelihood 0.8, base rate 0.4 → 0.8·0.5/0.4 = 1.0.
        assert!(close(bayesian_update(0.5, 0.8, 0.4).unwrap(), 1.0));
        // prior 0.3, likelihood 0.2, base rate 0.5 → 0.12.
        assert!(close(bayesian_update(0.3, 0.2, 0.5).unwrap(), 0.12));
        // prior 0.3, likelihood 0.8, base rate 0.5 → 0.48.
        assert!(close(bayesian_update(0.3, 0.8, 0.5).unwrap(), 0.48));
    }

    #[test]
    fn bayesian_update_accepts_both_rounded_evidence_bounds() {
        assert_eq!(bayesian_update(0.1, 0.2, 0.02), Some(1.0));
        assert!(close(bayesian_update(0.9, 0.1, 0.19).unwrap(), 0.09 / 0.19));
        assert!(close(bayesian_update(0.5, 1e-15, 1e-15).unwrap(), 0.5));
    }

    #[test]
    fn rare_evidence_and_channels_do_not_round_to_certainty_or_zero() {
        let smallest = f64::from_bits(1);
        assert_eq!(bayesian_update(0.75, smallest, smallest), Some(0.75));
        assert_eq!(bayesian_update(0.25, smallest, smallest), Some(0.25));
        assert_eq!(bayesian_update(0.75, 2.0 * smallest, smallest), None);
        assert_eq!(combine_independent_channels(&[1e-20]), 1e-20);
        assert_eq!(combine_independent_channels(&[1e-20, 1e-20]), 2e-20);
    }

    #[test]
    fn bayesian_update_keeps_certainty_and_impossibility() {
        // A prior of 0 stays 0 and a prior of 1 stays 1 under coherent
        // evidence; evidence the hypothesis rules out drives the posterior to 0.
        assert_eq!(bayesian_update(0.0, 0.8, 0.5), Some(0.0));
        assert_eq!(bayesian_update(1.0, 0.5, 0.5), Some(1.0));
        assert_eq!(bayesian_update(0.5, 0.0, 0.5), Some(0.0));
    }

    #[test]
    fn bayesian_update_refuses_inputs_no_probability_model_admits() {
        // P(E|H)·P(H) = 0.81 > P(E) = 0.5: the ratio would be 1.62.
        assert_eq!(bayesian_update(0.9, 0.9, 0.5), None);
        // The complementary evidence mass (0.81) exceeds P(not H) (0.1).
        assert_eq!(bayesian_update(0.9, 0.1, 0.9), None);
        assert_eq!(bayesian_update(1.0, 0.25, 0.5), None);
        // An absolute epsilon must not forgive a large relative error on rare evidence.
        assert_eq!(bayesian_update(0.5, 1e-15, 1e-16), None);
        assert_eq!(bayesian_update(0.7, 0.9, 0.0), None);
        assert_eq!(bayesian_update(0.7, 0.9, -0.5), None);
        assert_eq!(bayesian_update(1.2, 0.5, 0.5), None);
        assert_eq!(bayesian_update(f64::NAN, 0.5, 0.5), None);
    }

    // ── Fermi decomposition ─────────────────────────────────────────

    #[test]
    fn fermi_empty_set_is_refused() {
        assert!(matches!(
            calibrate_from_fermi(&[]),
            Err(ForecastError::NoFermiEvidence)
        ));
    }

    #[test]
    fn fermi_weights_by_confidence() {
        let questions = vec![
            FermiQuestion::new("a".into(), 0.9, 0.9),
            FermiQuestion::new("b".into(), 0.1, 0.1),
        ];
        // Weighted mean: (0.81 + 0.01) / 1.0 = 0.82 — dominated by the
        // high-confidence sub-question.
        let calibrated = calibrate_from_fermi(&questions).unwrap();
        assert!(close(calibrated, 0.82));
    }

    #[test]
    fn fermi_all_zero_confidence_is_refused() {
        let questions = vec![
            FermiQuestion::new("a".into(), 0.9, 0.0),
            FermiQuestion::new("b".into(), 0.1, 0.0),
        ];
        assert!(matches!(
            calibrate_from_fermi(&questions),
            Err(ForecastError::NoFermiEvidence)
        ));
    }

    #[test]
    fn fermi_rejects_out_of_range_inputs() {
        let bad_estimate = vec![FermiQuestion::new("x".into(), 1.5, 0.5)];
        assert!(matches!(
            calibrate_from_fermi(&bad_estimate),
            Err(ForecastError::InvalidProbability(..))
        ));
        let bad_confidence = vec![FermiQuestion::new("x".into(), 0.5, -0.1)];
        assert!(calibrate_from_fermi(&bad_confidence).is_err());
    }

    // ── Marginalization ─────────────────────────────────────────────

    #[test]
    fn marginalize_single_parent_matches_definition() {
        // Bitmap convention: bit j set = parent j TRUE. With one parent at
        // p=0.4: assignment 0 (false) has weight 0.6 and reads conditionals[0];
        // assignment 1 (true) has weight 0.4 and reads conditionals[1].
        let marginal = marginalize(&[0.4], &[0.9, 0.1]);
        assert!(close(marginal, 0.9 * 0.6 + 0.1 * 0.4));
    }

    #[test]
    fn marginalize_two_parents_enumerates_full_joint() {
        // AND-gate: conditional is 1 only when both parents true (bitmap 11 = 3).
        let p = marginalize(&[0.5, 0.5], &[0.0, 0.0, 0.0, 1.0]);
        assert!(close(p, 0.25));

        // OR-gate: 1 unless both parents false (bitmap 00).
        let q = marginalize(&[0.5, 0.5], &[0.0, 1.0, 1.0, 1.0]);
        assert!(close(q, 0.75));
    }

    #[test]
    fn marginalize_short_table_contributes_zero_for_missing_entries() {
        // Only bitmap-1 entry present: the bitmap-0 contribution is dropped.
        let with_both = marginalize(&[0.4], &[0.1, 0.9]);
        let first_only = marginalize(&[0.4], &[0.1]);
        // With parent at 0.4: full = 0.1·0.6 + 0.9·0.4; truncated drops the
        // true-parent branch.
        assert!(first_only < with_both);
        assert!(close(first_only, 0.1 * 0.6));
    }

    // ── Certainty tiers ─────────────────────────────────────────────

    #[test]
    fn certainty_tier_boundaries() {
        assert_eq!(certainty_tier(0.67), "proximate");
        assert_eq!(certainty_tier(0.66), "probable");
        assert_eq!(certainty_tier(0.33), "probable");
        assert_eq!(certainty_tier(0.32), "possible");
    }

    // ── Scenario risk measure ─────────────────────────────

    #[test]
    fn scenario_risk_measure_weighted_mean_and_sigma() {
        // Two equally-weighted branches: +100% and 0% → mean 0.5, σ = 0.5.
        let branches = [
            BranchOutcome {
                probability: 0.5,
                branch_return: 1.0,
            },
            BranchOutcome {
                probability: 0.5,
                branch_return: 0.0,
            },
        ];
        let rm = scenario_risk_measure(&branches).expect("positive mass");
        assert!(close(rm.expected_return, 0.5));
        assert!(close(rm.sigma_scenario, 0.5));
        assert_eq!(rm.branch_count, 2);
        assert!(close(rm.probability_mass, 1.0));
    }

    #[test]
    fn scenario_risk_measure_incomplete_tree_reports_mass() {
        // Branches need not sum to 1 — the mass is reported, not renormalized
        // silently.
        let branches = [BranchOutcome {
            probability: 0.25,
            branch_return: 0.2,
        }];
        let rm = scenario_risk_measure(&branches).expect("positive mass");
        assert!(close(rm.probability_mass, 0.25));
        assert!(close(rm.expected_return, 0.2));
        assert!(close(rm.sigma_scenario, 0.0));
    }

    #[test]
    fn scenario_risk_measure_none_on_zero_mass() {
        assert!(scenario_risk_measure(&[]).is_none());
        assert!(
            scenario_risk_measure(&[BranchOutcome {
                probability: 0.0,
                branch_return: 1.0,
            }])
            .is_none()
        );
    }

    // ── Volatility fusion ──────────────────────────────────────

    #[test]
    fn fuse_volatility_degrades_to_realized_without_scenario() {
        assert!(close(fuse_volatility(0.3, None, 1.0), 0.3));
    }

    #[test]
    fn fuse_volatility_root_sum_square() {
        // 0.3² + (0.5·0.4)² = 0.09 + 0.04 → √0.13.
        assert!(close(fuse_volatility(0.3, Some(0.4), 0.5), 0.13_f64.sqrt()));
    }

    #[test]
    fn fuse_volatility_clamps_scenario_weight() {
        // A weight beyond [0,1] clamps to 1, not extrapolates.
        assert!(close(
            fuse_volatility(0.3, Some(0.4), 2.0),
            (0.09f64 + 0.16).sqrt()
        ));
    }
}
