//! Deterministic, read-only review projection over an experiment read model.
//!
//! The snapshot summarizes contract state, run budget, per-variant stage
//! coverage, caller-asserted evidence, and the recorded resolution. It never
//! ranks a winner or recommends adoption.

use serde::Serialize;

use crate::read_model::ExperimentReadModel;
use crate::types::{
    ExperimentStatus, MeasurementStage, ResolutionToken, ScientificHeadroom, ScientificOutcome,
    SelectionRecord,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StageCounts {
    pub baseline: u64,
    pub admission: u64,
    pub confirmation: u64,
    pub held_out: u64,
}

impl StageCounts {
    const fn empty() -> Self {
        Self {
            baseline: 0,
            admission: 0,
            confirmation: 0,
            held_out: 0,
        }
    }

    fn record(&mut self, stage: MeasurementStage) {
        match stage {
            MeasurementStage::Baseline => self.baseline += 1,
            MeasurementStage::Admission => self.admission += 1,
            MeasurementStage::Confirmation => self.confirmation += 1,
            MeasurementStage::HeldOut => self.held_out += 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContractReview {
    pub sealed: bool,
    pub seal_id: Option<String>,
    pub fingerprint: Option<String>,
    pub baseline_variant_id: Option<String>,
    pub baseline_pass_rate: Option<f64>,
    pub scientific_headroom: Option<ScientificHeadroom>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BudgetReview {
    pub max_runs: u64,
    /// Enforcement total: fitness + final evaluations + dispatch receipts.
    pub recorded_runs: u64,
    /// The fitness/final-evaluation component (the historical review value).
    pub fitness_final_runs: u64,
    /// The dispatch-receipt component enforcement also counts.
    pub dispatch_runs: u64,
    pub remaining_runs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VariantReview {
    pub variant_id: String,
    pub role: String,
    pub parent_variant_id: Option<String>,
    pub stage_counts: StageCounts,
    pub latest_scores: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EvidenceReview {
    /// Caller-asserted evaluator report references. The registry stores but
    /// does not authenticate them.
    pub evaluator_report_refs: Vec<String>,
    /// Caller-declared, unverified statements kept separate from reports.
    pub declared_assumptions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolutionReview {
    pub selection_id: String,
    pub verdict: ResolutionToken,
    pub selected_variant_id: Option<String>,
    pub scientific_outcome: Option<ScientificOutcome>,
    pub algedonic_reference: Option<String>,
    pub reject_reasons: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReviewSnapshot {
    pub experiment_id: String,
    pub status: ExperimentStatus,
    pub contract: ContractReview,
    pub budget: BudgetReview,
    pub variants: Vec<VariantReview>,
    pub evidence: EvidenceReview,
    pub resolution: Option<ResolutionReview>,
}

impl ReviewSnapshot {
    pub(crate) fn from_read_model(model: &ExperimentReadModel) -> Self {
        let contract = match model.seal.as_ref() {
            Some(seal) => ContractReview {
                sealed: true,
                seal_id: Some(seal.id.clone()),
                fingerprint: Some(seal.fingerprint.clone()),
                baseline_variant_id: Some(seal.baseline_variant_id.clone()),
                baseline_pass_rate: seal.baseline_pass_rate,
                scientific_headroom: seal.scientific_headroom.clone(),
            },
            None => ContractReview {
                sealed: false,
                seal_id: None,
                fingerprint: None,
                baseline_variant_id: None,
                baseline_pass_rate: None,
                scientific_headroom: None,
            },
        };
        let budget = BudgetReview {
            max_runs: model.budget.max_runs,
            recorded_runs: model.budget.recorded_runs,
            fitness_final_runs: model.budget.fitness_final_runs,
            dispatch_runs: model.budget.dispatch_runs,
            remaining_runs: model.budget.remaining_runs,
        };
        let variants = model
            .variants
            .iter()
            .map(|variant| {
                let mut stage_counts = StageCounts::empty();
                for record in model
                    .fitness
                    .iter()
                    .filter(|record| record.variant_id == variant.id)
                {
                    stage_counts.record(record.stage);
                }
                for record in model
                    .final_evaluations
                    .iter()
                    .filter(|record| record.variant_id == variant.id)
                {
                    stage_counts.record(record.stage);
                }
                VariantReview {
                    variant_id: variant.id.clone(),
                    role: variant.role.clone(),
                    parent_variant_id: variant.parent_variant_id.clone(),
                    stage_counts,
                    latest_scores: latest_scores(model, &variant.id),
                }
            })
            .collect();
        let mut evaluator_report_refs: Vec<String> = model
            .fitness
            .iter()
            .flat_map(|record| record.runs.iter().cloned())
            .chain(
                model
                    .final_evaluations
                    .iter()
                    .flat_map(|record| record.runs.iter().cloned()),
            )
            .collect();
        evaluator_report_refs.sort();
        let mut declared_assumptions: Vec<String> = model
            .fitness
            .iter()
            .flat_map(|record| record.declared_assumptions.iter().cloned())
            .collect();
        declared_assumptions.sort();
        let resolution = model.selections.first().map(ResolutionReview::from);
        Self {
            experiment_id: model.experiment.id.clone(),
            status: model.experiment.status,
            contract,
            budget,
            variants,
            evidence: EvidenceReview {
                evaluator_report_refs,
                declared_assumptions,
            },
            resolution,
        }
    }
}

impl ResolutionReview {
    fn from(selection: &SelectionRecord) -> Self {
        Self {
            selection_id: selection.id.clone(),
            verdict: selection.verdict,
            selected_variant_id: selection.selected_variant_id.clone(),
            scientific_outcome: selection.scientific_outcome,
            algedonic_reference: selection.algedonic_reference.clone(),
            reject_reasons: selection.reject_reasons.clone(),
            created_at: selection.created_at.clone(),
        }
    }
}

fn latest_scores(model: &ExperimentReadModel, variant_id: &str) -> Option<serde_json::Value> {
    let mut latest: Option<(&str, &str, &serde_json::Value)> = None;
    for record in model
        .fitness
        .iter()
        .filter(|record| record.variant_id == variant_id)
    {
        let candidate = (
            record.created_at.as_str(),
            record.id.as_str(),
            &record.scores,
        );
        if latest.is_none_or(|current| (current.0, current.1) < (candidate.0, candidate.1)) {
            latest = Some(candidate);
        }
    }
    for record in model
        .final_evaluations
        .iter()
        .filter(|record| record.variant_id == variant_id)
    {
        let candidate = (
            record.created_at.as_str(),
            record.id.as_str(),
            &record.scores,
        );
        if latest.is_none_or(|current| (current.0, current.1) < (candidate.0, candidate.1)) {
            latest = Some(candidate);
        }
    }
    latest.map(|(_, _, scores)| scores.clone())
}
