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
//!
//! ## Reference models
//!
//! - **Analytic rubric criteria & non-compensatory standards:** Brookhart
//!   (2018), *Appropriate Criteria: Key to Effective Rubrics*, *Frontiers in
//!   Education* (`doi:10.3389/feduc.2018.00022`), and Dawson (2015),
//!   *Assessment Rubrics: Towards Clearer and More Replicable Design, Research
//!   and Practice*, *Assessment & Evaluation in Higher Education*
//!   (`doi:10.1080/02602938.2015.1111294`).
//! - **Graduated execution & evidence-linked rationale (`Worksheet`):**
//!   project-local contract shared across `elicit-rubric`, WoN, goals, and
//!   experimentation (`kask/docs/architecture/core/co-research-environment.md`).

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
