//! WoN event codec: validated domain records ↔ unsigned Nostr events, and
//! verified Nostr events ↔ decoded WoN records.

use hkask_nostr_core::Event;
use hkask_nostr_core::kinds::{
    KIND_WON_ASSESSMENT, KIND_WON_OFFER, KIND_WON_SUBMISSION, MAX_WON_CONTENT_BYTES,
};

use crate::error::WonError;
use crate::types::*;
use crate::validate::{validate_assessment, validate_offer, validate_submission};

const OFFER_TAG: &str = "won-offer";
const SUBMISSION_TAG: &str = "won-submission";
const ASSESSMENT_TAG: &str = "won-assessment";

fn tag(name: &str, value: impl Into<String>) -> Vec<String> {
    vec![name.to_string(), value.into()]
}

fn first_tag<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a str> {
    tags.iter()
        .find(|tag| tag.len() >= 2 && tag[0] == name && !tag[1].trim().is_empty())
        .map(|tag| tag[1].as_str())
}

fn has_tag(tags: &[Vec<String>], name: &str, value: &str) -> bool {
    tags.iter()
        .any(|tag| tag.len() >= 2 && tag[0] == name && tag[1] == value)
}

fn content_json<T: serde::Serialize>(value: &T) -> Result<String, WonError> {
    let content = serde_json::to_string(value).map_err(|_| WonError::InvalidJson)?;
    if content.len() > MAX_WON_CONTENT_BYTES {
        return Err(WonError::ContentTooLarge {
            actual: content.len(),
            max: MAX_WON_CONTENT_BYTES,
        });
    }
    Ok(content)
}

fn alt(text: impl Into<String>) -> Vec<String> {
    tag("alt", text)
}

pub(crate) fn encode_offer(offer: &WorkOffer) -> Result<UnsignedWonEvent, WonError> {
    validate_offer(offer)?;
    let content = content_json(offer)?;
    let mut tags = vec![
        tag("d", &offer.offer_id),
        tag("p", &offer.requester.pubkey),
        tag("t", OFFER_TAG),
        tag(
            "rubric",
            format!(
                "{}:{}:{}",
                offer.rubric.pack_id, offer.rubric.version, offer.rubric.digest
            ),
        ),
        alt(format!("WoN offer: {}", offer.task)),
    ];
    if let Some(threshold) = offer.conditions.threshold {
        tags.push(tag("threshold", threshold.to_string()));
    }
    Ok(UnsignedWonEvent {
        kind: KIND_WON_OFFER,
        tags,
        content,
        event_type: WonEventType::Offer,
    })
}

pub(crate) fn encode_submission(submission: &WorkSubmission) -> Result<UnsignedWonEvent, WonError> {
    validate_submission(submission)?;
    let content = content_json(submission)?;
    let mut tags = vec![
        tag("d", &submission.submission_id),
        tag("e", &submission.offer_ref.event_id),
        tag("p", &submission.submitter.pubkey),
        tag("t", SUBMISSION_TAG),
        alt(format!("WoN submission: {}", submission.submission_id)),
    ];
    if let Some(coordinate) = &submission.offer_ref.coordinate {
        tags.push(tag("a", coordinate));
    }
    Ok(UnsignedWonEvent {
        kind: KIND_WON_SUBMISSION,
        tags,
        content,
        event_type: WonEventType::Submission,
    })
}

pub(crate) fn encode_assessment(
    assessment: &ConditionOfWorkAssessment,
) -> Result<UnsignedWonEvent, WonError> {
    validate_assessment(assessment)?;
    let content = content_json(assessment)?;
    let mut tags = vec![
        tag("d", &assessment.assessment_id),
        tag("e", &assessment.submission_ref.event_id),
        tag("e", &assessment.offer_ref.event_id),
        tag("p", &assessment.submitter.pubkey),
        tag("p", &assessment.assessor.pubkey),
        tag("t", ASSESSMENT_TAG),
        tag(
            "rubric",
            format!(
                "{}:{}:{}",
                assessment.rubric.pack_id, assessment.rubric.version, assessment.rubric.digest
            ),
        ),
        tag("subject", &assessment.subject_digest),
        tag(
            "stage",
            match assessment.execution.stage {
                ExecutionStage::AutomatedAgenticVerification => "automated_agentic_verification",
                ExecutionStage::HumanMediated => "human_mediated",
                ExecutionStage::HumanManaged => "human_managed",
            },
        ),
        tag(
            "decision",
            match assessment.decision.status {
                DecisionStatus::ReadyForHumanReview => "ready_for_human_review",
                DecisionStatus::ReadyForHumanReviewWithAdvisoryFlags => {
                    "ready_for_human_review_with_advisory_flags"
                }
                DecisionStatus::FailedDeterministicGate => "failed_deterministic_gate",
                DecisionStatus::MandatoryQualityNotPassed => "mandatory_quality_not_passed",
                DecisionStatus::RequiredConditionNotEstablished => {
                    "required_condition_not_established"
                }
                DecisionStatus::BlockedByUnknownDisqualifier => "blocked_by_unknown_disqualifier",
                DecisionStatus::VoidedByDisqualifier => "voided_by_disqualifier",
                DecisionStatus::BelowRubricThreshold => "below_rubric_threshold",
                DecisionStatus::ScoreThresholdNotEstablished => "score_threshold_not_established",
                DecisionStatus::InvalidFindings => "invalid_findings",
            },
        ),
        alt(format!(
            "WoN condition-of-work assessment: {}",
            assessment.assessment_id
        )),
    ];
    if let Some(coordinate) = &assessment.offer_ref.coordinate {
        tags.push(tag("a", coordinate));
    }
    Ok(UnsignedWonEvent {
        kind: KIND_WON_ASSESSMENT,
        tags,
        content,
        event_type: WonEventType::Assessment,
    })
}

fn decode_content<T: serde::de::DeserializeOwned>(content: &str) -> Result<T, WonError> {
    serde_json::from_str(content).map_err(|_| WonError::InvalidJson)
}

pub(crate) fn decode_event(event: &Event) -> Result<VerifiedWonEvent, WonError> {
    let event_id = hex::encode(event.id());
    let author_pubkey = hex::encode(event.pubkey());
    let decoded = match event.kind() {
        KIND_WON_OFFER => {
            let offer: WorkOffer = decode_content(event.content())?;
            if first_tag(event.tags(), "d") != Some(offer.offer_id.as_str()) {
                return Err(WonError::MissingTag("d"));
            }
            if !has_tag(event.tags(), "t", OFFER_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            if !has_tag(event.tags(), "p", &offer.requester.pubkey) {
                return Err(WonError::ReferenceMismatch(
                    "offer event is missing its requester p tag".into(),
                ));
            }
            if author_pubkey != offer.requester.pubkey {
                return Err(WonError::ReferenceMismatch(
                    "offer signer is not its requester".into(),
                ));
            }
            validate_offer(&offer)?;
            DecodedWonEvent::Offer(offer)
        }
        KIND_WON_SUBMISSION => {
            let submission: WorkSubmission = decode_content(event.content())?;
            if first_tag(event.tags(), "d") != Some(submission.submission_id.as_str()) {
                return Err(WonError::MissingTag("d"));
            }
            if !has_tag(event.tags(), "t", SUBMISSION_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            if !has_tag(event.tags(), "e", &submission.offer_ref.event_id) {
                return Err(WonError::ReferenceMismatch(
                    "submission event is missing its offer e tag".into(),
                ));
            }
            if !has_tag(event.tags(), "p", &submission.submitter.pubkey) {
                return Err(WonError::ReferenceMismatch(
                    "submission event is missing its submitter p tag".into(),
                ));
            }
            if author_pubkey != submission.submitter.pubkey {
                return Err(WonError::ReferenceMismatch(
                    "submission signer is not its submitter".into(),
                ));
            }
            validate_submission(&submission)?;
            DecodedWonEvent::Submission(submission)
        }
        KIND_WON_ASSESSMENT => {
            let assessment: ConditionOfWorkAssessment = decode_content(event.content())?;
            if first_tag(event.tags(), "d") != Some(assessment.assessment_id.as_str()) {
                return Err(WonError::MissingTag("d"));
            }
            if !has_tag(event.tags(), "t", ASSESSMENT_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            if !has_tag(event.tags(), "e", &assessment.submission_ref.event_id)
                || !has_tag(event.tags(), "e", &assessment.offer_ref.event_id)
            {
                return Err(WonError::ReferenceMismatch(
                    "assessment event is missing its offer or submission e tag".into(),
                ));
            }
            if !has_tag(event.tags(), "p", &assessment.submitter.pubkey)
                || !has_tag(event.tags(), "p", &assessment.assessor.pubkey)
            {
                return Err(WonError::ReferenceMismatch(
                    "assessment event is missing its participant p tag".into(),
                ));
            }
            if author_pubkey != assessment.assessor.pubkey {
                return Err(WonError::ReferenceMismatch(
                    "assessment signer is not its assessor".into(),
                ));
            }
            validate_assessment(&assessment)?;
            DecodedWonEvent::Assessment(assessment)
        }
        actual => {
            return Err(WonError::WrongKind {
                expected: KIND_WON_OFFER,
                actual,
            });
        }
    };
    Ok(VerifiedWonEvent {
        event_id,
        author_pubkey,
        created_at: event.created_at(),
        event: decoded,
    })
}

pub(crate) fn decode_event_json(json: &str) -> Result<VerifiedWonEvent, WonError> {
    let event = Event::from_json(json)?;
    decode_event(&event)
}
