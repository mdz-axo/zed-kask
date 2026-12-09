//! Editor-side WoN adapter: signing and NIP-17 delivery.
//!
//! The protocol semantics live in `hkask-won`. This module is the thin
//! editor-process binding that holds the key and the native approval surface.
//! It never exposes DM to MCP or Steer, and it never bypasses the operator's
//! approval for a DM.

use gpui::AsyncApp;
use hkask_nostr_core::Event;
use hkask_nostr_signer::SecretKey;
use hkask_won::{RubricResult, UnsignedWonEvent, VerifiedWonEvent, decode_event_json};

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

/// Human-readable approval summary for a WoN Rubric Result.
pub fn assessment_summary(result: &RubricResult) -> String {
    format!(
        "Verdict: {:?}\nDecision: {:?} (blocks acceptance: {})\nExecution stage: {:?}\nAssessor: {}\nSubmitter: {}\nRubrics: {}\nLimitations: {}",
        result.verdict,
        result.assessment.decision.status,
        result.assessment.decision.blocks_acceptance,
        result.assessment.execution.stage,
        result.assessor,
        result.submitter,
        result.rubrics.len(),
        result.assessment.limitations.join("; ")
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

/// Test-only builders for signed WoN events. Shared by the `won` and
/// `nostr_dm` test modules so both exercise the same real signing/codec path.
#[cfg(test)]
pub(crate) mod test_fixtures {
    use hkask_nostr_signer::SecretKey;
    use hkask_won::{
        EventRef, Evidence, EvidenceKind, Offer, Outcome, RubricAuthority, RubricOutcome,
        RubricResult, Verdict, encode_offer, encode_rubric_result,
    };
    use nostr_sdk::prelude::{Keys, ToBech32};

    pub(crate) fn signer() -> SecretKey {
        let keys = Keys::generate();
        let nsec = keys
            .secret_key()
            .to_bech32()
            .expect("generated nsec bech32");
        SecretKey::from_nsec(&nsec).expect("generated nsec parses")
    }

    pub(crate) fn pubkey_hex(key: &SecretKey) -> String {
        hex::encode(key.x_only_public_key())
    }

    fn rubric_assessment() -> hkask_rubric::RubricAssessment {
        use hkask_rubric::{
            Assignment, Authority, Criterion, CriterionClass, CriterionRationale,
            DecisionRationale, ExecutionMode, ExecutionPlan, ExecutionStage, Finding, ProducedBy,
            RubricAssessment, Scale, Verdict as RubricVerdict, compute_decision,
        };

        let criteria = vec![Criterion {
            id: "r1".into(),
            class: CriterionClass::Gate,
            statement: "tests pass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "CI output".into(),
        }];
        let findings = vec![Finding {
            criterion_id: "r1".into(),
            verdict: RubricVerdict::Pass,
            authority: Authority::Deterministic,
            assessor: "evaluator".into(),
            produced_by: ProducedBy::Human,
            confirmed_by: Some("evaluator".into()),
            evidence_refs: vec!["git-commit".into()],
            note: "tests pass".into(),
            rating: None,
        }];
        let decision = compute_decision(&criteria, &findings, None);
        let rationale = DecisionRationale {
            criterion_rationales: vec![CriterionRationale {
                criterion_id: "r1".into(),
                verdict: RubricVerdict::Pass,
                authority: Authority::Deterministic,
                assessor: "evaluator".into(),
                evidence_refs: vec!["git-commit".into()],
                explanation: "tests pass".into(),
                revision_guidance: String::new(),
                reinforcement_guidance: "keep the tests".into(),
            }],
            blocking_reasons: vec![],
            revision_guidance: vec![],
            future_work_guidance: vec!["keep the evidence".into()],
            confidence_basis: "deterministic gate passed".into(),
            residual_unknowns: vec![],
            declared_assumptions: vec![],
            advisory_flags: vec![],
            dispute_path: "human review".into(),
        };
        RubricAssessment {
            criteria,
            execution: ExecutionPlan {
                stage: ExecutionStage::HumanManaged,
                reviewer: Some("evaluator".into()),
                assignments: vec![Assignment {
                    criterion_id: "r1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::HumanRecorded,
                    assignee: "evaluator".into(),
                }],
                transitions: vec![],
            },
            findings,
            decision,
            rationale,
            limitations: vec!["fixture only; no repository bytes read".into()],
        }
    }

    pub(crate) fn rubric_result(assessor: &str, submitter: &str) -> RubricResult {
        RubricResult {
            v: 1,
            verdict: Verdict::Satisfied,
            assessor: assessor.into(),
            submitter: submitter.into(),
            rubrics: vec![RubricOutcome {
                id: "r1".into(),
                outcome: Outcome::Pass,
                authority: RubricAuthority::Deterministic,
                evidence: vec![Evidence {
                    kind: EvidenceKind::GitCommit,
                    value: "01".repeat(20),
                }],
            }],
            assessment: rubric_assessment(),
            notes: Some("verified at the pinned commit".into()),
        }
    }

    pub(crate) fn signed_rubric_event(
        signer: &SecretKey,
        result: &RubricResult,
        submitter_pubkey: &str,
    ) -> String {
        let submission_ref = EventRef {
            event_id: "11".repeat(32),
            coordinate: None,
            relay_hint: None,
            author_pubkey: Some(submitter_pubkey.into()),
        };
        let condition_ref = EventRef {
            event_id: "22".repeat(32),
            coordinate: Some(format!("39101:{}:condition-1", pubkey_hex(signer))),
            relay_hint: None,
            author_pubkey: Some(pubkey_hex(signer)),
        };
        let unsigned = encode_rubric_result(
            result,
            &submission_ref,
            &condition_ref,
            submitter_pubkey,
            &"33".repeat(32),
            &"44".repeat(32),
        )
        .expect("rubric result encodes");
        hkask_nostr_signer::sign_won_event(
            signer,
            unsigned.kind,
            1_700_000_000,
            unsigned.tags,
            &unsigned.content,
        )
        .expect("WoN event signs")
        .to_json()
    }

    pub(crate) fn signed_offer_event(signer: &SecretKey) -> String {
        let signer_hex = pubkey_hex(signer);
        let condition_ref = EventRef {
            event_id: "ab".repeat(32),
            coordinate: Some(format!("39101:{signer_hex}:condition-1")),
            relay_hint: None,
            author_pubkey: Some(signer_hex.clone()),
        };
        let offer = Offer {
            v: 1,
            summary: "test offer".into(),
            expires_at: 1_767_225_600,
        };
        let unsigned =
            encode_offer(&offer, "offer-1", &condition_ref, &signer_hex).expect("offer encodes");
        hkask_nostr_signer::sign_won_event(
            signer,
            unsigned.kind,
            1_700_000_000,
            unsigned.tags,
            &unsigned.content,
        )
        .expect("WoN event signs")
        .to_json()
    }
}

#[cfg(test)]
mod tests {
    use super::test_fixtures::{pubkey_hex, rubric_result, signed_rubric_event, signer};
    use super::*;

    #[test]
    fn sign_unsigned_event_round_trips_through_verify_assessment_event() {
        let assessor = signer();
        let submitter = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let submission_ref = hkask_won::EventRef {
            event_id: "11".repeat(32),
            coordinate: None,
            relay_hint: None,
            author_pubkey: Some(pubkey_hex(&submitter)),
        };
        let condition_ref = hkask_won::EventRef {
            event_id: "22".repeat(32),
            coordinate: Some(format!("39101:{}:condition-1", pubkey_hex(&assessor))),
            relay_hint: None,
            author_pubkey: Some(pubkey_hex(&assessor)),
        };
        let unsigned = hkask_won::encode_rubric_result(
            &result,
            &submission_ref,
            &condition_ref,
            &pubkey_hex(&submitter),
            &"33".repeat(32),
            &"44".repeat(32),
        )
        .expect("rubric result encodes");

        let event = sign_unsigned_event(&assessor, &unsigned, 1_700_000_000)
            .expect("editor signing path accepts the assessor key");
        let verified = verify_assessment_event(&event.to_json()).expect("assessment verifies");

        assert_eq!(verified.author_pubkey, pubkey_hex(&assessor));
        assert!(matches!(
            verified.event,
            hkask_won::WonEvent::RubricResult(decoded) if decoded == result
        ));
    }

    #[test]
    fn assessment_summary_names_verdict_assessor_and_submitter() {
        let assessor = signer();
        let submitter = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));

        let summary = assessment_summary(&result);

        assert!(summary.contains("Verdict: Satisfied"), "{summary}");
        assert!(
            summary.contains(&format!("Assessor: {}", pubkey_hex(&assessor))),
            "{summary}"
        );
        assert!(
            summary.contains(&format!("Submitter: {}", pubkey_hex(&submitter))),
            "{summary}"
        );
        assert!(summary.contains("Rubrics: 1"), "{summary}");
    }

    #[test]
    fn signed_rubric_event_fixture_verifies_through_the_assessment_path() {
        let assessor = signer();
        let submitter = signer();
        let result = rubric_result(&pubkey_hex(&assessor), &pubkey_hex(&submitter));
        let json = signed_rubric_event(&assessor, &result, &pubkey_hex(&submitter));

        let verified = verify_assessment_event(&json).expect("fixture verifies");
        assert_eq!(verified.author_pubkey, pubkey_hex(&assessor));
    }
}
