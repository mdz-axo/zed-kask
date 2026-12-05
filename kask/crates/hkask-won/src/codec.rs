//! WoN event codec: validated domain records ↔ unsigned Nostr events, and
//! verified Nostr events ↔ decoded WoN records.

use hkask_nostr_core::Event;
use hkask_nostr_core::kinds::{
    KIND_WON_COMMIT, KIND_WON_CONDITION, KIND_WON_ESCALATION, KIND_WON_OFFER,
    KIND_WON_RUBRIC_RESULT, KIND_WON_SUBMISSION, MAX_WON_CONTENT_BYTES,
};
use serde::Serialize;

use crate::error::WonError;
use crate::types::*;
use crate::validate::{
    validate_commit, validate_condition, validate_escalation, validate_offer,
    validate_rubric_result, validate_submission,
};

const CONDITION_TAG: &str = "won-condition";
const OFFER_TAG: &str = "won-offer";
const COMMIT_TAG: &str = "won-commit";
const SUBMISSION_TAG: &str = "won-submission";
const RUBRIC_RESULT_TAG: &str = "won-rubric-result";
const ESCALATION_TAG: &str = "won-escalation";

fn tag(parts: Vec<String>) -> Vec<String> {
    parts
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

fn content_json<T: Serialize>(value: &T) -> Result<String, WonError> {
    let content = serde_json::to_string(value).map_err(|_| WonError::InvalidJson)?;
    if content.len() > MAX_WON_CONTENT_BYTES {
        return Err(WonError::ContentTooLarge {
            actual: content.len(),
            max: MAX_WON_CONTENT_BYTES,
        });
    }
    Ok(content)
}

fn event_ref_tag(reference: &EventRef) -> Vec<String> {
    let mut tag = vec!["e".to_string(), reference.event_id.clone()];
    if let Some(relay) = &reference.relay_hint {
        tag.push(relay.clone());
    }
    if let Some(author) = &reference.author_pubkey {
        if reference.relay_hint.is_none() {
            tag.push(String::new());
        }
        tag.push(author.clone());
    }
    tag
}

fn coordinate_tag(reference: &EventRef) -> Result<Vec<String>, WonError> {
    let coordinate = reference
        .coordinate
        .as_ref()
        .ok_or(WonError::MissingTag("a"))?;
    let mut tag = vec!["a".to_string(), coordinate.clone()];
    if let Some(relay) = &reference.relay_hint {
        tag.push(relay.clone());
    }
    Ok(tag)
}

pub fn encode_condition(condition: &Condition, d: &str) -> Result<UnsignedWonEvent, WonError> {
    validate_condition(condition)?;
    Ok(UnsignedWonEvent {
        kind: KIND_WON_CONDITION,
        tags: vec![
            tag(vec!["d".into(), d.into()]),
            tag(vec!["t".into(), CONDITION_TAG.into()]),
        ],
        content: content_json(condition)?,
        event_type: WonEventType::Condition,
    })
}

pub fn encode_offer(
    offer: &Offer,
    d: &str,
    condition: &EventRef,
    publisher_pubkey: &str,
) -> Result<UnsignedWonEvent, WonError> {
    validate_offer(offer)?;
    Ok(UnsignedWonEvent {
        kind: KIND_WON_OFFER,
        tags: vec![
            tag(vec!["d".into(), d.into()]),
            event_ref_tag(condition),
            coordinate_tag(condition)?,
            tag(vec!["p".into(), publisher_pubkey.into()]),
            tag(vec!["t".into(), OFFER_TAG.into()]),
        ],
        content: content_json(offer)?,
        event_type: WonEventType::Offer,
    })
}

pub fn encode_commit(
    commit: &Commit,
    offer: &EventRef,
    condition: &EventRef,
) -> Result<UnsignedWonEvent, WonError> {
    validate_commit(commit)?;
    Ok(UnsignedWonEvent {
        kind: KIND_WON_COMMIT,
        tags: vec![
            event_ref_tag(offer),
            event_ref_tag(condition),
            tag(vec!["p".into(), commit.roles.submitter.clone()]),
            tag(vec!["p".into(), commit.roles.evaluator.clone()]),
            tag(vec!["p".into(), commit.roles.human_arbiter.clone()]),
            tag(vec!["t".into(), COMMIT_TAG.into()]),
        ],
        content: content_json(commit)?,
        event_type: WonEventType::Commit,
    })
}

pub fn encode_submission(
    submission: &Submission,
    d: &str,
    offer: &EventRef,
    commit: &EventRef,
    offeror_pubkey: &str,
    evaluator_pubkey: &str,
) -> Result<UnsignedWonEvent, WonError> {
    validate_submission(submission)?;
    Ok(UnsignedWonEvent {
        kind: KIND_WON_SUBMISSION,
        tags: vec![
            tag(vec!["d".into(), d.into()]),
            event_ref_tag(offer),
            event_ref_tag(commit),
            tag(vec!["p".into(), offeror_pubkey.into()]),
            tag(vec!["p".into(), evaluator_pubkey.into()]),
            tag(vec!["t".into(), SUBMISSION_TAG.into()]),
        ],
        content: content_json(submission)?,
        event_type: WonEventType::Submission,
    })
}

pub fn encode_rubric_result(
    result: &RubricResult,
    submission: &EventRef,
    condition: &EventRef,
    submitter_pubkey: &str,
    offeror_pubkey: &str,
    arbiter_pubkey: &str,
) -> Result<UnsignedWonEvent, WonError> {
    validate_rubric_result(result)?;
    Ok(UnsignedWonEvent {
        kind: KIND_WON_RUBRIC_RESULT,
        tags: vec![
            event_ref_tag(submission),
            event_ref_tag(condition),
            tag(vec!["p".into(), submitter_pubkey.into()]),
            tag(vec!["p".into(), offeror_pubkey.into()]),
            tag(vec!["p".into(), arbiter_pubkey.into()]),
            tag(vec!["t".into(), RUBRIC_RESULT_TAG.into()]),
        ],
        content: content_json(result)?,
        event_type: WonEventType::RubricResult,
    })
}

pub fn encode_escalation(
    escalation: &Escalation,
    condition: &EventRef,
    commit: &EventRef,
    extra_refs: &[EventRef],
    arbiter_pubkey: &str,
    party_pubkeys: &[String],
) -> Result<UnsignedWonEvent, WonError> {
    validate_escalation(escalation)?;
    let mut tags = vec![event_ref_tag(condition), event_ref_tag(commit)];
    tags.extend(extra_refs.iter().map(event_ref_tag));
    tags.push(tag(vec!["p".into(), arbiter_pubkey.into()]));
    for party in party_pubkeys {
        tags.push(tag(vec!["p".into(), party.clone()]));
    }
    tags.push(tag(vec!["t".into(), ESCALATION_TAG.into()]));
    Ok(UnsignedWonEvent {
        kind: KIND_WON_ESCALATION,
        tags,
        content: content_json(escalation)?,
        event_type: WonEventType::Escalation,
    })
}

fn decode_content<T: serde::de::DeserializeOwned>(content: &str) -> Result<T, WonError> {
    serde_json::from_str(content).map_err(|_| WonError::InvalidJson)
}

fn require_tag(tags: &[Vec<String>], name: &'static str) -> Result<(), WonError> {
    if first_tag(tags, name).is_none() {
        return Err(WonError::MissingTag(name));
    }
    Ok(())
}

fn require_e_tags(tags: &[Vec<String>], count: usize) -> Result<(), WonError> {
    let actual = tags
        .iter()
        .filter(|tag| tag.first().map(String::as_str) == Some("e"))
        .count();
    if actual < count {
        return Err(WonError::MissingTag("e"));
    }
    Ok(())
}

fn require_p_tags(tags: &[Vec<String>], count: usize) -> Result<(), WonError> {
    let actual = tags
        .iter()
        .filter(|tag| tag.first().map(String::as_str) == Some("p"))
        .count();
    if actual < count {
        return Err(WonError::MissingTag("p"));
    }
    Ok(())
}

pub fn decode_event(event: &Event) -> Result<VerifiedWonEvent, WonError> {
    let event_id = hex::encode(event.id());
    let author_pubkey = hex::encode(event.pubkey());
    let tags = event.tags();
    let decoded = match event.kind() {
        KIND_WON_CONDITION => {
            let condition: Condition = decode_content(event.content())?;
            validate_condition(&condition)?;
            require_tag(tags, "d")?;
            if !has_tag(tags, "t", CONDITION_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::Condition(condition)
        }
        KIND_WON_OFFER => {
            let offer: Offer = decode_content(event.content())?;
            validate_offer(&offer)?;
            require_tag(tags, "d")?;
            require_e_tags(tags, 1)?;
            require_tag(tags, "a")?;
            if !has_tag(tags, "p", &author_pubkey) {
                return Err(WonError::ReferenceMismatch(
                    "offer signer is not its publisher".into(),
                ));
            }
            if !has_tag(tags, "t", OFFER_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::Offer(offer)
        }
        KIND_WON_COMMIT => {
            let commit: Commit = decode_content(event.content())?;
            validate_commit(&commit)?;
            require_e_tags(tags, 2)?;
            for role in [
                &commit.roles.submitter,
                &commit.roles.evaluator,
                &commit.roles.human_arbiter,
            ] {
                if !has_tag(tags, "p", role) {
                    return Err(WonError::ReferenceMismatch(
                        "commit is missing a role p tag".into(),
                    ));
                }
            }
            if !has_tag(tags, "t", COMMIT_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::Commit(commit)
        }
        KIND_WON_SUBMISSION => {
            let submission: Submission = decode_content(event.content())?;
            validate_submission(&submission)?;
            require_tag(tags, "d")?;
            require_e_tags(tags, 2)?;
            require_p_tags(tags, 1)?;
            if !has_tag(tags, "t", SUBMISSION_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::Submission(submission)
        }
        KIND_WON_RUBRIC_RESULT => {
            let result: RubricResult = decode_content(event.content())?;
            validate_rubric_result(&result)?;
            require_e_tags(tags, 2)?;
            if !has_tag(tags, "p", &result.submitter) {
                return Err(WonError::ReferenceMismatch(
                    "rubric result is missing submitter p tag".into(),
                ));
            }
            if author_pubkey != result.assessor {
                return Err(WonError::ReferenceMismatch(
                    "rubric result signer is not its assessor".into(),
                ));
            }
            if !has_tag(tags, "t", RUBRIC_RESULT_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::RubricResult(result)
        }
        KIND_WON_ESCALATION => {
            let escalation: Escalation = decode_content(event.content())?;
            validate_escalation(&escalation)?;
            require_e_tags(tags, 2)?;
            require_p_tags(tags, 1)?;
            if !has_tag(tags, "t", ESCALATION_TAG) {
                return Err(WonError::MissingTag("t"));
            }
            WonEvent::Escalation(escalation)
        }
        actual => {
            return Err(WonError::WrongKind {
                expected: KIND_WON_CONDITION,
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

pub fn decode_event_json(json: &str) -> Result<VerifiedWonEvent, WonError> {
    let event = Event::from_json(json)?;
    decode_event(&event)
}
