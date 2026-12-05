//! Editor-side WoN adapter: signing and NIP-17 delivery.
//!
//! The protocol semantics live in `hkask-won`. This module is the thin
//! editor-process binding that holds the key and the native approval surface.
//! It never exposes DM to MCP or Steer, and it never bypasses the operator's
//! approval for a DM.

use gpui::AsyncApp;
use hkask_nostr_core::Event;
use hkask_nostr_signer::SecretKey;
use hkask_won::{ConditionOfWorkAssessment, UnsignedWonEvent, VerifiedWonEvent, decode_event_json};

use crate::nostr_dm::{self, DmSendReport};

/// Sign one validated unsigned WoN event with the editor's key.
pub fn sign_unsigned_event(
    key: &SecretKey,
    unsigned: &UnsignedWonEvent,
    created_at: u64,
) -> Result<Event, String> {
    let event = hkask_nostr_signer::sign_won_event(
        key,
        unsigned.kind,
        created_at,
        unsigned.tags.clone(),
        &unsigned.content,
    )
    .map_err(|error| format!("WoN signing failed: {error}"))?;
    // The signer must be the participant named by the record. This catches a
    // wrong-key or wrong-role signing attempt before the event leaves the editor.
    hkask_won::decode_event(&event)
        .map_err(|error| format!("signed WoN event failed its own validation: {error}"))?;
    Ok(event)
}

/// Verify a signed WoN event received as DM content.
pub fn verify_assessment_event(json: &str) -> Result<VerifiedWonEvent, String> {
    decode_event_json(json).map_err(|error| format!("WoN assessment verification failed: {error}"))
}

/// Human-readable approval summary for a condition-of-work assessment.
pub fn assessment_summary(assessment: &ConditionOfWorkAssessment) -> String {
    format!(
        "Hypothesis: {}\nDecision: {:?} (blocks acceptance: {})\nExecution stage: {:?}\nAssessor: {}\nSubmitter: {}\nRubric: {}@{}\nSubject digest: {}\nLimitations: {}",
        assessment.hypothesis,
        assessment.decision.status,
        assessment.decision.blocks_acceptance,
        assessment.execution.stage,
        assessment.assessor.pubkey,
        assessment.submitter.pubkey,
        assessment.rubric.pack_id,
        assessment.rubric.version,
        assessment.subject_digest,
        assessment.limitations.join("; ")
    )
}

/// Deliver a signed condition-of-work assessment to the submitter over NIP-17.
/// The DM path remains editor-only and always requires native approval.
pub async fn deliver_assessment_dm(
    signed_event_json: String,
    recipient: String,
    summary: String,
    cx: &mut AsyncApp,
) -> Result<DmSendReport, String> {
    nostr_dm::send_signed_event_dm(recipient, signed_event_json, summary, cx).await
}
