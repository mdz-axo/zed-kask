//! Stage-aware execution worksheets.
//!
//! The worksheet is the human-facing projection of a `RubricAssessment`. It
//! never changes the underlying findings or decision; it decides what the
//! runner is shown and what they are asked to supply at each execution stage.

use crate::types::*;

impl Worksheet {
    /// Project a validated assessment into the worksheet for its stage.
    ///
    /// - Automated: show deterministic and advisory-AI findings; named-human
    ///   criteria are deferred, never pre-filled.
    /// - Human-mediated: show agent-proposed findings for human confirmation.
    /// - Human-managed: hide every agent verdict; the human records findings.
    pub fn from_assessment(assessment: &RubricAssessment) -> Self {
        let mut rows = Vec::with_capacity(assessment.criteria.len());
        for criterion in &assessment.criteria {
            let assignment = assessment
                .execution
                .assignments
                .iter()
                .find(|assignment| assignment.criterion_id == criterion.id)
                .cloned();
            let finding = assessment
                .findings
                .iter()
                .find(|finding| finding.criterion_id == criterion.id)
                .cloned();
            let (finding, prompt) = match assessment.execution.stage {
                ExecutionStage::AutomatedAgenticVerification => {
                    if criterion.authority == Authority::NamedHuman {
                        (
                            None,
                            "Deferred to a named human; do not infer a verdict.".to_string(),
                        )
                    } else {
                        (
                            finding,
                            "Review the automated finding and its evidence.".to_string(),
                        )
                    }
                }
                ExecutionStage::HumanMediated => (
                    finding,
                    "Confirm, edit, or reject the proposed finding; record the human confirmation and, if changed, a 1-line judgment delta (assistance kind + why)."
                        .to_string(),
                ),
                ExecutionStage::HumanManaged => (
                    None,
                    "Record the human finding, evidence, and rationale.".to_string(),
                ),
            };
            rows.push(WorksheetRow {
                criterion: criterion.clone(),
                assignment,
                finding,
                prompt,
            });
        }
        let instructions = match assessment.execution.stage {
            ExecutionStage::AutomatedAgenticVerification => {
                "Automated checks and advisory findings are shown. Named-human criteria are deferred; the run cannot close without human review."
            }
            ExecutionStage::HumanMediated => {
                "The agent prepared evidence and proposed findings. Confirm, edit, or reject each one; the human reviewer signs the assessment."
            }
            ExecutionStage::HumanManaged => {
                "The human runs the rubric. The agent is a scribe and structural checker; no agent verdict is shown."
            }
        }
        .to_string();
        Self {
            stage: assessment.execution.stage,
            reviewer: assessment.execution.reviewer.clone(),
            instructions,
            rows,
        }
    }
}
