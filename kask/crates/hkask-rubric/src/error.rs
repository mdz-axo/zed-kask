//! Unified rubric-runtime error surface.

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum RubricError {
    #[error("invalid {field}: {reason}")]
    InvalidField { field: &'static str, reason: String },

    #[error("rubric execution-stage violation: {0}")]
    ExecutionStage(String),

    #[error("rubric decision mismatch: {0}")]
    DecisionMismatch(String),

    #[error("rubric rationale invalid: {0}")]
    Rationale(String),
}

impl RubricError {
    pub(crate) fn field(field: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidField {
            field,
            reason: reason.into(),
        }
    }
}
