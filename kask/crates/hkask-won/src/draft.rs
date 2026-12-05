//! Execution shell for assembling a condition-of-work assessment.
//!
//! `AssessmentDraft` is the bridge from a rubric run to a protocol record. It
//! binds the frozen offer, the submission, the execution plan, the findings,
//! and the rationale; computes the non-compensatory decision; and validates
//! the complete chain before returning a signable assessment.

use crate::error::WonError;
use crate::types::*;
use crate::validate::validate_chain;

/// A mutable-in-progress assessment. Findings and rationale are supplied by
/// the runner; the decision is computed, never supplied.
#[derive(Debug, Clone)]
pub struct AssessmentDraft {
    assessment_id: String,
    offer: WorkOffer,
    offer_event_id: String,
    submission: WorkSubmission,
    submission_event_id: String,
    assessor: Participant,
    execution: ExecutionPlan,
    findings: Vec<Finding>,
    rationale: DecisionRationale,
    limitations: Vec<String>,
    created_at: u64,
}

impl AssessmentDraft {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        assessment_id: impl Into<String>,
        offer: WorkOffer,
        offer_event_id: impl Into<String>,
        submission: WorkSubmission,
        submission_event_id: impl Into<String>,
        assessor: Participant,
        execution: ExecutionPlan,
        rationale: DecisionRationale,
        limitations: Vec<String>,
        created_at: u64,
    ) -> Self {
        Self {
            assessment_id: assessment_id.into(),
            offer,
            offer_event_id: offer_event_id.into(),
            submission,
            submission_event_id: submission_event_id.into(),
            assessor,
            execution,
            findings: Vec::new(),
            rationale,
            limitations,
            created_at,
        }
    }

    pub fn with_finding(mut self, finding: Finding) -> Self {
        self.findings.push(finding);
        self
    }

    pub fn with_findings(mut self, findings: Vec<Finding>) -> Self {
        self.findings = findings;
        self
    }

    /// Compute the decision and produce a validated assessment.
    pub fn finalize(
        self,
        hypothesis: impl Into<String>,
    ) -> Result<ConditionOfWorkAssessment, WonError> {
        let decision = hkask_rubric::compute_decision(
            &self.offer.conditions.criteria,
            &self.findings,
            self.offer.conditions.threshold,
        );
        let assessment = ConditionOfWorkAssessment {
            assessment_id: self.assessment_id,
            hypothesis: hypothesis.into(),
            offer_ref: EventRef {
                event_id: self.offer_event_id.clone(),
                coordinate: self.submission.offer_ref.coordinate.clone(),
                relay_hint: self.submission.offer_ref.relay_hint.clone(),
            },
            submission_ref: EventRef {
                event_id: self.submission_event_id.clone(),
                coordinate: None,
                relay_hint: None,
            },
            submitter: self.submission.submitter.clone(),
            subject_digest: self.submission.subject_digest(),
            rubric: self.offer.rubric.clone(),
            criteria: self.offer.conditions.criteria.clone(),
            execution: self.execution,
            findings: self.findings,
            decision,
            rationale: self.rationale,
            assessor: self.assessor,
            limitations: self.limitations,
            created_at: self.created_at,
        };
        validate_chain(
            &self.offer,
            &self.offer_event_id,
            &self.submission,
            &self.submission_event_id,
            &assessment,
        )?;
        Ok(assessment)
    }
}
