#![forbid(unsafe_code)]
//! WoN — Work on Nostr.
//!
//! A pure protocol codec for three signed records:
//!
//! 1. an **offer of work** carrying the task and frozen conditions of
//!    satisfaction;
//! 2. a **submission of work** by a Nostr-addressable human or machine
//!    participant; and
//! 3. a **condition-of-work assessment** that tests the hypothesis that the
//!    submission met those conditions under a human-designed rubric.
//!
//! WoN is deliberately not ACN. It has no escrow, settlement, automated
//! closure, or reputation market. Its subject is the integrity and dignity of
//! work: the assessment is evidence for a human decision, never a replacement
//! for one. A Nostr key proves control of that key; participant kind and any
//! controller relationship are claims, not facts established by the protocol.
//!
//! The crate holds no secret keys and performs no network I/O. It follows the
//! `hkask-git-nostr` / `hkask-kanban-nostr` pattern: validate and encode
//! unsigned events here; sign in the editor; transport through adapters.
//!
//! Rubric criteria, findings, execution, decision, and rationale semantics live
//! in `hkask-rubric`; this crate re-exports those runtime types so existing
//! `hkask_won::*` callers keep one vocabulary. `AssessmentDraft` is the
//! execution shell: it computes the decision and validates the full chain
//! before producing a signable assessment.
//!
//! ## Graduated execution
//!
//! The same frozen rubric can be run at three stages:
//!
//! - `AutomatedAgenticVerification`: deterministic checks and advisory AI
//!   findings run automatically; named-human criteria remain deferred.
//! - `HumanMediated`: an agent prepares evidence and proposed findings; a
//!   human confirms or corrects them.
//! - `HumanManaged`: a human runs the rubric and records every finding; the
//!   agent is a scribe and structural checker.
//!
//! Stage changes who produces and confirms findings. It never changes a
//! criterion's required authority, and every stage ends with
//! `human_closure_required`.

mod codec;
mod draft;
mod error;
mod types;
mod validate;

pub use draft::AssessmentDraft;
pub use error::WonError;
pub use types::*;

use hkask_nostr_core::Event;

/// Encode a validated offer of work as an unsigned WoN event.
pub fn encode_offer(offer: &WorkOffer) -> Result<UnsignedWonEvent, WonError> {
    codec::encode_offer(offer)
}

/// Encode a validated submission of work as an unsigned WoN event.
pub fn encode_submission(submission: &WorkSubmission) -> Result<UnsignedWonEvent, WonError> {
    codec::encode_submission(submission)
}

/// Encode a validated condition-of-work assessment as an unsigned WoN event.
pub fn encode_assessment(
    assessment: &ConditionOfWorkAssessment,
) -> Result<UnsignedWonEvent, WonError> {
    codec::encode_assessment(assessment)
}

/// Decode a cryptographically verified Nostr event as a WoN record.
pub fn decode_event(event: &Event) -> Result<VerifiedWonEvent, WonError> {
    codec::decode_event(event)
}

/// Verify a signed Nostr event JSON and decode it as a WoN record.
///
/// This is the delivery-side seam: a WoN assessment can be serialized as the
/// content of a NIP-17 DM, then verified and decoded by the recipient.
pub fn decode_event_json(json: &str) -> Result<VerifiedWonEvent, WonError> {
    codec::decode_event_json(json)
}

/// Validate an assessment's internal integrity: criteria coverage, authority,
/// graduated execution, decision precedence, and rationale.
pub fn validate_assessment(assessment: &ConditionOfWorkAssessment) -> Result<(), WonError> {
    validate::validate_assessment(assessment)
}

/// Validate the complete offer → submission → assessment chain.
pub fn validate_chain(
    offer: &WorkOffer,
    offer_event_id: &str,
    submission: &WorkSubmission,
    submission_event_id: &str,
    assessment: &ConditionOfWorkAssessment,
) -> Result<(), WonError> {
    validate::validate_chain(
        offer,
        offer_event_id,
        submission,
        submission_event_id,
        assessment,
    )
}
