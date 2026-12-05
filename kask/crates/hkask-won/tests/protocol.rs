use hkask_nostr_core::Event;
use hkask_nostr_signer::{SecretKey, sign_event, sign_won_event};
use hkask_won::*;

const NIP19_NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
const NIP19_PUBKEY_HEX: &str = "7e7e9c42a91bfef19fa929e5fda1b72e0ebc1a4c1141673e2794234d86addf4e";
const CREATED_AT: u64 = 1_700_000_000;

fn signer_pubkey() -> String {
    NIP19_PUBKEY_HEX.to_string()
}

fn key() -> SecretKey {
    SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses")
}

fn rubric() -> RubricRef {
    RubricRef {
        pack_id: "architecture".into(),
        version: "1.0.0".into(),
        digest: "ab".repeat(32),
    }
}

fn criteria() -> Vec<Criterion> {
    vec![
        Criterion {
            id: "g1".into(),
            class: CriterionClass::Gate,
            statement: "all invariant tests pass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "CI report".into(),
        },
        Criterion {
            id: "d1".into(),
            class: CriterionClass::Disqualifier,
            statement: "no hard-coded test bypass".into(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: "diff scan".into(),
        },
        Criterion {
            id: "q1".into(),
            class: CriterionClass::Quality,
            statement: "the patch preserves the architecture".into(),
            authority: Authority::NamedHuman,
            weight: 1,
            tier: Some(QualityTier::Mandatory),
            scale: Scale::Binary,
            evidence_rule: "architect review".into(),
        },
        Criterion {
            id: "q2".into(),
            class: CriterionClass::Quality,
            statement: "the explanation is clear".into(),
            authority: Authority::PinnedAiJudge,
            weight: 1,
            tier: Some(QualityTier::Optional),
            scale: Scale::Anchored02,
            evidence_rule: "pinned judge report".into(),
        },
    ]
}

fn offer() -> WorkOffer {
    WorkOffer {
        offer_id: "offer-1".into(),
        requester: Participant {
            pubkey: signer_pubkey(),
            kind: ParticipantKind::Human,
            controller_pubkey: None,
        },
        task: "Repair the relay invariant violation".into(),
        conditions: ConditionsOfSatisfaction {
            criteria: criteria(),
            threshold: Some(0.75),
            human_closure_required: true,
        },
        rubric: rubric(),
        created_at: CREATED_AT,
        expires_at: Some(CREATED_AT + 86_400),
    }
}

fn submission(offer_event_id: &str) -> WorkSubmission {
    WorkSubmission {
        submission_id: "submission-1".into(),
        offer_ref: EventRef {
            event_id: offer_event_id.into(),
            coordinate: Some(format!(
                "{}:{}:{}",
                hkask_nostr_core::KIND_WON_OFFER,
                signer_pubkey(),
                "offer-1"
            )),
            relay_hint: None,
        },
        submitter: Participant {
            pubkey: signer_pubkey(),
            kind: ParticipantKind::Agent,
            controller_pubkey: None,
        },
        artifacts: vec![ArtifactRef {
            uri: "https://example.com/patch.diff".into(),
            sha256: "cd".repeat(32),
            media_type: Some("text/x-diff".into()),
        }],
        declared_assumptions: vec!["the relay uses the documented config".into()],
        created_at: CREATED_AT + 10,
    }
}

fn finding(
    criterion: &Criterion,
    verdict: Verdict,
    assessor: &str,
    produced_by: ProducedBy,
    confirmed_by: Option<&str>,
    evidence: &[&str],
) -> Finding {
    Finding {
        criterion_id: criterion.id.clone(),
        verdict,
        authority: criterion.authority,
        assessor: assessor.into(),
        produced_by,
        confirmed_by: confirmed_by.map(str::to_string),
        evidence_refs: evidence.iter().map(|item| (*item).to_string()).collect(),
        note: format!("{} assessed as {:?}", criterion.id, verdict),
        rating: (criterion.authority == Authority::PinnedAiJudge).then_some(2.0),
    }
}

fn rationale_for(finding: &Finding) -> CriterionRationale {
    CriterionRationale {
        criterion_id: finding.criterion_id.clone(),
        verdict: finding.verdict,
        authority: finding.authority,
        assessor: finding.assessor.clone(),
        evidence_refs: finding.evidence_refs.clone(),
        explanation: format!("{} explanation", finding.criterion_id),
        revision_guidance: if finding.verdict == Verdict::Pass {
            String::new()
        } else {
            format!("revise {}", finding.criterion_id)
        },
        reinforcement_guidance: if finding.verdict == Verdict::Pass {
            format!("repeat {} evidence", finding.criterion_id)
        } else {
            String::new()
        },
    }
}

fn human_mediated_assessment(
    offer: &WorkOffer,
    offer_event_id: &str,
    submission: &WorkSubmission,
    submission_event_id: &str,
) -> ConditionOfWorkAssessment {
    let criteria = criteria();
    let findings = vec![
        finding(
            &criteria[0],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
            &["ci-log"],
        ),
        finding(
            &criteria[1],
            Verdict::Pass,
            "ci",
            ProducedBy::Agent,
            Some("alice"),
            &["diff-scan"],
        ),
        finding(
            &criteria[2],
            Verdict::Pass,
            "alice",
            ProducedBy::Human,
            Some("alice"),
            &["architect-review"],
        ),
        finding(
            &criteria[3],
            Verdict::Pass,
            "judge-1",
            ProducedBy::Agent,
            Some("alice"),
            &["judge-report"],
        ),
    ];
    ConditionOfWorkAssessment {
        assessment_id: "assessment-1".into(),
        hypothesis: "The submission satisfies the frozen conditions of satisfaction under architecture@1.0.0."
            .into(),
        offer_ref: EventRef {
            event_id: offer_event_id.into(),
            coordinate: submission.offer_ref.coordinate.clone(),
            relay_hint: None,
        },
        submission_ref: EventRef {
            event_id: submission_event_id.into(),
            coordinate: None,
            relay_hint: None,
        },
        submitter: submission.submitter.clone(),
        subject_digest: submission.subject_digest(),
        rubric: offer.rubric.clone(),
        criteria,
        execution: ExecutionPlan {
            stage: ExecutionStage::HumanMediated,
            reviewer: Some("alice".into()),
            assignments: vec![
                Assignment {
                    criterion_id: "g1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::Automatic,
                    assignee: "ci".into(),
                },
                Assignment {
                    criterion_id: "d1".into(),
                    authority: Authority::Deterministic,
                    mode: ExecutionMode::Automatic,
                    assignee: "ci".into(),
                },
                Assignment {
                    criterion_id: "q1".into(),
                    authority: Authority::NamedHuman,
                    mode: ExecutionMode::HumanRecorded,
                    assignee: "alice".into(),
                },
                Assignment {
                    criterion_id: "q2".into(),
                    authority: Authority::PinnedAiJudge,
                    mode: ExecutionMode::Proposed,
                    assignee: "judge-1".into(),
                },
            ],
            transitions: vec![],
        },
        findings: findings.clone(),
        decision: DecisionReceipt {
            status: DecisionStatus::ReadyForHumanReview,
            blocks_acceptance: false,
            human_closure_required: true,
            quality_score: Some(1.0),
            threshold: Some(0.75),
        },
        rationale: DecisionRationale {
            criterion_rationales: findings.iter().map(rationale_for).collect(),
            blocking_reasons: vec![],
            revision_guidance: vec![],
            future_work_guidance: vec!["keep the evidence bundle".into()],
            confidence_basis: "all required conditions established".into(),
            residual_unknowns: vec![],
            declared_assumptions: vec![],
            advisory_flags: vec![],
            dispute_path: "human review".into(),
        },
        assessor: Participant {
            pubkey: signer_pubkey(),
            kind: ParticipantKind::Human,
            controller_pubkey: None,
        },
        limitations: vec!["fixture only; no real artifact bytes read".into()],
        created_at: CREATED_AT + 20,
    }
}

fn sign(unsigned: &UnsignedWonEvent) -> Event {
    sign_won_event(
        &key(),
        unsigned.kind,
        CREATED_AT,
        unsigned.tags.clone(),
        &unsigned.content,
    )
    .expect("WoN event signs")
}

#[test]
fn offer_submission_assessment_round_trip_and_chain() {
    let offer = offer();
    let offer_event = sign(&encode_offer(&offer).expect("offer encodes"));
    let offer_decoded = decode_event(&offer_event).expect("offer decodes");
    assert_eq!(offer_decoded.event, DecodedWonEvent::Offer(offer.clone()));
    let offer_event_id = hex::encode(offer_event.id());

    let submission = submission(&offer_event_id);
    let submission_event = sign(&encode_submission(&submission).expect("submission encodes"));
    let submission_decoded = decode_event(&submission_event).expect("submission decodes");
    assert_eq!(
        submission_decoded.event,
        DecodedWonEvent::Submission(submission.clone())
    );
    let submission_event_id = hex::encode(submission_event.id());

    let assessment =
        human_mediated_assessment(&offer, &offer_event_id, &submission, &submission_event_id);
    let assessment_event = sign(&encode_assessment(&assessment).expect("assessment encodes"));
    assert!(
        assessment_event.content().len() > 4_000,
        "the fixture must exercise the WoN DM size path beyond the ordinary 4,000-character DM cap"
    );
    assert!(assessment_event.content().len() <= hkask_nostr_core::MAX_WON_CONTENT_BYTES);
    let assessment_decoded = decode_event(&assessment_event).expect("assessment decodes");
    assert_eq!(
        assessment_decoded.event,
        DecodedWonEvent::Assessment(assessment.clone())
    );

    validate_chain(
        &offer,
        &offer_event_id,
        &submission,
        &submission_event_id,
        &assessment,
    )
    .expect("chain validates");

    // The signed assessment is the DM payload: verify it after "decryption".
    let dm_content = assessment_event.to_json();
    let from_dm = decode_event_json(&dm_content).expect("signed DM payload verifies");
    assert_eq!(from_dm.event, DecodedWonEvent::Assessment(assessment));
}

#[test]
fn automated_stage_defers_named_human_and_blocks() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let mut assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    assessment.execution.stage = ExecutionStage::AutomatedAgenticVerification;
    assessment.execution.reviewer = None;
    assessment.execution.assignments = vec![
        Assignment {
            criterion_id: "g1".into(),
            authority: Authority::Deterministic,
            mode: ExecutionMode::Automatic,
            assignee: "ci".into(),
        },
        Assignment {
            criterion_id: "d1".into(),
            authority: Authority::Deterministic,
            mode: ExecutionMode::Automatic,
            assignee: "ci".into(),
        },
        Assignment {
            criterion_id: "q1".into(),
            authority: Authority::NamedHuman,
            mode: ExecutionMode::Deferred,
            assignee: "alice".into(),
        },
        Assignment {
            criterion_id: "q2".into(),
            authority: Authority::PinnedAiJudge,
            mode: ExecutionMode::Automatic,
            assignee: "judge-1".into(),
        },
    ];
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Agent;
        finding.confirmed_by = None;
        if finding.criterion_id == "q1" {
            finding.verdict = Verdict::Unknown;
            finding.evidence_refs.clear();
            finding.note = "deferred to named human".into();
        }
    }
    assessment.decision = DecisionReceipt {
        status: DecisionStatus::RequiredConditionNotEstablished,
        blocks_acceptance: true,
        human_closure_required: true,
        quality_score: Some(0.0),
        threshold: Some(0.75),
    };
    assessment.rationale.criterion_rationales =
        assessment.findings.iter().map(rationale_for).collect();
    assessment.rationale.blocking_reasons = vec!["q1 not established".into()];
    assessment.rationale.revision_guidance = vec!["route to named human".into()];
    assessment.rationale.future_work_guidance.clear();
    assessment.rationale.confidence_basis.clear();

    validate_assessment(&assessment).expect("automated deferral is valid");

    assessment.findings[2].verdict = Verdict::Pass;
    assessment.findings[2].evidence_refs = vec!["fabricated".into()];
    let error = validate_assessment(&assessment).expect_err("agent cannot establish q1");
    assert!(matches!(error, WonError::ExecutionStage(_)), "{error}");
}

#[test]
fn human_managed_rejects_agent_findings() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let mut assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    assessment.execution.stage = ExecutionStage::HumanManaged;
    for assignment in &mut assessment.execution.assignments {
        assignment.mode = ExecutionMode::HumanRecorded;
    }
    for finding in &mut assessment.findings {
        finding.produced_by = ProducedBy::Human;
        finding.confirmed_by = Some("alice".into());
    }
    validate_assessment(&assessment).expect("human-managed run is valid");

    assessment.findings[3].produced_by = ProducedBy::Agent;
    let error = validate_assessment(&assessment).expect_err("agent finding rejected");
    assert!(matches!(error, WonError::ExecutionStage(_)), "{error}");
}

#[test]
fn decision_mismatch_is_rejected() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let mut assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    assessment.findings[1].verdict = Verdict::Fail;
    let error = validate_assessment(&assessment).expect_err("decision must be recomputed");
    assert!(matches!(error, WonError::DecisionMismatch(_)), "{error}");
}

#[test]
fn chain_rejects_tampered_submission() {
    let offer = offer();
    let offer_event = sign(&encode_offer(&offer).expect("offer encodes"));
    let offer_event_id = hex::encode(offer_event.id());
    let submission = submission(&offer_event_id);
    let submission_event = sign(&encode_submission(&submission).expect("submission encodes"));
    let submission_event_id = hex::encode(submission_event.id());
    let assessment =
        human_mediated_assessment(&offer, &offer_event_id, &submission, &submission_event_id);

    let mut tampered = submission;
    tampered.artifacts[0].uri = "https://example.com/other.diff".into();
    let error = validate_chain(
        &offer,
        &offer_event_id,
        &tampered,
        &submission_event_id,
        &assessment,
    )
    .expect_err("subject digest binds the submission");
    assert!(matches!(error, WonError::ReferenceMismatch(_)), "{error}");
}

#[test]
fn authority_substitution_is_rejected() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let mut assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    assessment.findings[2].authority = Authority::Deterministic;
    let error = validate_assessment(&assessment).expect_err("authority is pinned");
    assert!(matches!(error, WonError::InvalidField { .. }), "{error}");
}

#[test]
fn execution_stage_cannot_deescalate() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let mut assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    assessment.execution.transitions = vec![StageTransition {
        from: ExecutionStage::HumanManaged,
        to: ExecutionStage::HumanMediated,
        reason: "attempted de-escalation".into(),
        actor: "system".into(),
        created_at: CREATED_AT + 30,
    }];
    let error = validate_assessment(&assessment).expect_err("de-escalation refused");
    assert!(matches!(error, WonError::ExecutionStage(_)), "{error}");
}

#[test]
fn assessment_draft_computes_the_decision_and_validates_the_chain() {
    let offer = offer();
    let offer_event = sign(&encode_offer(&offer).expect("offer encodes"));
    let offer_event_id = hex::encode(offer_event.id());
    let submission = submission(&offer_event_id);
    let submission_event = sign(&encode_submission(&submission).expect("submission encodes"));
    let submission_event_id = hex::encode(submission_event.id());
    let expected =
        human_mediated_assessment(&offer, &offer_event_id, &submission, &submission_event_id);

    let built = AssessmentDraft::new(
        expected.assessment_id.clone(),
        offer,
        offer_event_id,
        submission,
        submission_event_id,
        expected.assessor.clone(),
        expected.execution.clone(),
        expected.rationale.clone(),
        expected.limitations.clone(),
        expected.created_at,
    )
    .with_findings(expected.findings.clone())
    .finalize(expected.hypothesis.clone())
    .expect("draft finalizes");

    assert_eq!(built, expected);
}

#[test]
fn assessment_draft_rejects_missing_findings() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let expected =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    let error = AssessmentDraft::new(
        expected.assessment_id.clone(),
        offer,
        "44".repeat(32),
        submission,
        "55".repeat(32),
        expected.assessor.clone(),
        expected.execution.clone(),
        expected.rationale.clone(),
        expected.limitations.clone(),
        expected.created_at,
    )
    .finalize(expected.hypothesis)
    .expect_err("missing findings must fail");
    assert!(matches!(error, WonError::InvalidField { .. }), "{error}");
}

#[test]
fn worksheet_projection_matches_the_assessment_stage() {
    let offer = offer();
    let submission = submission(&"44".repeat(32));
    let assessment =
        human_mediated_assessment(&offer, &"44".repeat(32), &submission, &"55".repeat(32));
    let worksheet = assessment.worksheet();
    assert_eq!(worksheet.stage, ExecutionStage::HumanMediated);
    assert!(
        worksheet.rows.iter().all(|row| row.finding.is_some()),
        "human-mediated worksheets show proposed findings"
    );
}

#[test]
fn decode_rejects_signer_who_is_not_the_named_participant() {
    let mut offer = offer();
    offer.requester.pubkey = "11".repeat(32);
    let event = sign(&encode_offer(&offer).expect("offer encodes"));
    let error = decode_event(&event).expect_err("signer must be the requester");
    assert!(matches!(error, WonError::ReferenceMismatch(_)), "{error}");
}

#[test]
fn decode_rejects_non_won_kind() {
    let event = sign_event(&key(), 1, CREATED_AT, "hello").expect("note signs");
    let error = decode_event(&event).expect_err("kind 1 is not WoN");
    assert!(matches!(error, WonError::WrongKind { .. }), "{error}");
}
