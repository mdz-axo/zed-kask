#![forbid(unsafe_code)]
//! ResearchRubrics benchmark adapter.
//!
//! ResearchRubrics scores a response as
//!
//! `S_k = Σ(w_i · m_i) / Σ(w_i > 0)`
//!
//! where `m_i` is 1 when criterion `i` is satisfied and 0 otherwise. Weights
//! are signed: negative criteria penalize failure modes. That score is not
//! the `hkask-rubric` non-compensatory decision, so this crate keeps the exact
//! benchmark score separate from the runtime's governance semantics.
//!
//! The optional [`ResearchRubricsRow::to_quality_criteria`] projection maps
//! the positive-weight criteria to advisory `PinnedAiJudge` quality criteria
//! for human-mediated review. Negative-weight criteria are failure modes: a
//! positive quality weight would reward satisfying them, so they stay only in
//! the exact signed score. The projection is a review aid, never the
//! benchmark score.

use std::collections::BTreeSet;

use hkask_rubric::{Authority, Criterion, CriterionClass, QualityTier, Scale};
use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ResearchCriterion {
    pub criterion: String,
    pub weight: f64,
    pub axis: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ResearchRubricsRow {
    pub prompt: String,
    pub sample_id: String,
    pub domain: String,
    pub conceptual_breadth: String,
    pub logical_nesting: String,
    pub exploration: String,
    pub rubrics: Vec<ResearchCriterion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BenchmarkScore {
    /// Signed weighted score normalized by the sum of positive weights.
    pub weighted_score: f64,
    /// Sum of positive weights (the denominator).
    pub positive_weight: f64,
    /// Signed weight earned by the satisfied criteria.
    pub earned_weight: f64,
    pub satisfied_count: usize,
    pub criterion_count: usize,
}

#[derive(Debug, Error)]
pub enum ResearchRubricsError {
    #[error("line {line}: {source}")]
    JsonLine {
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("criterion index {index} is out of range for {count} criteria")]
    CriterionIndex { index: usize, count: usize },
    #[error("rubric has no positive weight; the ResearchRubrics score is undefined")]
    NoPositiveWeight,
    #[error("criterion weight must be finite: {0}")]
    NonFiniteWeight(f64),
}

impl ResearchRubricsRow {
    /// Stable criterion id for a row-local index.
    #[must_use]
    pub fn criterion_id(&self, index: usize) -> String {
        format!("{}:{index}", self.sample_id)
    }

    /// Score a response from the set of satisfied criterion indices.
    ///
    /// The denominator is the sum of positive weights, matching the paper's
    /// formula. Negative weights reduce the numerator when their criterion is
    /// satisfied. An empty positive denominator is an error, never a silent
    /// zero.
    pub fn score(
        &self,
        satisfied: &BTreeSet<usize>,
    ) -> Result<BenchmarkScore, ResearchRubricsError> {
        for &index in satisfied {
            if index >= self.rubrics.len() {
                return Err(ResearchRubricsError::CriterionIndex {
                    index,
                    count: self.rubrics.len(),
                });
            }
        }
        let mut positive_weight = 0.0;
        let mut earned_weight = 0.0;
        for (index, criterion) in self.rubrics.iter().enumerate() {
            if !criterion.weight.is_finite() {
                return Err(ResearchRubricsError::NonFiniteWeight(criterion.weight));
            }
            if criterion.weight > 0.0 {
                positive_weight += criterion.weight;
            }
            if satisfied.contains(&index) {
                earned_weight += criterion.weight;
            }
        }
        if positive_weight <= 0.0 {
            return Err(ResearchRubricsError::NoPositiveWeight);
        }
        Ok(BenchmarkScore {
            weighted_score: earned_weight / positive_weight,
            positive_weight,
            earned_weight,
            satisfied_count: satisfied.len(),
            criterion_count: self.rubrics.len(),
        })
    }

    /// Project the row's positive-weight criteria into advisory quality criteria
    /// for human-mediated review. This is not the benchmark score.
    ///
    /// Negative-weight criteria are failure modes ("the response contains
    /// contradictions"). `hkask-rubric` quality weights are positive and reward
    /// a `Pass`, so projecting a failure mode as a quality criterion would
    /// invert its meaning. They are therefore excluded here and remain only in
    /// the exact signed score from [`Self::score`].
    #[must_use]
    pub fn to_quality_criteria(&self) -> Vec<Criterion> {
        self.rubrics
            .iter()
            .enumerate()
            .filter(|(_, criterion)| criterion.weight > 0.0)
            .map(|(index, criterion)| {
                let weight = criterion.weight.round().max(1.0) as u32;
                Criterion {
                    id: self.criterion_id(index),
                    class: CriterionClass::Quality,
                    statement: criterion.criterion.clone(),
                    authority: Authority::PinnedAiJudge,
                    weight,
                    // `hkask-rubric` requires AI-judged quality criteria to be
                    // optional and advisory; mandatory authority belongs to
                    // deterministic gates or named humans.
                    tier: Some(QualityTier::Optional),
                    scale: Scale::Binary,
                    evidence_rule: criterion.axis.clone(),
                }
            })
            .collect()
    }
}

/// Parse a ResearchRubrics JSONL document, preserving line numbers in errors.
pub fn parse_jsonl(input: &str) -> Result<Vec<ResearchRubricsRow>, ResearchRubricsError> {
    input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str(line).map_err(|source| ResearchRubricsError::JsonLine {
                line: index + 1,
                source,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> ResearchRubricsRow {
        ResearchRubricsRow {
            prompt: "test prompt".into(),
            sample_id: "sample-1".into(),
            domain: "Test".into(),
            conceptual_breadth: "Simple".into(),
            logical_nesting: "Intermediate".into(),
            exploration: "Medium".into(),
            rubrics: vec![
                ResearchCriterion {
                    criterion: "positive mandatory".into(),
                    weight: 5.0,
                    axis: "Explicit Criteria".into(),
                },
                ResearchCriterion {
                    criterion: "negative optional".into(),
                    weight: -2.0,
                    axis: "Implicit Criteria".into(),
                },
                ResearchCriterion {
                    criterion: "positive optional".into(),
                    weight: 3.0,
                    axis: "Synthesis of Information".into(),
                },
            ],
        }
    }

    #[test]
    fn score_matches_the_signed_weight_formula() {
        let row = row();
        let all = BTreeSet::from([0, 1, 2]);
        let score = row.score(&all).expect("score");
        assert_eq!(score.positive_weight, 8.0);
        assert_eq!(score.earned_weight, 6.0);
        assert!((score.weighted_score - 0.75).abs() < 1e-12);

        let only_penalty = row.score(&BTreeSet::from([1])).expect("score");
        assert_eq!(only_penalty.earned_weight, -2.0);
        assert!((only_penalty.weighted_score + 0.25).abs() < 1e-12);
    }

    #[test]
    fn score_rejects_out_of_range_indices_and_zero_denominator() {
        let row = row();
        assert!(matches!(
            row.score(&BTreeSet::from([99])),
            Err(ResearchRubricsError::CriterionIndex {
                index: 99,
                count: 3
            })
        ));

        let mut no_positive = row;
        for criterion in &mut no_positive.rubrics {
            criterion.weight = -criterion.weight.abs();
        }
        assert!(matches!(
            no_positive.score(&BTreeSet::new()),
            Err(ResearchRubricsError::NoPositiveWeight)
        ));
    }

    #[test]
    fn quality_projection_is_valid_and_keeps_signed_score_separate() {
        let row = row();
        let criteria = row.to_quality_criteria();
        hkask_rubric::validate_criteria(&criteria).expect("valid advisory criteria");
        // The negative-weight failure mode is excluded, not sign-flipped into
        // a reward; the exact signed score still carries it.
        assert_eq!(criteria.len(), 2);
        assert_eq!(criteria[0].id, "sample-1:0");
        assert_eq!(criteria[0].weight, 5);
        assert_eq!(criteria[1].id, "sample-1:2");
        assert_eq!(criteria[1].weight, 3);
        assert!(
            criteria
                .iter()
                .all(|criterion| criterion.tier == Some(QualityTier::Optional))
        );
        assert!(
            criteria
                .iter()
                .all(|criterion| criterion.authority == Authority::PinnedAiJudge)
        );
        let all = BTreeSet::from([0, 1, 2]);
        assert!((row.score(&all).expect("score").weighted_score - 0.75).abs() < 1e-12);
    }

    #[test]
    fn parses_jsonl_with_line_numbered_errors() {
        let input = r#"{"prompt":"p","sample_id":"s","domain":"d","conceptual_breadth":"Simple","logical_nesting":"Intermediate","exploration":"Medium","rubrics":[]}

not json
"#;
        let error = parse_jsonl(input).expect_err("bad second line");
        assert!(matches!(
            error,
            ResearchRubricsError::JsonLine { line: 3, .. }
        ));
    }
}
