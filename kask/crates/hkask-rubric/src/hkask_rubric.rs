#![forbid(unsafe_code)]
//! Pure rubric assessment runtime.
//!
//! This crate is the runtime home of the `elicit-rubric` data contracts:
//! criterion authority, findings coverage, graduated execution, the
//! non-compensatory decision, and the evidence-linked rationale. It is
//! deliberately pure: no keys, network, storage, UI, or protocol envelope.
//!
//! `elicit-rubric` remains the human authoring and elicitation surface. WoN,
//! goals, and experiments adapt their protocol-specific records to
//! [`RubricAssessment`] and call [`validate_assessment`]; they do not
//! reimplement the decision or rationale semantics.

mod error;
mod types;
mod validate;
mod worksheet;

pub use error::RubricError;
pub use types::*;
pub use validate::{
    compute_decision, validate_assessment, validate_criteria, validate_execution,
    validate_findings, validate_rationale,
};
