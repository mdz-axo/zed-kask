//! Unified WoN error surface.

use hkask_git_nostr::GitNostrError;
use hkask_nostr_core::EventError;
use hkask_rubric::RubricError;
use thiserror::Error;

use crate::ports::ArtifactError;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WonError {
    #[error("invalid {field}: {reason}")]
    InvalidField { field: &'static str, reason: String },

    #[error("wrong WoN event kind: expected {expected}, got {actual}")]
    WrongKind { expected: u16, actual: u16 },

    #[error("missing required WoN tag: {0}")]
    MissingTag(&'static str),

    #[error("WoN content is {actual} bytes; maximum is {max}")]
    ContentTooLarge { actual: usize, max: usize },

    #[error("WoN event content is not valid JSON for its kind")]
    InvalidJson,

    #[error("WoN reference mismatch: {0}")]
    ReferenceMismatch(String),

    #[error("WoN rubric mismatch: {0}")]
    RubricMismatch(String),

    #[error("WoN execution-stage violation: {0}")]
    ExecutionStage(String),

    #[error("WoN decision mismatch: {0}")]
    DecisionMismatch(String),

    #[error("WoN rationale invalid: {0}")]
    Rationale(String),

    #[error("WoN event verification failed: {0}")]
    Event(#[from] EventError),

    #[error("artifact: {0}")]
    Artifact(#[from] ArtifactError),

    #[error("hash mismatch for {uri}: expected {expected}, got {actual}")]
    HashMismatch {
        uri: String,
        expected: String,
        actual: String,
    },

    #[error("settlement: {0}")]
    Settlement(String),

    #[error("git-nostr: {0}")]
    GitNostr(#[from] GitNostrError),

    #[error("bitcoin: {0}")]
    Bitcoin(String),
}

impl From<RubricError> for WonError {
    fn from(error: RubricError) -> Self {
        match error {
            RubricError::InvalidField { field, reason } => Self::InvalidField { field, reason },
            RubricError::ExecutionStage(message) => Self::ExecutionStage(message),
            RubricError::DecisionMismatch(message) => Self::DecisionMismatch(message),
            RubricError::Rationale(message) => Self::Rationale(message),
        }
    }
}

impl WonError {
    pub(crate) fn field(field: &'static str, reason: impl Into<String>) -> Self {
        Self::InvalidField {
            field,
            reason: reason.into(),
        }
    }

    pub(crate) fn settlement(reason: impl Into<String>) -> Self {
        Self::Settlement(reason.into())
    }
}
