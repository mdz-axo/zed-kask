use std::collections::BTreeMap;

use hkask_nostr_core::Event;
use hkask_nostr_signer::{SecretKey, sign_won_event};
use hkask_rubric::{
    Assignment, Authority, Criterion, CriterionClass, CriterionRationale, DecisionRationale,
    ExecutionMode, ExecutionPlan, ExecutionStage, Finding, ProducedBy, RubricAssessment, Scale,
    Verdict as RubricVerdict, compute_decision,
};
use hkask_won::*;
use nostr::prelude::Keys;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const NIP19_NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
const CREATED_AT: u64 = 1_700_000_000;

fn key() -> SecretKey {
    SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses")
}

fn nostr_keys() -> Keys {
    Keys::parse(NIP19_NSEC).expect("published nsec parses")
}

fn signer_pubkey() -> String {
    hex::encode(key().x_only_public_key())
}

fn escrow_pubkey(byte: u8) -> String {
    let secp = bitcoin::secp256k1::Secp256k1::new();
    let secret = bitcoin::secp256k1::SecretKey::from_slice(&[byte; 32]).expect("secret");
    let private = bitcoin::PrivateKey::new(secret, bitcoin::Network::Regtest);
    let compressed =
        bitcoin::key::CompressedPublicKey::from_private_key(&secp, &private).expect("compressed");
    hex::encode(bitcoin::key::PublicKey::from(compressed).to_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn condition() -> Condition {
    Condition {
        v: 1,
        relay_set: vec!["ws://127.0.0.1:43455".into()],
        delivery: DeliveryTerms::GitNostrV1(GitNostrDeliveryTerms {
            repository: format!("30617:{}:won-video-001", signer_pubkey()),
            base: Some("01".repeat(20)),
            path: ".".into(),
            visibility: DeliveryVisibility::Public,
        }),
        methodologies: vec![Methodology {
            id: "m1".into(),
            description: "Work through reviewable git commits".into(),
            checkability: Checkability::Machine,
            evidence: "git log base..head".into(),
        }],
        rubrics: vec![RubricCriterion {
            id: "r1".into(),
            criterion: "tests pass".into(),
            test_method: "cargo test".into(),
            threshold: "all true".into(),
            authority: RubricAuthority::Deterministic,
            evidence: "CI output".into(),
        }],
        commission: Commission {
            amount: 1_000,
            unit: "sat".into(),
            fee: Fee {
                amount: 100,
                payee: signer_pubkey(),
                payout_address: "bcrt1qthklh702txwafc72d2qtxv7ywt7sk0mfv7esk7".into(),
            },
            payout_address: "bcrt1q0ldfeupqc9k2eaffep7cm6yml3ct3jwtxdz4jv".into(),
            change_address: "bcrt1qgar7sarvmkenkrmljk5slz0cn7ec0jak76zrj7".into(),
            schedule: Schedule::Single,
            expiry: 1_767_225_600,
            evaluation_deadline: 1_767_268_800,
            refund_timelock: 1_767_312_000,
            settlement: SettlementDescriptor {
                profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
                network: Network::BitcoinRegtest,
                escrow_keys: EscrowKeys {
                    offeror: escrow_pubkey(5),
                    submitter: escrow_pubkey(6),
                    evaluator: escrow_pubkey(7),
                },
                escrow_total: 2_000,
                network_fee_cap: 100,
                evaluator: signer_pubkey(),
                human_arbiter: signer_pubkey(),
                trust: "2-of-3 multisig; no trustless escrow is claimed".into(),
            },
        },
    }
}

fn offer() -> Offer {
    Offer {
        v: 1,
        summary: "Produce the commissioned repository".into(),
        expires_at: 1_767_225_600,
    }
}

fn rubric_assessment() -> RubricAssessment {
    let criteria = vec![Criterion {
        id: "r1".into(),
        class: CriterionClass::Gate,
        statement: "tests pass".into(),
        authority: Authority::Deterministic,
        weight: 0,
        tier: None,
        scale: Scale::Binary,
        evidence_rule: "CI output".into(),
        verifiability_risks: Vec::new(),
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
        judgment_delta: None,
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

fn rubric_result() -> RubricResult {
    RubricResult {
        v: 1,
        verdict: Verdict::Satisfied,
        assessor: signer_pubkey(),
        submitter: signer_pubkey(),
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

fn submission() -> Submission {
    Submission {
        v: 1,
        delivery: DeliveryProof::GitNostrV1(GitNostrDeliveryProof {
            repository: format!("30617:{}:won-video-001", signer_pubkey()),
            commit: "01".repeat(20),
            state: None,
            bundle: None,
        }),
        notes: Some("repository contains all commissioned files".into()),
    }
}

fn escalation() -> Escalation {
    Escalation {
        v: 1,
        issue: Issue::VerdictContest,
        statement: "contesting the rubric result".into(),
        evidence_refs: vec!["ab".repeat(32)],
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

fn condition_ref(event: &Event) -> EventRef {
    EventRef {
        event_id: hex::encode(event.id()),
        coordinate: Some(format!("39101:{}:condition-1", signer_pubkey())),
        relay_hint: None,
        author_pubkey: Some(signer_pubkey()),
    }
}

fn offer_ref(event: &Event) -> EventRef {
    EventRef {
        event_id: hex::encode(event.id()),
        coordinate: Some(format!("39102:{}:offer-1", signer_pubkey())),
        relay_hint: None,
        author_pubkey: Some(signer_pubkey()),
    }
}

fn commit_ref(event: &Event) -> EventRef {
    EventRef {
        event_id: hex::encode(event.id()),
        coordinate: None,
        relay_hint: None,
        author_pubkey: Some(signer_pubkey()),
    }
}

fn commit_for(condition_event: &Event, offer_event: &Event) -> Commit {
    let signature = nostr_keys().sign_schnorr(condition_event.id());
    let signature_bytes: &[u8] = signature.as_ref();
    let countersignature = hex::encode(signature_bytes);
    Commit {
        v: 1,
        condition_hash: hex::encode(condition_event.id()),
        countersignatures: Countersignatures {
            submitter: countersignature.clone(),
            evaluator: countersignature,
        },
        roles: Roles {
            submitter: signer_pubkey(),
            evaluator: signer_pubkey(),
            human_arbiter: signer_pubkey(),
        },
        funding: Funding {
            profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
            r#ref: "ab".repeat(32),
            output: 0,
        },
        pinned_events: Some(PinnedEvents {
            condition: condition_event.to_json(),
            offer: offer_event.to_json(),
        }),
        archival_bundle: None,
        presigned_tx_set: PresignedTxSet::Inline {
            encoding: "nip44".into(),
            ciphertexts: vec![
                Ciphertext {
                    recipient: signer_pubkey(),
                    role: "submitter".into(),
                    ciphertext: "ciphertext".into(),
                },
                Ciphertext {
                    recipient: signer_pubkey(),
                    role: "evaluator".into(),
                    ciphertext: "ciphertext".into(),
                },
            ],
        },
    }
}

struct MapStore(BTreeMap<String, Vec<u8>>);

impl ArtifactStore for MapStore {
    fn fetch(&self, uri: &str) -> Result<Vec<u8>, ArtifactError> {
        self.0
            .get(uri)
            .cloned()
            .ok_or_else(|| ArtifactError::NotFound(uri.into()))
    }
}

#[test]
fn rubric_result_projects_the_stage_aware_worksheet() {
    let result = rubric_result();
    let worksheet = result.worksheet();
    assert_eq!(worksheet.stage, ExecutionStage::HumanManaged);
    assert!(
        worksheet.rows.iter().all(|row| row.finding.is_none()),
        "human-managed worksheets hide agent verdicts"
    );
}

#[test]
fn six_event_kinds_round_trip() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let commit = commit_for(&condition_event, &offer_event);
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let submission_event = sign(
        &encode_submission(
            &submission(),
            "submission-1",
            &offer_ref(&offer_event),
            &commit_ref(&commit_event),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("submission"),
    );
    let rubric_event = sign(
        &encode_rubric_result(
            &rubric_result(),
            &EventRef {
                event_id: hex::encode(submission_event.id()),
                coordinate: None,
                relay_hint: None,
                author_pubkey: Some(signer_pubkey()),
            },
            &condition_ref(&condition_event),
            &signer_pubkey(),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("rubric result"),
    );
    let escalation_event = sign(
        &encode_escalation(
            &escalation(),
            &condition_ref(&condition_event),
            &commit_ref(&commit_event),
            &[],
            &signer_pubkey(),
            &[signer_pubkey()],
        )
        .expect("escalation"),
    );

    assert!(matches!(
        decode_event(&condition_event)
            .expect("condition decodes")
            .event,
        WonEvent::Condition(_)
    ));
    assert!(matches!(
        decode_event(&offer_event).expect("offer decodes").event,
        WonEvent::Offer(_)
    ));
    assert!(matches!(
        decode_event(&commit_event).expect("commit decodes").event,
        WonEvent::Commit(_)
    ));
    assert!(matches!(
        decode_event(&submission_event)
            .expect("submission decodes")
            .event,
        WonEvent::Submission(_)
    ));
    assert!(matches!(
        decode_event(&rubric_event).expect("rubric decodes").event,
        WonEvent::RubricResult(_)
    ));
    assert!(matches!(
        decode_event(&escalation_event)
            .expect("escalation decodes")
            .event,
        WonEvent::Escalation(_)
    ));
}

#[test]
fn commitment_verifies_from_pinned_events() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let commit = commit_for(&condition_event, &offer_event);
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let verified = verify_commitment(&commit_event, &MapStore(BTreeMap::new())).expect("verifies");
    assert_eq!(verified.source, PinnedSource::PinnedEvents);
    assert_eq!(
        verified.condition_event_id,
        hex::encode(condition_event.id())
    );
    verify_countersignatures(condition_event.id(), &commit).expect("countersignatures");
}

#[test]
fn commitment_verifies_from_archival_bundle() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let mut commit = commit_for(&condition_event, &offer_event);
    let bundle = serde_json::to_vec(&vec![condition_event.to_json(), offer_event.to_json()])
        .expect("bundle");
    commit.pinned_events = None;
    commit.archival_bundle = Some(ExternalRef {
        uri: "bundle.json".into(),
        sha256: sha256_hex(&bundle),
    });
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let mut store = BTreeMap::new();
    store.insert("bundle.json".to_string(), bundle);
    let verified = verify_commitment(&commit_event, &MapStore(store)).expect("verifies");
    assert_eq!(verified.source, PinnedSource::ArchivalBundle);
}

#[test]
fn archival_bundle_hash_mismatch_fails_closed() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let mut commit = commit_for(&condition_event, &offer_event);
    commit.pinned_events = None;
    commit.archival_bundle = Some(ExternalRef {
        uri: "bundle.json".into(),
        sha256: "00".repeat(32),
    });
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let mut store = BTreeMap::new();
    store.insert("bundle.json".to_string(), b"not the bundle".to_vec());
    let error = verify_commitment(&commit_event, &MapStore(store)).expect_err("must fail");
    assert!(matches!(error, WonError::HashMismatch { .. }), "{error}");
}

#[test]
fn commitment_rejects_role_mismatch() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let mut commit = commit_for(&condition_event, &offer_event);
    commit.roles.evaluator = "44".repeat(32);
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let error = verify_commitment(&commit_event, &MapStore(BTreeMap::new()))
        .expect_err("role mismatch must fail");
    assert!(error.to_string().contains("evaluator"), "{error}");
}

#[test]
fn work_chain_rejects_repository_mismatch() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let commit = commit_for(&condition_event, &offer_event);
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let mut submission = submission();
    let DeliveryProof::GitNostrV1(proof) = &mut submission.delivery;
    proof.repository = format!("30617:{}:other-repo", signer_pubkey());
    let submission_event = sign(
        &encode_submission(
            &submission,
            "submission-1",
            &offer_ref(&offer_event),
            &commit_ref(&commit_event),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("submission"),
    );
    let rubric_event = sign(
        &encode_rubric_result(
            &rubric_result(),
            &EventRef {
                event_id: hex::encode(submission_event.id()),
                coordinate: None,
                relay_hint: None,
                author_pubkey: Some(signer_pubkey()),
            },
            &condition_ref(&condition_event),
            &signer_pubkey(),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("rubric"),
    );
    let error = verify_work_chain(&WorkChainEvents {
        condition_event: &condition_event,
        offer_event: &offer_event,
        commit_event: &commit_event,
        submission_event: &submission_event,
        result_event: &rubric_event,
    })
    .expect_err("repository mismatch must fail");
    assert!(error.to_string().contains("repository"), "{error}");
}

#[test]
fn work_chain_rejects_criteria_mismatch() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let commit = commit_for(&condition_event, &offer_event);
    let commit_event = sign(
        &encode_commit(
            &commit,
            &offer_ref(&offer_event),
            &condition_ref(&condition_event),
        )
        .expect("commit"),
    );
    let submission_event = sign(
        &encode_submission(
            &submission(),
            "submission-1",
            &offer_ref(&offer_event),
            &commit_ref(&commit_event),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("submission"),
    );
    let mut result = rubric_result();
    result.assessment.criteria[0].statement = "different criterion".into();
    let rubric_event = sign(
        &encode_rubric_result(
            &result,
            &EventRef {
                event_id: hex::encode(submission_event.id()),
                coordinate: None,
                relay_hint: None,
                author_pubkey: Some(signer_pubkey()),
            },
            &condition_ref(&condition_event),
            &signer_pubkey(),
            &signer_pubkey(),
            &signer_pubkey(),
        )
        .expect("rubric"),
    );
    let error = verify_work_chain(&WorkChainEvents {
        condition_event: &condition_event,
        offer_event: &offer_event,
        commit_event: &commit_event,
        submission_event: &submission_event,
        result_event: &rubric_event,
    })
    .expect_err("criteria mismatch must fail");
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[test]
fn commitment_lifecycle_rejects_invalid_transitions() {
    use CommitmentEvent::*;
    use CommitmentState::*;
    assert_eq!(
        Offered.apply(Countersign).expect("countersign"),
        Countersigned
    );
    assert_eq!(Countersigned.apply(Fund).expect("fund"), Funded);
    assert_eq!(Funded.apply(Submit).expect("submit"), Submitted);
    assert_eq!(
        Submitted
            .apply(Evaluate(Verdict::Satisfied))
            .expect("evaluate"),
        Evaluated(Verdict::Satisfied)
    );
    assert_eq!(
        Evaluated(Verdict::Satisfied)
            .apply(Settle(SettlementRow::Satisfied))
            .expect("settle"),
        Settled(SettlementRow::Satisfied)
    );
    assert!(Offered.apply(Fund).is_err());
    assert!(Funded.apply(Settle(SettlementRow::Satisfied)).is_err());
}

#[test]
fn content_matches_embedded_schemas() {
    let condition_event = sign(&encode_condition(&condition(), "condition-1").expect("condition"));
    let offer_event = sign(
        &encode_offer(
            &offer(),
            "offer-1",
            &condition_ref(&condition_event),
            &signer_pubkey(),
        )
        .expect("offer"),
    );
    let commit = commit_for(&condition_event, &offer_event);
    let cases = [
        (CONDITION, serde_json::to_value(condition()).unwrap()),
        (OFFER, serde_json::to_value(offer()).unwrap()),
        (COMMIT, serde_json::to_value(commit).unwrap()),
        (SUBMISSION, serde_json::to_value(submission()).unwrap()),
        (
            RUBRIC_RESULT,
            serde_json::to_value(rubric_result()).unwrap(),
        ),
        (ESCALATION, serde_json::to_value(escalation()).unwrap()),
    ];
    for (schema, instance) in cases {
        let schema: Value = serde_json::from_str(schema).expect("schema json");
        let validator = jsonschema::validator_for(&schema).expect("schema compiles");
        let errors: Vec<String> = validator
            .iter_errors(&instance)
            .map(|error| error.to_string())
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    }
}

#[test]
fn delivery_path_traversal_is_rejected() {
    let mut condition = condition();
    let DeliveryTerms::GitNostrV1(terms) = &mut condition.delivery;
    terms.path = "../secrets".into();
    let error = encode_condition(&condition, "condition-1").expect_err("traversal must fail");
    assert!(error.to_string().contains("delivery.path"), "{error}");
}

#[test]
fn schema_rejects_legacy_deliverables() {
    let mut value = serde_json::to_value(condition()).unwrap();
    value.as_object_mut().unwrap().remove("delivery");
    value["deliverables"] = json!([]);
    let schema: Value = serde_json::from_str(CONDITION).unwrap();
    let validator = jsonschema::validator_for(&schema).unwrap();
    assert!(!validator.is_valid(&value));
}

use proptest::prelude::*;

proptest! {
    #[test]
    fn event_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let text = String::from_utf8_lossy(&bytes);
        let _ = std::panic::catch_unwind(|| Event::from_json(text.as_ref()));
    }
}
