//! One consistent read model for an experiment and its registry records.
//!
//! `ExperimentReadModel` is the read seam shared by `lineage_read` and
//! reliability: the store loads it once, and each surface projects the same
//! records. The module is private so the read model does not become a second
//! public registry API; `ExperimentationStore::read_model` exposes the seam.

use serde::Serialize;

use crate::reliability::{
    ReliabilityAssessment, ReliabilityFeatures, ReliabilitySettings, RuleBasedReliabilityModel,
};
use crate::review::ReviewSnapshot;
use crate::types::{
    ExperimentRecord, ExperimentationError, FinalEvaluationRecord, FitnessRecord, SealRecord,
    SelectionRecord, VariantRecord,
};

/// The run-budget totals derived from the records in one read model.
///
/// `recorded_runs` is the enforcement total: fitness + final evaluations +
/// dispatch receipts, matching the ceiling refusal. The two components are
/// exposed so the review surface can show both counters rather than hiding
/// dispatch consumption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BudgetTotals {
    pub max_runs: u64,
    pub recorded_runs: u64,
    pub fitness_final_runs: u64,
    pub dispatch_runs: u64,
    pub remaining_runs: u64,
}

impl BudgetTotals {
    pub(crate) fn from_records(
        max_runs: u64,
        fitness: &[FitnessRecord],
        final_evaluations: &[FinalEvaluationRecord],
        dispatch_runs: u64,
    ) -> Result<Self, ExperimentationError> {
        let fitness_final_runs = fitness
            .iter()
            .map(|record| record.run_count)
            .chain(final_evaluations.iter().map(|record| record.run_count))
            .try_fold(0u64, |total, count| {
                total.checked_add(count).ok_or_else(|| {
                    ExperimentationError::Serialization(
                        "recorded run total exceeds the u64 range".to_string(),
                    )
                })
            })?;
        let recorded_runs = fitness_final_runs
            .checked_add(dispatch_runs)
            .ok_or_else(|| {
                ExperimentationError::Serialization(
                    "recorded run total exceeds the u64 range".to_string(),
                )
            })?;
        Ok(Self {
            max_runs,
            recorded_runs,
            fitness_final_runs,
            dispatch_runs,
            remaining_runs: max_runs.saturating_sub(recorded_runs),
        })
    }
}

/// Reliability's bounded view of prior outcomes in the same layer.
///
/// Construction examines at most the newest 200 experiments and excludes the
/// experiment being assessed. The counts are readback evidence only; they do
/// not resolve or modify any prior experiment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PriorOutcomeView {
    pub prior_experiments: u64,
    pub prior_no_headroom: u64,
    pub prior_measurement_voids: u64,
}

impl PriorOutcomeView {
    pub(crate) const POPULATION_BOUND: u64 = 200;

    pub(crate) const fn empty() -> Self {
        Self {
            prior_experiments: 0,
            prior_no_headroom: 0,
            prior_measurement_voids: 0,
        }
    }
}

/// The experiment, its seal and records, derived budget totals, and the
/// bounded prior-outcome view reliability needs.
#[derive(Debug, Clone, Serialize)]
pub struct ExperimentReadModel {
    pub experiment: ExperimentRecord,
    pub seal: Option<SealRecord>,
    pub variants: Vec<VariantRecord>,
    pub fitness: Vec<FitnessRecord>,
    pub final_evaluations: Vec<FinalEvaluationRecord>,
    pub selections: Vec<SelectionRecord>,
    pub budget: BudgetTotals,
    pub prior_outcomes: PriorOutcomeView,
}

impl ExperimentReadModel {
    pub(crate) fn from_parts(
        experiment: ExperimentRecord,
        seal: Option<SealRecord>,
        variants: Vec<VariantRecord>,
        fitness: Vec<FitnessRecord>,
        final_evaluations: Vec<FinalEvaluationRecord>,
        dispatch_runs: u64,
        selections: Vec<SelectionRecord>,
        prior_outcomes: PriorOutcomeView,
    ) -> Result<Self, ExperimentationError> {
        let budget = BudgetTotals::from_records(
            experiment.max_runs,
            &fitness,
            &final_evaluations,
            dispatch_runs,
        )?;
        Ok(Self {
            experiment,
            seal,
            variants,
            fitness,
            final_evaluations,
            selections,
            budget,
            prior_outcomes,
        })
    }

    /// The typed reliability inputs projected from this read model.
    #[must_use]
    pub(crate) fn reliability_features(&self) -> ReliabilityFeatures {
        ReliabilityFeatures {
            baseline_pass_rate: self
                .seal
                .as_ref()
                .and_then(|record| record.baseline_pass_rate),
            eval_set_size: self.experiment.eval_set_size,
            rubric_count: self.experiment.rubrics.len(),
            has_disqualifier: self
                .experiment
                .rubrics
                .iter()
                .any(|rubric| rubric.kind == crate::types::RUBRIC_KIND_DISQUALIFIER),
            max_runs: self.experiment.max_runs,
            registered_variants: self.variants.len() as u64,
            layer: self.experiment.layer.clone(),
            prior_experiments: self.prior_outcomes.prior_experiments,
            prior_no_headroom: self.prior_outcomes.prior_no_headroom,
            prior_measurement_voids: self.prior_outcomes.prior_measurement_voids,
        }
    }

    /// Project reliability from this same read model; no second record load.
    #[must_use]
    pub fn reliability(&self, settings: ReliabilitySettings) -> ReliabilityAssessment {
        RuleBasedReliabilityModel::new(settings).assess(&self.reliability_features())
    }

    /// Project the deterministic review snapshot from this same read model.
    #[must_use]
    pub fn review(&self) -> ReviewSnapshot {
        ReviewSnapshot::from_read_model(self)
    }
}
