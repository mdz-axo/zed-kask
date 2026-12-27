//! Commit verification: pinned sources, countersignatures, artifact
//! retrieval, and the commitment lifecycle.

use hkask_nostr_core::Event;
use hkask_nostr_core::kinds::{
    KIND_WON_COMMIT, KIND_WON_CONDITION, KIND_WON_OFFER, KIND_WON_RUBRIC_RESULT,
    KIND_WON_SUBMISSION,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::WonError;
use crate::ports::ArtifactStore;
use crate::settlement::SettlementRow;
use crate::types::*;
use crate::validate::{
    validate_commit, validate_condition, validate_offer, validate_rubric_result,
    validate_submission,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinnedSource {
    PinnedEvents,
    ArchivalBundle,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedCommitment {
    pub condition: Condition,
    pub offer: Offer,
    pub condition_event: Event,
    pub offer_event: Event,
    pub condition_event_id: String,
    pub offer_event_id: String,
    pub source: PinnedSource,
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn retrieve(reference: &ExternalRef, artifacts: &dyn ArtifactStore) -> Result<Vec<u8>, WonError> {
    let bytes = artifacts.fetch(&reference.uri)?;
    let actual = sha256_hex(&bytes);
    if actual != reference.sha256 {
        return Err(WonError::HashMismatch {
            uri: reference.uri.clone(),
            expected: reference.sha256.clone(),
            actual,
        });
    }
    Ok(bytes)
}

fn event_has_tag(event: &Event, name: &str, value: &str) -> bool {
    event
        .tags()
        .iter()
        .any(|tag| tag.len() >= 2 && tag[0] == name && tag[1] == value)
}

fn event_has_e_tag(event: &Event, event_id: &str) -> bool {
    event_has_tag(event, "e", event_id)
}

fn resolve_pinned(
    commit: &Commit,
    artifacts: &dyn ArtifactStore,
) -> Result<(Event, Event, PinnedSource), WonError> {
    if let Some(pinned) = &commit.pinned_events {
        let condition = Event::from_json(&pinned.condition)?;
        let offer = Event::from_json(&pinned.offer)?;
        if condition.kind() != KIND_WON_CONDITION {
            return Err(WonError::ReferenceMismatch(
                "pinned condition has an unexpected kind".into(),
            ));
        }
        if offer.kind() != KIND_WON_OFFER {
            return Err(WonError::ReferenceMismatch(
                "pinned offer has an unexpected kind".into(),
            ));
        }
        return Ok((condition, offer, PinnedSource::PinnedEvents));
    }
    let bundle_ref = commit
        .archival_bundle
        .as_ref()
        .ok_or(WonError::MissingTag("archival_bundle"))?;
    let bytes = retrieve(bundle_ref, artifacts)?;
    let entries: Vec<String> = serde_json::from_slice(&bytes).map_err(|_| WonError::InvalidJson)?;
    if entries.len() != 2 {
        return Err(WonError::ReferenceMismatch(
            "archival bundle must contain exactly the Condition and Offer".into(),
        ));
    }
    let mut condition = None;
    let mut offer = None;
    for entry in entries {
        let event = Event::from_json(&entry)?;
        match event.kind() {
            KIND_WON_CONDITION => condition = Some(event),
            KIND_WON_OFFER => offer = Some(event),
            _ => {
                return Err(WonError::ReferenceMismatch(
                    "archival bundle contains an unexpected kind".into(),
                ));
            }
        }
    }
    Ok((
        condition.ok_or_else(|| WonError::ReferenceMismatch("missing Condition".into()))?,
        offer.ok_or_else(|| WonError::ReferenceMismatch("missing Offer".into()))?,
        PinnedSource::ArchivalBundle,
    ))
}

/// The commit's role binding to its condition: the commit signer must be the
/// condition author (offeror), and the commit's evaluator and human arbiter
/// must match the condition's settlement roles.
fn verify_commit_role_binding(
    condition_event: &Event,
    commit_event: &Event,
    commit: &Commit,
    condition: &Condition,
) -> Result<(), WonError> {
    if commit_event.pubkey() != condition_event.pubkey() {
        return Err(WonError::ReferenceMismatch(
            "commit signer is not the offeror".into(),
        ));
    }
    if commit.roles.evaluator != condition.commission.settlement.evaluator {
        return Err(WonError::ReferenceMismatch(
            "commit evaluator does not match the condition".into(),
        ));
    }
    if commit.roles.human_arbiter != condition.commission.settlement.human_arbiter {
        return Err(WonError::ReferenceMismatch(
            "commit human arbiter does not match the condition".into(),
        ));
    }
    Ok(())
}

pub fn verify_commitment(
    commit_event: &Event,
    artifacts: &dyn ArtifactStore,
) -> Result<VerifiedCommitment, WonError> {
    if commit_event.kind() != KIND_WON_COMMIT {
        return Err(WonError::WrongKind {
            expected: KIND_WON_COMMIT,
            actual: commit_event.kind(),
        });
    }
    let commit: Commit =
        serde_json::from_str(commit_event.content()).map_err(|_| WonError::InvalidJson)?;
    validate_commit(&commit)?;
    let (condition_event, offer_event, source) = resolve_pinned(&commit, artifacts)?;
    let condition_id = hex::encode(condition_event.id());
    let offer_id = hex::encode(offer_event.id());
    if commit.condition_hash != condition_id {
        return Err(WonError::ReferenceMismatch(
            "condition_hash does not match the pinned Condition".into(),
        ));
    }
    if !event_has_e_tag(commit_event, &condition_id) || !event_has_e_tag(commit_event, &offer_id) {
        return Err(WonError::ReferenceMismatch(
            "commit does not reference the pinned Condition and Offer".into(),
        ));
    }
    if !event_has_e_tag(&offer_event, &condition_id) {
        return Err(WonError::ReferenceMismatch(
            "offer does not reference the pinned Condition".into(),
        ));
    }
    let condition_d = condition_event
        .tags()
        .iter()
        .find(|tag| tag.len() >= 2 && tag[0] == "d")
        .map(|tag| tag[1].as_str())
        .ok_or(WonError::MissingTag("d"))?;
    let expected_coordinate = format!(
        "39101:{}:{condition_d}",
        hex::encode(condition_event.pubkey())
    );
    if !event_has_tag(&offer_event, "a", &expected_coordinate) {
        return Err(WonError::ReferenceMismatch(
            "offer coordinate does not match the pinned Condition".into(),
        ));
    }
    let condition: Condition =
        serde_json::from_str(condition_event.content()).map_err(|_| WonError::InvalidJson)?;
    let offer: Offer =
        serde_json::from_str(offer_event.content()).map_err(|_| WonError::InvalidJson)?;
    validate_condition(&condition)?;
    validate_offer(&offer)?;
    if condition_event.pubkey() != offer_event.pubkey() {
        return Err(WonError::ReferenceMismatch(
            "offer publisher is not the condition author".into(),
        ));
    }
    verify_commit_role_binding(&condition_event, commit_event, &commit, &condition)?;
    Ok(VerifiedCommitment {
        condition,
        offer,
        condition_event,
        offer_event,
        condition_event_id: condition_id,
        offer_event_id: offer_id,
        source,
    })
}

pub fn verify_countersignatures(
    condition_event_id: &[u8; 32],
    commit: &Commit,
) -> Result<(), WonError> {
    for (role, signature_hex) in [
        ("submitter", &commit.countersignatures.submitter),
        ("evaluator", &commit.countersignatures.evaluator),
    ] {
        let pubkey_hex = match role {
            "submitter" => &commit.roles.submitter,
            _ => &commit.roles.evaluator,
        };
        let pubkey: [u8; 32] = hex::decode(pubkey_hex)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| WonError::field("roles", "invalid pubkey"))?;
        let signature: [u8; 64] = hex::decode(signature_hex)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| WonError::field("countersignatures", "invalid signature"))?;
        hkask_nostr_core::verify_schnorr(&pubkey, condition_event_id, &signature)
            .map_err(|error| WonError::ReferenceMismatch(format!("{role}: {error}")))?;
    }
    Ok(())
}

pub struct WorkChainEvents<'a> {
    pub condition_event: &'a Event,
    pub offer_event: &'a Event,
    pub commit_event: &'a Event,
    pub submission_event: &'a Event,
    pub result_event: &'a Event,
}

pub fn verify_work_chain(events: &WorkChainEvents) -> Result<(), WonError> {
    for (event, expected) in [
        (events.condition_event, KIND_WON_CONDITION),
        (events.offer_event, KIND_WON_OFFER),
        (events.commit_event, KIND_WON_COMMIT),
        (events.submission_event, KIND_WON_SUBMISSION),
        (events.result_event, KIND_WON_RUBRIC_RESULT),
    ] {
        if event.kind() != expected {
            return Err(WonError::WrongKind {
                expected,
                actual: event.kind(),
            });
        }
    }
    let condition: Condition = serde_json::from_str(events.condition_event.content())
        .map_err(|_| WonError::InvalidJson)?;
    let offer: Offer =
        serde_json::from_str(events.offer_event.content()).map_err(|_| WonError::InvalidJson)?;
    let commit: Commit =
        serde_json::from_str(events.commit_event.content()).map_err(|_| WonError::InvalidJson)?;
    let submission: Submission = serde_json::from_str(events.submission_event.content())
        .map_err(|_| WonError::InvalidJson)?;
    let result: RubricResult =
        serde_json::from_str(events.result_event.content()).map_err(|_| WonError::InvalidJson)?;
    validate_condition(&condition)?;
    validate_offer(&offer)?;
    validate_commit(&commit)?;
    validate_submission(&submission)?;
    validate_rubric_result(&result)?;

    let condition_id = hex::encode(events.condition_event.id());
    if commit.condition_hash != condition_id {
        return Err(WonError::ReferenceMismatch(
            "commit condition_hash does not match condition event id".into(),
        ));
    }
    let offer_id = hex::encode(events.offer_event.id());
    let commit_id = hex::encode(events.commit_event.id());
    let submission_id = hex::encode(events.submission_event.id());
    if !event_has_e_tag(events.offer_event, &condition_id) {
        return Err(WonError::ReferenceMismatch(
            "offer does not reference the condition".into(),
        ));
    }
    if !event_has_e_tag(events.commit_event, &condition_id)
        || !event_has_e_tag(events.commit_event, &offer_id)
    {
        return Err(WonError::ReferenceMismatch(
            "commit does not reference the condition and offer".into(),
        ));
    }
    if !event_has_e_tag(events.submission_event, &offer_id)
        || !event_has_e_tag(events.submission_event, &commit_id)
    {
        return Err(WonError::ReferenceMismatch(
            "submission does not reference the offer and commit".into(),
        ));
    }
    if !event_has_e_tag(events.result_event, &submission_id)
        || !event_has_e_tag(events.result_event, &condition_id)
    {
        return Err(WonError::ReferenceMismatch(
            "rubric result does not reference the submission and condition".into(),
        ));
    }

    if events.condition_event.pubkey() != events.offer_event.pubkey() {
        return Err(WonError::ReferenceMismatch(
            "offer publisher is not the condition author".into(),
        ));
    }
    verify_commit_role_binding(
        events.condition_event,
        events.commit_event,
        &commit,
        &condition,
    )?;
    let submitter = hex::encode(events.submission_event.pubkey());
    if commit.roles.submitter != submitter {
        return Err(WonError::ReferenceMismatch(
            "submission signer is not the commit submitter".into(),
        ));
    }
    if result.submitter != submitter {
        return Err(WonError::ReferenceMismatch(
            "rubric result submitter does not match the submission signer".into(),
        ));
    }
    if result.assessor != commit.roles.evaluator {
        return Err(WonError::ReferenceMismatch(
            "rubric result assessor does not match the commit evaluator".into(),
        ));
    }
    if hex::encode(events.result_event.pubkey()) != commit.roles.evaluator {
        return Err(WonError::ReferenceMismatch(
            "rubric result signer is not the commit evaluator".into(),
        ));
    }

    let DeliveryTerms::GitNostrV1(terms) = &condition.delivery;
    let DeliveryProof::GitNostrV1(proof) = &submission.delivery;
    if terms.repository != proof.repository {
        return Err(WonError::ReferenceMismatch(
            "submission repository does not match the condition".into(),
        ));
    }
    if result.assessment.criteria.len() != condition.rubrics.len()
        || result.rubrics.len() != condition.rubrics.len()
    {
        return Err(WonError::RubricMismatch(
            "rubric result criteria count does not match the condition".into(),
        ));
    }
    for rubric in &condition.rubrics {
        let criterion = result
            .assessment
            .criteria
            .iter()
            .find(|criterion| criterion.id == rubric.id)
            .ok_or_else(|| WonError::RubricMismatch(format!("missing criterion {}", rubric.id)))?;
        if criterion.authority != rubric.authority.to_rubric()
            || criterion.statement != rubric.criterion
        {
            return Err(WonError::RubricMismatch(format!(
                "criterion {} does not match the condition",
                rubric.id
            )));
        }
        let outcome = result
            .rubrics
            .iter()
            .find(|outcome| outcome.id == rubric.id)
            .ok_or_else(|| WonError::RubricMismatch(format!("missing outcome {}", rubric.id)))?;
        if outcome.authority != rubric.authority {
            return Err(WonError::RubricMismatch(format!(
                "outcome authority for {} does not match the condition",
                rubric.id
            )));
        }
    }
    Ok(())
}

pub fn resolve_ciphertext_document(
    commit: &Commit,
    artifacts: &dyn ArtifactStore,
) -> Result<Value, WonError> {
    match &commit.presigned_tx_set {
        PresignedTxSet::Inline { .. } => {
            serde_json::to_value(&commit.presigned_tx_set).map_err(|_| WonError::InvalidJson)
        }
        PresignedTxSet::External(reference) => {
            let bytes = retrieve(reference, artifacts)?;
            serde_json::from_slice(&bytes).map_err(|_| WonError::InvalidJson)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentState {
    Offered,
    Countersigned,
    Funded,
    Submitted,
    Evaluated(Verdict),
    Settled(SettlementRow),
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitmentEvent {
    Countersign,
    Fund,
    Submit,
    Evaluate(Verdict),
    Settle(SettlementRow),
    Expire,
}

impl CommitmentState {
    pub fn apply(self, event: CommitmentEvent) -> Result<Self, WonError> {
        use CommitmentEvent::*;
        use CommitmentState::*;
        match (self, event) {
            (Offered, Countersign) => Ok(Countersigned),
            (Countersigned, Fund) => Ok(Funded),
            (Funded, Submit) => Ok(Submitted),
            (Submitted, Evaluate(verdict)) => Ok(Evaluated(verdict)),
            (Evaluated(Verdict::Satisfied), Settle(SettlementRow::Satisfied)) => {
                Ok(Settled(SettlementRow::Satisfied))
            }
            (Evaluated(Verdict::Rejected), Settle(SettlementRow::Rejected)) => {
                Ok(Settled(SettlementRow::Rejected))
            }
            (Funded, Expire) | (Submitted, Expire) => Ok(Expired),
            (Expired, Settle(SettlementRow::Timeout)) => Ok(Settled(SettlementRow::Timeout)),
            _ => Err(WonError::settlement("invalid commitment transition")),
        }
    }
}
