//! WoN protocol validation: participant and reference integrity, the
//! three-event chain, and delegation of rubric semantics to `hkask-rubric`.

use hkask_rubric::RubricAssessment;

use crate::error::WonError;
use crate::types::*;

pub(crate) fn is_lower_hex_64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn nonblank(value: &str) -> bool {
    !value.trim().is_empty()
}

fn same_score(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left - right).abs() <= 1e-9,
        (None, None) => true,
        _ => false,
    }
}

pub(crate) fn validate_participant(participant: &Participant) -> Result<(), WonError> {
    if !is_lower_hex_64(&participant.pubkey) {
        return Err(WonError::field(
            "participant.pubkey",
            "expected 64 lowercase hex characters",
        ));
    }
    if let Some(controller) = &participant.controller_pubkey
        && !is_lower_hex_64(controller)
    {
        return Err(WonError::field(
            "participant.controller_pubkey",
            "expected 64 lowercase hex characters",
        ));
    }
    Ok(())
}

pub(crate) fn validate_event_ref(reference: &EventRef) -> Result<(), WonError> {
    if !is_lower_hex_64(&reference.event_id) {
        return Err(WonError::field(
            "event_ref.event_id",
            "expected 64 lowercase hex characters",
        ));
    }
    if let Some(coordinate) = &reference.coordinate
        && !nonblank(coordinate)
    {
        return Err(WonError::field("event_ref.coordinate", "must not be blank"));
    }
    if let Some(relay) = &reference.relay_hint
        && !nonblank(relay)
    {
        return Err(WonError::field("event_ref.relay_hint", "must not be blank"));
    }
    Ok(())
}

pub(crate) fn validate_rubric_ref(rubric: &RubricRef) -> Result<(), WonError> {
    if !nonblank(&rubric.pack_id) {
        return Err(WonError::field("rubric.pack_id", "must not be blank"));
    }
    if !nonblank(&rubric.version) {
        return Err(WonError::field("rubric.version", "must not be blank"));
    }
    if !is_lower_hex_64(&rubric.digest) {
        return Err(WonError::field(
            "rubric.digest",
            "expected 64 lowercase hex characters",
        ));
    }
    Ok(())
}

pub(crate) fn validate_conditions(conditions: &ConditionsOfSatisfaction) -> Result<(), WonError> {
    hkask_rubric::validate_criteria(&conditions.criteria)?;
    if let Some(threshold) = conditions.threshold
        && !(0.0..=1.0).contains(&threshold)
    {
        return Err(WonError::field("conditions.threshold", "must be in [0,1]"));
    }
    if !conditions.human_closure_required {
        return Err(WonError::field(
            "conditions.human_closure_required",
            "must be true: a rubric outcome is not acceptance",
        ));
    }
    Ok(())
}

pub(crate) fn validate_offer(offer: &WorkOffer) -> Result<(), WonError> {
    if !nonblank(&offer.offer_id) {
        return Err(WonError::field("offer.offer_id", "must not be blank"));
    }
    if !nonblank(&offer.task) {
        return Err(WonError::field("offer.task", "must not be blank"));
    }
    if offer.created_at == 0 {
        return Err(WonError::field("offer.created_at", "must be positive"));
    }
    if let Some(expires_at) = offer.expires_at
        && expires_at <= offer.created_at
    {
        return Err(WonError::field(
            "offer.expires_at",
            "must be later than created_at",
        ));
    }
    validate_participant(&offer.requester)?;
    validate_conditions(&offer.conditions)?;
    validate_rubric_ref(&offer.rubric)?;
    Ok(())
}

pub(crate) fn validate_submission(submission: &WorkSubmission) -> Result<(), WonError> {
    if !nonblank(&submission.submission_id) {
        return Err(WonError::field(
            "submission.submission_id",
            "must not be blank",
        ));
    }
    if submission.created_at == 0 {
        return Err(WonError::field("submission.created_at", "must be positive"));
    }
    validate_event_ref(&submission.offer_ref)?;
    validate_participant(&submission.submitter)?;
    if submission.artifacts.is_empty() {
        return Err(WonError::field(
            "submission.artifacts",
            "at least one artifact is required",
        ));
    }
    for artifact in &submission.artifacts {
        if !nonblank(&artifact.uri) {
            return Err(WonError::field("artifact.uri", "must not be blank"));
        }
        if !is_lower_hex_64(&artifact.sha256) {
            return Err(WonError::field(
                "artifact.sha256",
                "expected 64 lowercase hex characters",
            ));
        }
        if let Some(media_type) = &artifact.media_type
            && !nonblank(media_type)
        {
            return Err(WonError::field("artifact.media_type", "must not be blank"));
        }
    }
    Ok(())
}

pub(crate) fn validate_assessment(assessment: &ConditionOfWorkAssessment) -> Result<(), WonError> {
    if !nonblank(&assessment.assessment_id) {
        return Err(WonError::field(
            "assessment.assessment_id",
            "must not be blank",
        ));
    }
    if !nonblank(&assessment.hypothesis) {
        return Err(WonError::field(
            "assessment.hypothesis",
            "must not be blank",
        ));
    }
    if assessment.created_at == 0 {
        return Err(WonError::field("assessment.created_at", "must be positive"));
    }
    if !is_lower_hex_64(&assessment.subject_digest) {
        return Err(WonError::field(
            "assessment.subject_digest",
            "expected 64 lowercase hex characters",
        ));
    }
    validate_event_ref(&assessment.offer_ref)?;
    validate_event_ref(&assessment.submission_ref)?;
    validate_participant(&assessment.submitter)?;
    validate_participant(&assessment.assessor)?;
    validate_rubric_ref(&assessment.rubric)?;

    let rubric_assessment = RubricAssessment {
        criteria: assessment.criteria.clone(),
        execution: assessment.execution.clone(),
        findings: assessment.findings.clone(),
        decision: assessment.decision.clone(),
        rationale: assessment.rationale.clone(),
        limitations: assessment.limitations.clone(),
    };
    hkask_rubric::validate_assessment(&rubric_assessment)?;
    Ok(())
}

pub(crate) fn validate_chain(
    offer: &WorkOffer,
    offer_event_id: &str,
    submission: &WorkSubmission,
    submission_event_id: &str,
    assessment: &ConditionOfWorkAssessment,
) -> Result<(), WonError> {
    validate_offer(offer)?;
    validate_submission(submission)?;
    validate_assessment(assessment)?;

    if submission.offer_ref.event_id != offer_event_id {
        return Err(WonError::ReferenceMismatch(
            "submission does not reference the supplied offer event".into(),
        ));
    }
    if assessment.offer_ref.event_id != offer_event_id {
        return Err(WonError::ReferenceMismatch(
            "assessment does not reference the supplied offer event".into(),
        ));
    }
    if assessment.submission_ref.event_id != submission_event_id {
        return Err(WonError::ReferenceMismatch(
            "assessment does not reference the supplied submission event".into(),
        ));
    }
    if assessment.submitter != submission.submitter {
        return Err(WonError::ReferenceMismatch(
            "assessment submitter does not match the submission".into(),
        ));
    }
    if assessment.subject_digest != submission.subject_digest() {
        return Err(WonError::ReferenceMismatch(
            "assessment subject digest does not match the submission".into(),
        ));
    }
    if assessment.rubric != offer.rubric {
        return Err(WonError::RubricMismatch(
            "assessment rubric does not match the offer".into(),
        ));
    }
    if assessment.criteria != offer.conditions.criteria {
        return Err(WonError::RubricMismatch(
            "assessment criteria do not match the frozen offer".into(),
        ));
    }
    if !same_score(assessment.decision.threshold, offer.conditions.threshold) {
        return Err(WonError::RubricMismatch(
            "assessment threshold does not match the frozen offer".into(),
        ));
    }
    if submission.created_at < offer.created_at {
        return Err(WonError::ReferenceMismatch(
            "submission predates the offer".into(),
        ));
    }
    if assessment.created_at < submission.created_at {
        return Err(WonError::ReferenceMismatch(
            "assessment predates the submission".into(),
        ));
    }
    Ok(())
}
