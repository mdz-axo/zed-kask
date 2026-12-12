//! Structural and cross-field validation for the six WoN content objects.

use hkask_rubric::Verdict as RubricVerdict;

use crate::error::WonError;
use crate::types::*;

pub(crate) fn is_lower_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) fn is_compressed_pubkey(value: &str) -> bool {
    value.len() == 66
        && (value.starts_with("02") || value.starts_with("03"))
        && is_lower_hex(value, 66)
}

pub(crate) fn is_repo_coordinate(value: &str) -> bool {
    let mut parts = value.splitn(3, ':');
    matches!(parts.next(), Some("30617"))
        && parts.next().is_some_and(|pubkey| is_lower_hex(pubkey, 64))
        && parts
            .next()
            .is_some_and(|id| !id.is_empty() && !id.contains(':'))
}

pub(crate) fn is_commit_id(value: &str) -> bool {
    is_lower_hex(value, 40)
}

fn nonblank(value: &str) -> bool {
    !value.trim().is_empty()
}

fn validate_external_ref(reference: &ExternalRef, field: &'static str) -> Result<(), WonError> {
    if !nonblank(&reference.uri) {
        return Err(WonError::field(field, "uri must not be blank"));
    }
    if !is_lower_hex(&reference.sha256, 64) {
        return Err(WonError::field(field, "sha256 must be 64 lowercase hex"));
    }
    Ok(())
}

fn validate_delivery_terms(delivery: &DeliveryTerms) -> Result<(), WonError> {
    match delivery {
        DeliveryTerms::GitNostrV1(terms) => {
            if !is_repo_coordinate(&terms.repository) {
                return Err(WonError::field(
                    "delivery.repository",
                    "expected 30617:<64 lowercase hex>:<repo-id>",
                ));
            }
            if let Some(base) = &terms.base
                && !is_commit_id(base)
            {
                return Err(WonError::field(
                    "delivery.base",
                    "expected 40 lowercase hex",
                ));
            }
            if !nonblank(&terms.path) {
                return Err(WonError::field("delivery.path", "must not be blank"));
            }
            if terms.path.starts_with('/')
                || terms.path.starts_with('\\')
                || terms
                    .path
                    .split(['/', '\\'])
                    .any(|component| component == "..")
            {
                return Err(WonError::field(
                    "delivery.path",
                    "must be repository-relative and contain no '..'",
                ));
            }
            Ok(())
        }
    }
}

fn validate_delivery_proof(delivery: &DeliveryProof) -> Result<(), WonError> {
    match delivery {
        DeliveryProof::GitNostrV1(proof) => {
            if !is_repo_coordinate(&proof.repository) {
                return Err(WonError::field(
                    "delivery.repository",
                    "expected 30617:<64 lowercase hex>:<repo-id>",
                ));
            }
            if !is_commit_id(&proof.commit) {
                return Err(WonError::field(
                    "delivery.commit",
                    "expected 40 lowercase hex",
                ));
            }
            if let Some(state) = &proof.state
                && !is_lower_hex(state, 64)
            {
                return Err(WonError::field(
                    "delivery.state",
                    "expected 64 lowercase hex",
                ));
            }
            if let Some(bundle) = &proof.bundle {
                validate_external_ref(bundle, "delivery.bundle")?;
            }
            Ok(())
        }
    }
}

pub(crate) fn validate_condition(condition: &Condition) -> Result<(), WonError> {
    if condition.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    if condition.relay_set.is_empty() || condition.relay_set.iter().any(|r| !nonblank(r)) {
        return Err(WonError::field("relay_set", "must name at least one relay"));
    }
    validate_delivery_terms(&condition.delivery)?;
    if condition.methodologies.is_empty() {
        return Err(WonError::field("methodologies", "must not be empty"));
    }
    let mut methodology_ids = std::collections::BTreeSet::new();
    for methodology in &condition.methodologies {
        if !nonblank(&methodology.id)
            || !nonblank(&methodology.description)
            || !nonblank(&methodology.evidence)
        {
            return Err(WonError::field(
                "methodologies",
                "id, description, and evidence must not be blank",
            ));
        }
        if !methodology_ids.insert(&methodology.id) {
            return Err(WonError::field("methodologies", "duplicate id"));
        }
    }
    if condition.rubrics.is_empty() {
        return Err(WonError::field("rubrics", "must not be empty"));
    }
    let mut rubric_ids = std::collections::BTreeSet::new();
    for rubric in &condition.rubrics {
        if !nonblank(&rubric.id)
            || !nonblank(&rubric.criterion)
            || !nonblank(&rubric.test_method)
            || !nonblank(&rubric.threshold)
            || !nonblank(&rubric.evidence)
        {
            return Err(WonError::field("rubrics", "fields must not be blank"));
        }
        if !rubric_ids.insert(&rubric.id) {
            return Err(WonError::field("rubrics", "duplicate id"));
        }
    }
    validate_commission(&condition.commission)
}

fn validate_commission(commission: &Commission) -> Result<(), WonError> {
    if commission.unit != "sat" {
        return Err(WonError::field("commission.unit", "expected sat"));
    }
    if !nonblank(&commission.payout_address) || !nonblank(&commission.change_address) {
        return Err(WonError::field(
            "commission",
            "payout and change addresses must not be blank",
        ));
    }
    if !is_lower_hex(&commission.fee.payee, 64) || !nonblank(&commission.fee.payout_address) {
        return Err(WonError::field(
            "commission.fee",
            "invalid payee or address",
        ));
    }
    if commission.settlement.profile != SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1 {
        return Err(WonError::field(
            "commission.settlement.profile",
            "unsupported profile",
        ));
    }
    if !is_compressed_pubkey(&commission.settlement.escrow_keys.offeror)
        || !is_compressed_pubkey(&commission.settlement.escrow_keys.submitter)
        || !is_compressed_pubkey(&commission.settlement.escrow_keys.evaluator)
    {
        return Err(WonError::field(
            "commission.settlement.escrow_keys",
            "expected compressed secp256k1 keys",
        ));
    }
    if commission.settlement.escrow_keys.offeror == commission.settlement.escrow_keys.submitter
        || commission.settlement.escrow_keys.offeror == commission.settlement.escrow_keys.evaluator
        || commission.settlement.escrow_keys.submitter
            == commission.settlement.escrow_keys.evaluator
    {
        return Err(WonError::field(
            "commission.settlement.escrow_keys",
            "offeror, submitter, and evaluator keys must be distinct",
        ));
    }
    if !is_lower_hex(&commission.settlement.evaluator, 64)
        || !is_lower_hex(&commission.settlement.human_arbiter, 64)
    {
        return Err(WonError::field(
            "commission.settlement",
            "evaluator and human_arbiter must be 64 lowercase hex",
        ));
    }
    if !nonblank(&commission.settlement.trust) {
        return Err(WonError::field(
            "commission.settlement.trust",
            "must not be blank",
        ));
    }
    if commission.refund_timelock < 500_000_000
        || commission.refund_timelock > u32::MAX as u64
        || commission.refund_timelock <= commission.expiry
        || commission.refund_timelock <= commission.evaluation_deadline
    {
        return Err(WonError::field(
            "commission.refund_timelock",
            "must be a timestamp later than expiry and evaluation_deadline",
        ));
    }
    if commission.settlement.network_fee_cap == 0 {
        return Err(WonError::field(
            "commission.settlement.network_fee_cap",
            "must be positive",
        ));
    }
    let required = commission
        .amount
        .checked_add(commission.fee.amount)
        .ok_or_else(|| WonError::field("commission", "amount overflow"))?;
    if commission.settlement.escrow_total < required {
        return Err(WonError::field(
            "commission.settlement.escrow_total",
            "must cover amount plus fee",
        ));
    }
    Ok(())
}

pub(crate) fn validate_offer(offer: &Offer) -> Result<(), WonError> {
    if offer.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    if !nonblank(&offer.summary) {
        return Err(WonError::field("summary", "must not be blank"));
    }
    if offer.expires_at == 0 {
        return Err(WonError::field("expires_at", "must be positive"));
    }
    Ok(())
}

pub(crate) fn validate_commit(commit: &Commit) -> Result<(), WonError> {
    if commit.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    if !is_lower_hex(&commit.condition_hash, 64) {
        return Err(WonError::field(
            "condition_hash",
            "expected 64 lowercase hex",
        ));
    }
    if !is_lower_hex(&commit.countersignatures.submitter, 128)
        || !is_lower_hex(&commit.countersignatures.evaluator, 128)
    {
        return Err(WonError::field(
            "countersignatures",
            "expected 64-byte signatures",
        ));
    }
    if !is_lower_hex(&commit.roles.submitter, 64)
        || !is_lower_hex(&commit.roles.evaluator, 64)
        || !is_lower_hex(&commit.roles.human_arbiter, 64)
    {
        return Err(WonError::field("roles", "expected 64 lowercase hex"));
    }
    if commit.funding.profile != SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1
        || !is_lower_hex(&commit.funding.r#ref, 64)
    {
        return Err(WonError::field("funding", "invalid profile or ref"));
    }
    match (&commit.pinned_events, &commit.archival_bundle) {
        (Some(pinned), None) => {
            if !nonblank(&pinned.condition) || !nonblank(&pinned.offer) {
                return Err(WonError::field("pinned_events", "must not be blank"));
            }
        }
        (None, Some(bundle)) => validate_external_ref(bundle, "archival_bundle")?,
        _ => {
            return Err(WonError::field(
                "pinned_events",
                "exactly one of pinned_events or archival_bundle is required",
            ));
        }
    }
    match &commit.presigned_tx_set {
        PresignedTxSet::Inline {
            encoding,
            ciphertexts,
        } => {
            if encoding != "nip44" || ciphertexts.is_empty() {
                return Err(WonError::field(
                    "presigned_tx_set",
                    "expected nip44 ciphertexts",
                ));
            }
            for entry in ciphertexts {
                if !is_lower_hex(&entry.recipient, 64)
                    || !nonblank(&entry.ciphertext)
                    || !["submitter", "evaluator", "human_arbiter"].contains(&entry.role.as_str())
                {
                    return Err(WonError::field(
                        "presigned_tx_set.ciphertexts",
                        "invalid recipient, role, or ciphertext",
                    ));
                }
            }
        }
        PresignedTxSet::External(reference) => {
            validate_external_ref(reference, "presigned_tx_set")?;
        }
    }
    Ok(())
}

pub(crate) fn validate_submission(submission: &Submission) -> Result<(), WonError> {
    if submission.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    validate_delivery_proof(&submission.delivery)
}

pub(crate) fn validate_rubric_result(result: &RubricResult) -> Result<(), WonError> {
    if result.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    if !is_lower_hex(&result.assessor, 64) || !is_lower_hex(&result.submitter, 64) {
        return Err(WonError::field(
            "assessor",
            "assessor and submitter must be 64 lowercase hex",
        ));
    }
    if result.rubrics.is_empty() {
        return Err(WonError::field("rubrics", "must not be empty"));
    }
    hkask_rubric::validate_assessment(&result.assessment)?;
    if !result.assessment.decision.human_closure_required {
        return Err(WonError::field(
            "assessment.decision.human_closure_required",
            "must be true",
        ));
    }
    let expected_verdict = if result.assessment.decision.blocks_acceptance {
        Verdict::Rejected
    } else {
        Verdict::Satisfied
    };
    if result.verdict != expected_verdict {
        return Err(WonError::DecisionMismatch(
            "verdict does not match the rubric decision".into(),
        ));
    }
    for outcome in &result.rubrics {
        let criterion = result
            .assessment
            .criteria
            .iter()
            .find(|criterion| criterion.id == outcome.id)
            .ok_or_else(|| WonError::RubricMismatch(format!("unknown criterion {}", outcome.id)))?;
        let finding = result
            .assessment
            .findings
            .iter()
            .find(|finding| finding.criterion_id == outcome.id)
            .ok_or_else(|| WonError::RubricMismatch(format!("missing finding {}", outcome.id)))?;
        let expected_outcome = match finding.verdict {
            RubricVerdict::Pass => Outcome::Pass,
            RubricVerdict::Fail => Outcome::Fail,
            RubricVerdict::Unknown => {
                return Err(WonError::RubricMismatch(format!(
                    "criterion {} is not established",
                    outcome.id
                )));
            }
        };
        if outcome.outcome != expected_outcome {
            return Err(WonError::RubricMismatch(format!(
                "outcome mismatch for {}",
                outcome.id
            )));
        }
        if outcome.authority.to_rubric() != criterion.authority
            || finding.authority != criterion.authority
        {
            return Err(WonError::RubricMismatch(format!(
                "authority mismatch for {}",
                outcome.id
            )));
        }
        for evidence in &outcome.evidence {
            let valid = match evidence.kind {
                EvidenceKind::Sha256 => is_lower_hex(&evidence.value, 64),
                EvidenceKind::GitCommit | EvidenceKind::GitTree => is_commit_id(&evidence.value),
                EvidenceKind::Nip34Event => is_lower_hex(&evidence.value, 64),
            };
            if !valid {
                return Err(WonError::field(
                    "rubrics.evidence",
                    "value does not match its kind",
                ));
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_escalation(escalation: &Escalation) -> Result<(), WonError> {
    if escalation.v != WON_VERSION {
        return Err(WonError::field("v", "expected 1"));
    }
    if !nonblank(&escalation.statement) {
        return Err(WonError::field("statement", "must not be blank"));
    }
    if escalation
        .evidence_refs
        .iter()
        .any(|reference| !is_lower_hex(reference, 64))
    {
        return Err(WonError::field(
            "evidence_refs",
            "expected 64 lowercase hex",
        ));
    }
    Ok(())
}
