#![forbid(unsafe_code)]
//! WoN interoperability harness A.
//!
//! Generates a complete local scenario for the ratified micro-NIP (signed
//! NIP-01 events, NIP-34 repository events, per-recipient NIP-44 ciphertexts,
//! regtest P2WSH 2-of-3 PSBTs and final settlement transactions) and verifies
//! it by driving the production `hkask-won` codec. No network, no real sats.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use bitcoin::absolute::LockTime;
use bitcoin::address::{Address, KnownHrp};
use bitcoin::blockdata::script::Builder;
use bitcoin::ecdsa::Signature as EcdsaSignature;
use bitcoin::hashes::Hash;
use bitcoin::key::{CompressedPublicKey, PrivateKey, PublicKey as BtcPublicKey};
use bitcoin::opcodes::all::{OP_CHECKMULTISIG, OP_PUSHNUM_2, OP_PUSHNUM_3};
use bitcoin::psbt::Psbt;
use bitcoin::secp256k1::{Message, Secp256k1, SecretKey as BtcSecretKey};
use bitcoin::sighash::{EcdsaSighashType, SighashCache};
use bitcoin::transaction::Version as BtcVersion;
use bitcoin::{
    Amount, Network, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Txid, Witness,
};
use hkask_git_nostr::{
    ConnectionVisibility, GitNostrConfig, RepoAnnouncementInput, RepoStateInput,
    build_repo_announcement, build_repo_state,
};
use hkask_nostr_core::Event;
use hkask_nostr_signer::{SecretKey as SignerKey, sign_nip34_git, sign_won_event};
use hkask_rubric::{
    Assignment, Authority, Criterion, CriterionClass, CriterionRationale, DecisionRationale,
    ExecutionMode, ExecutionPlan, ExecutionStage, Finding, ProducedBy, RubricAssessment, Scale,
    Verdict as RubricVerdict, compute_decision,
};
use hkask_won::*;
use nostr::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const ESCROW_TOTAL: u64 = 1_000_000;
const AMOUNT: u64 = 250_000;
const FEE: u64 = 25_000;
const NETWORK_FEE: u64 = 1_000;
const EXPIRY: u64 = 1_767_225_600;
const EVAL_DEADLINE: u64 = 1_767_268_800;
const REFUND_TIMELOCK: u64 = 1_767_312_000;
const CREATED_AT: u64 = 1_767_139_200;
const RELAY: &str = "ws://127.0.0.1:43455";
const REPO_ID: &str = "won-video-001";
const BASE_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const HEAD_COMMIT: &str = "89abcdef0123456789abcdef0123456789abcdef";

pub fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let dir = PathBuf::from(args.next().unwrap_or_else(|| "scenario".to_string()));
    match command.as_str() {
        "generate" => generate(&dir),
        "verify" => verify(&dir),
        "verify-micro-nip" => verify_micro_nip(&dir),
        "redact-keys" => redact_keys(&dir),
        _ => bail!(
            "usage: won-interop-a <generate|verify|redact-keys> <scenario-dir> | verify-micro-nip <micro-nip.md>"
        ),
    }
}

fn nostr_keys(byte: u8) -> Keys {
    let mut bytes = [0u8; 32];
    bytes[31] = byte;
    Keys::parse(&hex::encode(bytes)).expect("deterministic nostr key")
}

fn signer_key(keys: &Keys) -> SignerKey {
    let nsec = keys.secret_key().to_bech32().expect("nsec");
    SignerKey::from_nsec(&nsec).expect("signer key")
}

fn btc_secret(byte: u8) -> BtcSecretKey {
    let mut bytes = [0u8; 32];
    bytes[31] = byte;
    BtcSecretKey::from_slice(&bytes).expect("deterministic bitcoin key")
}

fn btc_public(secp: &Secp256k1<bitcoin::secp256k1::All>, sk: &BtcSecretKey) -> BtcPublicKey {
    let private = PrivateKey::new(*sk, Network::Regtest);
    BtcPublicKey::from_private_key(secp, &private)
}

fn payout_address(sk: &BtcSecretKey) -> Address {
    let secp = Secp256k1::new();
    let private = PrivateKey::new(*sk, Network::Regtest);
    let compressed =
        CompressedPublicKey::from_private_key(&secp, &private).expect("compressed payout key");
    Address::p2wpkh(&compressed, KnownHrp::Regtest)
}

fn write_json(dir: &Path, name: &str, value: &Value) -> Result<()> {
    let path = dir.join(name);
    fs::write(&path, serde_json::to_vec_pretty(value)?)
        .with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn write_text(dir: &Path, name: &str, text: &str) -> Result<()> {
    let path = dir.join(name);
    fs::write(&path, text).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn write_bytes(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let path = dir.join(name);
    fs::write(&path, bytes).with_context(|| format!("write {}", path.display()))?;
    Ok(())
}

fn read_json(dir: &Path, name: &str) -> Result<Value> {
    let path = dir.join(name);
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn read_event(dir: &Path, name: &str) -> Result<Event> {
    let path = dir.join(name);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    Event::from_json(&text).with_context(|| format!("parse {}", path.display()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn nostr_sig_hex(signature: &nostr::event::Signature) -> String {
    let bytes: &[u8] = signature.as_ref();
    hex::encode(bytes)
}

fn tag(parts: Vec<String>) -> Tag {
    Tag::parse(parts).expect("non-empty tag")
}

fn multisig_script(pubkeys: &[BtcPublicKey]) -> (ScriptBuf, Vec<BtcPublicKey>) {
    let mut sorted = pubkeys.to_vec();
    sorted.sort_by_key(|key| key.to_bytes());
    let mut builder = Builder::new().push_opcode(OP_PUSHNUM_2);
    for key in &sorted {
        builder = builder.push_key(key);
    }
    let script = builder
        .push_opcode(OP_PUSHNUM_3)
        .push_opcode(OP_CHECKMULTISIG)
        .into_script();
    (script, sorted)
}

fn funding_transaction(script: &ScriptBuf) -> Transaction {
    Transaction {
        version: BtcVersion::TWO,
        lock_time: LockTime::ZERO,
        input: vec![TxIn {
            previous_output: OutPoint {
                txid: Txid::all_zeros(),
                vout: 0xffff_ffff,
            },
            script_sig: ScriptBuf::new(),
            sequence: Sequence::MAX,
            witness: Witness::new(),
        }],
        output: vec![TxOut {
            value: Amount::from_sat(ESCROW_TOTAL),
            script_pubkey: script.to_p2wsh(),
        }],
    }
}

struct PayoutAddresses {
    offeror: Address,
    submitter: Address,
    evaluator: Address,
}

fn settlement_transaction(
    outpoint: OutPoint,
    row: &str,
    addresses: &PayoutAddresses,
) -> Transaction {
    let timeout = row == "timeout";
    let mut tx = Transaction {
        version: BtcVersion::TWO,
        lock_time: if timeout {
            LockTime::from_consensus(REFUND_TIMELOCK as u32)
        } else {
            LockTime::ZERO
        },
        input: vec![TxIn {
            previous_output: outpoint,
            script_sig: ScriptBuf::new(),
            sequence: if timeout {
                Sequence::ENABLE_LOCKTIME_NO_RBF
            } else {
                Sequence::MAX
            },
            witness: Witness::new(),
        }],
        output: Vec::new(),
    };
    match row {
        "satisfied" => {
            tx.output.push(TxOut {
                value: Amount::from_sat(AMOUNT),
                script_pubkey: addresses.submitter.script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(FEE),
                script_pubkey: addresses.evaluator.script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - AMOUNT - FEE - NETWORK_FEE),
                script_pubkey: addresses.offeror.script_pubkey(),
            });
        }
        "rejected" => {
            tx.output.push(TxOut {
                value: Amount::from_sat(FEE),
                script_pubkey: addresses.evaluator.script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - FEE - NETWORK_FEE),
                script_pubkey: addresses.offeror.script_pubkey(),
            });
        }
        "timeout" => {
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - NETWORK_FEE),
                script_pubkey: addresses.offeror.script_pubkey(),
            });
        }
        _ => panic!("unknown row"),
    }
    tx
}

fn make_psbt(funding: &Transaction, witness_script: &ScriptBuf, tx: Transaction) -> Result<Psbt> {
    let mut psbt = Psbt::from_unsigned_tx(tx)?;
    psbt.inputs[0].witness_utxo = Some(funding.output[0].clone());
    psbt.inputs[0].non_witness_utxo = Some(funding.clone());
    psbt.inputs[0].witness_script = Some(witness_script.clone());
    Ok(psbt)
}

fn sign_psbt(psbt: &mut Psbt, sk: &BtcSecretKey, witness_script: &ScriptBuf) -> Result<()> {
    let secp = Secp256k1::new();
    let private = PrivateKey::new(*sk, Network::Regtest);
    let pubkey = BtcPublicKey::from_private_key(&secp, &private);
    let mut cache = SighashCache::new(&psbt.unsigned_tx);
    let sighash = cache.p2wsh_signature_hash(
        0,
        witness_script,
        Amount::from_sat(ESCROW_TOTAL),
        EcdsaSighashType::All,
    )?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let signature = secp.sign_ecdsa(&msg, sk);
    psbt.inputs[0].partial_sigs.insert(
        pubkey,
        EcdsaSignature {
            signature,
            sighash_type: EcdsaSighashType::All,
        },
    );
    Ok(())
}

fn finalize_psbt(psbt: &Psbt, witness_script: &ScriptBuf, signers: &[BtcPublicKey]) -> Transaction {
    let mut tx = psbt.unsigned_tx.clone();
    let mut witness = Witness::new();
    witness.push(Vec::<u8>::new());
    for signer in signers {
        let signature = psbt.inputs[0]
            .partial_sigs
            .get(signer)
            .expect("required partial signature");
        witness.push(signature.to_vec());
    }
    witness.push(witness_script.as_bytes());
    tx.input[0].witness = witness;
    tx
}

fn sorted_pair(pair: &[BtcPublicKey; 2]) -> Vec<BtcPublicKey> {
    let mut pair = pair.to_vec();
    pair.sort_by_key(|key| key.to_bytes());
    pair
}

fn tx_hex(tx: &Transaction) -> String {
    hex::encode(bitcoin::consensus::encode::serialize(tx))
}

fn psbt_b64(psbt: &Psbt) -> String {
    base64::engine::general_purpose::STANDARD.encode(psbt.serialize())
}

#[derive(Clone, Copy, Default)]
pub struct ScenarioOptions {
    pub archival_bundle: bool,
    pub external_txset: bool,
    pub legacy_p_tag_roles: bool,
    pub wrong_network_address: bool,
    pub wrong_network: bool,
    pub bad_address: bool,
    pub missing_partial_signature: bool,
    pub wrong_signer_pair: bool,
}

fn rubric_assessment(
    criteria: &[RubricCriterion],
    evaluator: &str,
    rejected: bool,
) -> RubricAssessment {
    let criteria: Vec<Criterion> = criteria
        .iter()
        .map(|rubric| Criterion {
            id: rubric.id.clone(),
            class: CriterionClass::Gate,
            statement: rubric.criterion.clone(),
            authority: Authority::Deterministic,
            weight: 0,
            tier: None,
            scale: Scale::Binary,
            evidence_rule: rubric.evidence.clone(),
            verifiability_risks: Vec::new(),
        })
        .collect();
    let verdict = if rejected {
        RubricVerdict::Fail
    } else {
        RubricVerdict::Pass
    };
    let findings: Vec<Finding> = criteria
        .iter()
        .map(|criterion| Finding {
            criterion_id: criterion.id.clone(),
            verdict,
            authority: Authority::Deterministic,
            assessor: evaluator.into(),
            produced_by: ProducedBy::Human,
            confirmed_by: Some(evaluator.into()),
            evidence_refs: vec![HEAD_COMMIT.into()],
            note: if rejected {
                "criterion failed".into()
            } else {
                "criterion verified".into()
            },
            rating: None,
            judgment_delta: None,
        })
        .collect();
    let decision = compute_decision(&criteria, &findings, None);
    let rationale = DecisionRationale {
        criterion_rationales: criteria
            .iter()
            .map(|criterion| CriterionRationale {
                criterion_id: criterion.id.clone(),
                verdict,
                authority: Authority::Deterministic,
                assessor: evaluator.into(),
                evidence_refs: vec![HEAD_COMMIT.into()],
                explanation: "probe output matches".into(),
                revision_guidance: if rejected {
                    "revise the deliverable".into()
                } else {
                    String::new()
                },
                reinforcement_guidance: if rejected {
                    String::new()
                } else {
                    "keep the probe".into()
                },
            })
            .collect(),
        blocking_reasons: if rejected {
            vec!["deterministic gate failed".into()]
        } else {
            vec![]
        },
        revision_guidance: if rejected {
            vec!["revise the deliverable".into()]
        } else {
            vec![]
        },
        future_work_guidance: if rejected {
            vec![]
        } else {
            vec!["retain evidence".into()]
        },
        confidence_basis: if rejected {
            String::new()
        } else {
            "deterministic gate passed".into()
        },
        residual_unknowns: vec![],
        declared_assumptions: vec![],
        advisory_flags: vec![],
        dispute_path: "human review".into(),
    };
    RubricAssessment {
        criteria,
        execution: ExecutionPlan {
            stage: ExecutionStage::HumanManaged,
            reviewer: Some(evaluator.into()),
            assignments: vec![Assignment {
                criterion_id: "r1".into(),
                authority: Authority::Deterministic,
                mode: ExecutionMode::HumanRecorded,
                assignee: evaluator.into(),
            }],
            transitions: vec![],
        },
        findings,
        decision,
        rationale,
        limitations: vec!["synthetic scenario; no repository bytes read".into()],
    }
}

fn rubric_result(
    criteria: &[RubricCriterion],
    evaluator: &str,
    submitter: &str,
    rejected: bool,
) -> RubricResult {
    let assessment = rubric_assessment(criteria, evaluator, rejected);
    RubricResult {
        v: 1,
        verdict: if rejected {
            Verdict::Rejected
        } else {
            Verdict::Satisfied
        },
        assessor: evaluator.into(),
        submitter: submitter.into(),
        rubrics: criteria
            .iter()
            .map(|rubric| RubricOutcome {
                id: rubric.id.clone(),
                outcome: if rejected {
                    Outcome::Fail
                } else {
                    Outcome::Pass
                },
                authority: RubricAuthority::Deterministic,
                evidence: vec![Evidence {
                    kind: EvidenceKind::GitCommit,
                    value: HEAD_COMMIT.into(),
                }],
            })
            .collect(),
        assessment,
        notes: Some(if rejected {
            "Duration outside the declared window".into()
        } else {
            "Duration, resolution, and caption track verified".into()
        }),
    }
}

fn nip34_events(offeror: &Keys, submitter: &Keys) -> Result<(Event, Event)> {
    let config = GitNostrConfig {
        local_relay_url: Some(RELAY.into()),
        public_relays: Vec::new(),
        private_relays: Vec::new(),
    };
    let announcement = build_repo_announcement(
        RepoAnnouncementInput {
            repo_id: REPO_ID.into(),
            visibility: ConnectionVisibility::Private,
            name: Some("WoN video commission".into()),
            description: Some("Synthetic repository for WoN interop".into()),
            clone_urls: vec!["https://example.invalid/won-video-001.git".into()],
            web_urls: Vec::new(),
            relays_override: Vec::new(),
            earliest_unique_commit: Some(BASE_COMMIT.into()),
            maintainers: vec![submitter.public_key().to_hex()],
            upstream_fork: None,
            hashtags: vec!["won".into()],
        },
        &config,
    )?;
    let announcement_event = sign_nip34_git(
        &signer_key(offeror),
        announcement.kind,
        CREATED_AT,
        announcement.tags,
        &announcement.content,
    )?;
    let state = build_repo_state(
        RepoStateInput {
            repo_id: REPO_ID.into(),
            visibility: ConnectionVisibility::Private,
            refs: vec![("refs/heads/main".into(), HEAD_COMMIT.into())],
            head_branch: Some("main".into()),
            relays_override: Vec::new(),
        },
        &config,
    )?;
    let state_event = sign_nip34_git(
        &signer_key(offeror),
        state.kind,
        CREATED_AT + 1,
        state.tags,
        &state.content,
    )?;
    Ok((announcement_event, state_event))
}

pub fn generate(dir: &Path) -> Result<()> {
    generate_with_options(dir, ScenarioOptions::default())
}

pub fn generate_with_options(dir: &Path, options: ScenarioOptions) -> Result<()> {
    fs::create_dir_all(dir)?;
    let offeror = nostr_keys(1);
    let submitter = nostr_keys(2);
    let evaluator = nostr_keys(3);
    let arbiter = nostr_keys(4);
    let escrow_offeror = btc_secret(5);
    let escrow_submitter = btc_secret(6);
    let escrow_evaluator = btc_secret(7);

    let secp = Secp256k1::new();
    let escrow_pubkeys = [
        btc_public(&secp, &escrow_offeror),
        btc_public(&secp, &escrow_submitter),
        btc_public(&secp, &escrow_evaluator),
    ];
    let (witness_script, sorted_pubkeys) = multisig_script(&escrow_pubkeys);
    let funding = funding_transaction(&witness_script);
    let funding_txid = funding.compute_txid();
    let outpoint = OutPoint {
        txid: funding_txid,
        vout: 0,
    };
    let addresses = PayoutAddresses {
        offeror: payout_address(&escrow_offeror),
        submitter: payout_address(&escrow_submitter),
        evaluator: payout_address(&escrow_evaluator),
    };
    let (repo_announcement, repo_state) = nip34_events(&offeror, &submitter)?;

    let mut condition = Condition {
        v: 1,
        relay_set: vec![RELAY.into()],
        delivery: DeliveryTerms::GitNostrV1(GitNostrDeliveryTerms {
            repository: format!("30617:{}:{REPO_ID}", offeror.public_key().to_hex()),
            base: Some(BASE_COMMIT.into()),
            path: ".".into(),
            visibility: DeliveryVisibility::Private,
        }),
        methodologies: vec![Methodology {
            id: "m1".into(),
            description: "Work through reviewable git commits".into(),
            checkability: Checkability::Machine,
            evidence: "git log base..head".into(),
        }],
        rubrics: vec![RubricCriterion {
            id: "r1".into(),
            criterion: "Duration 85-95s, 1080p, captions present".into(),
            test_method: "ffprobe and caption-track inspection".into(),
            threshold: "all true".into(),
            authority: RubricAuthority::Deterministic,
            evidence: "probe output".into(),
        }],
        commission: Commission {
            amount: AMOUNT,
            unit: "sat".into(),
            fee: Fee {
                amount: FEE,
                payee: evaluator.public_key().to_hex(),
                payout_address: addresses.evaluator.to_string(),
            },
            payout_address: addresses.submitter.to_string(),
            change_address: addresses.offeror.to_string(),
            schedule: Schedule::Single,
            expiry: EXPIRY,
            evaluation_deadline: EVAL_DEADLINE,
            refund_timelock: REFUND_TIMELOCK,
            settlement: SettlementDescriptor {
                profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
                network: hkask_won::Network::BitcoinRegtest,
                escrow_keys: EscrowKeys {
                    offeror: hex::encode(escrow_pubkeys[0].to_bytes()),
                    submitter: hex::encode(escrow_pubkeys[1].to_bytes()),
                    evaluator: hex::encode(escrow_pubkeys[2].to_bytes()),
                },
                escrow_total: ESCROW_TOTAL,
                network_fee_cap: NETWORK_FEE,
                evaluator: evaluator.public_key().to_hex(),
                human_arbiter: arbiter.public_key().to_hex(),
                trust: "2-of-3 multisig; evaluator co-signs only the exact payout rows; no trustless escrow is claimed".into(),
            },
        },
    };
    if options.wrong_network_address {
        condition.commission.payout_address = "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4".into();
    }
    if options.wrong_network {
        condition.commission.settlement.network = hkask_won::Network::BitcoinMainnet;
    }
    if options.bad_address {
        condition.commission.payout_address = "not-an-address".into();
    }
    let condition_unsigned = encode_condition(&condition, "won-video-001")?;
    let condition_event = sign_won_event(
        &signer_key(&offeror),
        condition_unsigned.kind,
        CREATED_AT,
        condition_unsigned.tags,
        &condition_unsigned.content,
    )?;
    let condition_ref = EventRef {
        event_id: hex::encode(condition_event.id()),
        coordinate: Some(format!(
            "39101:{}:won-video-001",
            offeror.public_key().to_hex()
        )),
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(offeror.public_key().to_hex()),
    };

    let offer = Offer {
        v: 1,
        summary: "Produce a 90-second captioned video from supplied footage".into(),
        expires_at: EXPIRY,
    };
    let offer_unsigned = encode_offer(
        &offer,
        "won-video-001-offer",
        &condition_ref,
        &offeror.public_key().to_hex(),
    )?;
    let offer_event = sign_won_event(
        &signer_key(&offeror),
        offer_unsigned.kind,
        CREATED_AT + 60,
        offer_unsigned.tags,
        &offer_unsigned.content,
    )?;
    let offer_ref = EventRef {
        event_id: hex::encode(offer_event.id()),
        coordinate: Some(format!(
            "39102:{}:won-video-001-offer",
            offeror.public_key().to_hex()
        )),
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(offeror.public_key().to_hex()),
    };

    let mut psbt_satisfied = make_psbt(
        &funding,
        &witness_script,
        settlement_transaction(outpoint, "satisfied", &addresses),
    )?;
    sign_psbt(&mut psbt_satisfied, &escrow_evaluator, &witness_script)?;
    sign_psbt(&mut psbt_satisfied, &escrow_offeror, &witness_script)?;
    let mut psbt_satisfied_presigned = psbt_satisfied.clone();
    if options.missing_partial_signature {
        psbt_satisfied_presigned.inputs[0]
            .partial_sigs
            .remove(&btc_public(&secp, &escrow_evaluator));
    }

    let mut psbt_rejected = make_psbt(
        &funding,
        &witness_script,
        settlement_transaction(outpoint, "rejected", &addresses),
    )?;
    sign_psbt(&mut psbt_rejected, &escrow_evaluator, &witness_script)?;

    let mut psbt_timeout = make_psbt(
        &funding,
        &witness_script,
        settlement_transaction(outpoint, "timeout", &addresses),
    )?;
    sign_psbt(&mut psbt_timeout, &escrow_submitter, &witness_script)?;

    let txset_plaintext = json!({
        "v": 1,
        "profile": "2-of-3-presigned-v1",
        "satisfied": psbt_b64(&psbt_satisfied_presigned),
        "rejected": psbt_b64(&psbt_rejected),
        "timeout_refund": psbt_b64(&psbt_timeout)
    })
    .to_string();

    let mut ciphertexts = Vec::new();
    for (role, recipient) in [
        ("submitter", &submitter),
        ("evaluator", &evaluator),
        ("human_arbiter", &arbiter),
    ] {
        let ciphertext = nip44::encrypt(
            offeror.secret_key(),
            &recipient.public_key(),
            &txset_plaintext,
            nip44::Version::V2,
        )?;
        ciphertexts.push(json!({
            "recipient": recipient.public_key().to_hex(),
            "role": role,
            "ciphertext": ciphertext
        }));
    }
    let ciphertext_document = json!({
        "v": 1,
        "encoding": "nip44",
        "ciphertexts": ciphertexts
    });
    let presigned_tx_set = if options.external_txset {
        let bytes = serde_json::to_vec(&ciphertext_document)?;
        write_bytes(dir, "presigned-tx-set.json", &bytes)?;
        PresignedTxSet::External(ExternalRef {
            uri: "presigned-tx-set.json".into(),
            sha256: sha256_hex(&bytes),
        })
    } else {
        PresignedTxSet::Inline {
            encoding: "nip44".into(),
            ciphertexts: serde_json::from_value(ciphertext_document["ciphertexts"].clone())?,
        }
    };

    let submitter_countersign = submitter.sign_schnorr(condition_event.id());
    let evaluator_countersign = evaluator.sign_schnorr(condition_event.id());
    let mut commit = Commit {
        v: 1,
        condition_hash: hex::encode(condition_event.id()),
        countersignatures: Countersignatures {
            submitter: nostr_sig_hex(&submitter_countersign),
            evaluator: nostr_sig_hex(&evaluator_countersign),
        },
        roles: Roles {
            submitter: submitter.public_key().to_hex(),
            evaluator: evaluator.public_key().to_hex(),
            human_arbiter: arbiter.public_key().to_hex(),
        },
        funding: Funding {
            profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
            r#ref: funding_txid.to_string(),
            output: 0,
        },
        pinned_events: Some(PinnedEvents {
            condition: condition_event.to_json(),
            offer: offer_event.to_json(),
        }),
        archival_bundle: None,
        presigned_tx_set,
    };
    if options.archival_bundle {
        let bundle = json!([condition_event.to_json(), offer_event.to_json()]);
        let bytes = serde_json::to_vec(&bundle)?;
        write_bytes(dir, "archival-bundle.json", &bytes)?;
        commit.pinned_events = None;
        commit.archival_bundle = Some(ExternalRef {
            uri: "archival-bundle.json".into(),
            sha256: sha256_hex(&bytes),
        });
    }
    let mut commit_unsigned = encode_commit(&commit, &offer_ref, &condition_ref)?;
    if options.legacy_p_tag_roles {
        let roles = ["submitter", "evaluator", "human_arbiter"];
        let mut index = 0;
        for tag in &mut commit_unsigned.tags {
            if tag.first().map(String::as_str) == Some("p") {
                tag.push(String::new());
                tag.push(roles[index].into());
                index += 1;
            }
        }
    }
    let commit_event = sign_won_event(
        &signer_key(&offeror),
        commit_unsigned.kind,
        CREATED_AT + 120,
        commit_unsigned.tags,
        &commit_unsigned.content,
    )?;
    let commit_ref = EventRef {
        event_id: hex::encode(commit_event.id()),
        coordinate: None,
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(offeror.public_key().to_hex()),
    };

    let submission = Submission {
        v: 1,
        delivery: DeliveryProof::GitNostrV1(GitNostrDeliveryProof {
            repository: format!("30617:{}:{REPO_ID}", offeror.public_key().to_hex()),
            commit: HEAD_COMMIT.into(),
            state: Some(hex::encode(repo_state.id())),
            bundle: None,
        }),
        notes: Some(
            "The repository contains the video, captions, project file, and asset list.".into(),
        ),
    };
    let submission_unsigned = encode_submission(
        &submission,
        "won-video-001-submission-v1",
        &offer_ref,
        &commit_ref,
        &offeror.public_key().to_hex(),
        &evaluator.public_key().to_hex(),
    )?;
    let submission_event = sign_won_event(
        &signer_key(&submitter),
        submission_unsigned.kind,
        CREATED_AT + 180,
        submission_unsigned.tags,
        &submission_unsigned.content,
    )?;
    let submission_ref = EventRef {
        event_id: hex::encode(submission_event.id()),
        coordinate: None,
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(submitter.public_key().to_hex()),
    };

    let rubric = rubric_result(
        &condition.rubrics,
        &evaluator.public_key().to_hex(),
        &submitter.public_key().to_hex(),
        false,
    );
    let rubric_unsigned = encode_rubric_result(
        &rubric,
        &submission_ref,
        &condition_ref,
        &submitter.public_key().to_hex(),
        &offeror.public_key().to_hex(),
        &arbiter.public_key().to_hex(),
    )?;
    let rubric_event = sign_won_event(
        &signer_key(&evaluator),
        rubric_unsigned.kind,
        CREATED_AT + 240,
        rubric_unsigned.tags,
        &rubric_unsigned.content,
    )?;
    let rubric_ref = EventRef {
        event_id: hex::encode(rubric_event.id()),
        coordinate: None,
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(evaluator.public_key().to_hex()),
    };

    let rejected = rubric_result(
        &condition.rubrics,
        &evaluator.public_key().to_hex(),
        &submitter.public_key().to_hex(),
        true,
    );
    let rejected_unsigned = encode_rubric_result(
        &rejected,
        &submission_ref,
        &condition_ref,
        &submitter.public_key().to_hex(),
        &offeror.public_key().to_hex(),
        &arbiter.public_key().to_hex(),
    )?;
    let rubric_rejected = sign_won_event(
        &signer_key(&evaluator),
        rejected_unsigned.kind,
        CREATED_AT + 260,
        rejected_unsigned.tags,
        &rejected_unsigned.content,
    )?;

    let escalation = Escalation {
        v: 1,
        issue: Issue::VerdictContest,
        statement: "Contesting the rubric result for review".into(),
        evidence_refs: vec![hex::encode(rubric_event.id())],
    };
    let escalation_unsigned = encode_escalation(
        &escalation,
        &condition_ref,
        &commit_ref,
        &[submission_ref, rubric_ref],
        &arbiter.public_key().to_hex(),
        &[],
    )?;
    let escalation_event = sign_won_event(
        &signer_key(&submitter),
        escalation_unsigned.kind,
        CREATED_AT + 300,
        escalation_unsigned.tags,
        &escalation_unsigned.content,
    )?;

    let review_record = EventBuilder::new(
        Kind::from_u16(1),
        json!({"v": 1, "review": "Evidence reviewed; no second verdict.", "escalation": hex::encode(escalation_event.id())}).to_string(),
    )
    .tags([
        tag(vec!["e".into(), hex::encode(escalation_event.id()), RELAY.into(), submitter.public_key().to_hex()]),
        tag(vec!["p".into(), submitter.public_key().to_hex()]),
        tag(vec!["p".into(), offeror.public_key().to_hex()]),
        tag(vec!["p".into(), evaluator.public_key().to_hex()]),
    ])
    .custom_created_at(Timestamp::from_secs(CREATED_AT + 360))
    .finalize(&arbiter)?;

    let no_delivery = EventBuilder::new(
        Kind::from_u16(1),
        json!({
            "v": 1,
            "attestation": "no_delivery",
            "condition": hex::encode(condition_event.id()),
            "commit": hex::encode(commit_event.id())
        })
        .to_string(),
    )
    .tags([
        tag(vec![
            "e".into(),
            hex::encode(condition_event.id()),
            RELAY.into(),
            offeror.public_key().to_hex(),
        ]),
        tag(vec![
            "e".into(),
            hex::encode(commit_event.id()),
            RELAY.into(),
            offeror.public_key().to_hex(),
        ]),
    ])
    .custom_created_at(Timestamp::from_secs(CREATED_AT + 420))
    .finalize(&evaluator)?;

    let mut psbt_satisfied_final = psbt_satisfied.clone();
    sign_psbt(
        &mut psbt_satisfied_final,
        &escrow_submitter,
        &witness_script,
    )?;
    let submitter_pub = btc_public(&secp, &escrow_submitter);
    let evaluator_pub = btc_public(&secp, &escrow_evaluator);
    let offeror_pub = btc_public(&secp, &escrow_offeror);
    let satisfied_tx = if options.wrong_signer_pair {
        finalize_psbt(
            &psbt_satisfied_final,
            &witness_script,
            &sorted_pair(&[evaluator_pub, offeror_pub]),
        )
    } else {
        finalize_psbt(
            &psbt_satisfied_final,
            &witness_script,
            &sorted_pair(&[submitter_pub, evaluator_pub]),
        )
    };

    let mut psbt_rejected_final = psbt_rejected.clone();
    sign_psbt(&mut psbt_rejected_final, &escrow_offeror, &witness_script)?;
    let rejected_tx = finalize_psbt(
        &psbt_rejected_final,
        &witness_script,
        &sorted_pair(&[offeror_pub, evaluator_pub]),
    );

    let mut psbt_timeout_final = psbt_timeout.clone();
    sign_psbt(&mut psbt_timeout_final, &escrow_offeror, &witness_script)?;
    let timeout_tx = finalize_psbt(
        &psbt_timeout_final,
        &witness_script,
        &sorted_pair(&[offeror_pub, submitter_pub]),
    );

    let mut negative = Vec::new();
    let mut wrong_amount = satisfied_tx.clone();
    wrong_amount.output[0].value = Amount::from_sat(AMOUNT + 1);
    negative.push(json!({"name": "wrong_amount", "row": "satisfied", "tx_hex": tx_hex(&wrong_amount), "expected_error": "output"}));
    let mut extra_output = satisfied_tx.clone();
    extra_output.output.push(TxOut {
        value: Amount::from_sat(1),
        script_pubkey: addresses.offeror.script_pubkey(),
    });
    negative.push(json!({"name": "extra_output", "row": "satisfied", "tx_hex": tx_hex(&extra_output), "expected_error": "output"}));
    let mut dust_output = satisfied_tx.clone();
    dust_output.output[0].value = Amount::from_sat(546);
    dust_output.output[2].value =
        Amount::from_sat(ESCROW_TOTAL - AMOUNT - FEE - NETWORK_FEE + (AMOUNT - 546));
    negative.push(json!({"name": "dust_output", "row": "satisfied", "tx_hex": tx_hex(&dust_output), "expected_error": "output"}));
    let mut fee_zero = satisfied_tx.clone();
    fee_zero.output[2].value = Amount::from_sat(ESCROW_TOTAL - AMOUNT - FEE);
    negative.push(json!({"name": "fee_zero", "row": "satisfied", "tx_hex": tx_hex(&fee_zero), "expected_error": "fee"}));
    let mut fee_above_cap = satisfied_tx.clone();
    fee_above_cap.output[2].value = Amount::from_sat(ESCROW_TOTAL - AMOUNT - FEE - NETWORK_FEE - 1);
    negative.push(json!({"name": "fee_above_cap", "row": "satisfied", "tx_hex": tx_hex(&fee_above_cap), "expected_error": "fee"}));
    let mut wrong_input = satisfied_tx.clone();
    wrong_input.input[0].previous_output.vout = 1;
    negative.push(json!({"name": "wrong_input", "row": "satisfied", "tx_hex": tx_hex(&wrong_input), "expected_error": "outpoint"}));
    let mut bad_signature = satisfied_tx.clone();
    let witness = bad_signature.input[0].witness.clone();
    let mut sig_bytes = witness[1].to_vec();
    sig_bytes[10] ^= 0x01;
    let mut mutated = Witness::new();
    mutated.push(&witness[0]);
    mutated.push(&sig_bytes);
    mutated.push(&witness[2]);
    mutated.push(&witness[3]);
    bad_signature.input[0].witness = mutated;
    negative.push(json!({"name": "bad_signature", "row": "satisfied", "tx_hex": tx_hex(&bad_signature), "expected_error": "signature"}));
    let mut wrong_locktime = timeout_tx.clone();
    wrong_locktime.lock_time = LockTime::ZERO;
    negative.push(json!({"name": "timeout_wrong_locktime", "row": "timeout", "tx_hex": tx_hex(&wrong_locktime), "expected_error": "locktime"}));
    negative.push(json!({"name": "second_verdict", "row": "rejected", "tx_hex": tx_hex(&satisfied_tx), "expected_error": "output"}));

    let minimal_condition = Condition {
        v: 1,
        relay_set: vec![RELAY.into()],
        delivery: DeliveryTerms::GitNostrV1(GitNostrDeliveryTerms {
            repository: format!("30617:{}:{REPO_ID}", offeror.public_key().to_hex()),
            base: Some(BASE_COMMIT.into()),
            path: ".".into(),
            visibility: DeliveryVisibility::Private,
        }),
        methodologies: vec![Methodology {
            id: "m1".into(),
            description: "Use the supplied source notes".into(),
            checkability: Checkability::Attestable,
            evidence: "source list".into(),
        }],
        rubrics: vec![RubricCriterion {
            id: "r1".into(),
            criterion: "One page, PDF".into(),
            test_method: "pdfinfo".into(),
            threshold: "all true".into(),
            authority: RubricAuthority::Deterministic,
            evidence: "pdfinfo output".into(),
        }],
        commission: Commission {
            amount: 1_000,
            unit: "sat".into(),
            fee: Fee {
                amount: 100,
                payee: evaluator.public_key().to_hex(),
                payout_address: addresses.evaluator.to_string(),
            },
            payout_address: addresses.submitter.to_string(),
            change_address: addresses.offeror.to_string(),
            schedule: Schedule::Single,
            expiry: EXPIRY,
            evaluation_deadline: EVAL_DEADLINE,
            refund_timelock: REFUND_TIMELOCK,
            settlement: SettlementDescriptor {
                profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
                network: hkask_won::Network::BitcoinRegtest,
                escrow_keys: EscrowKeys {
                    offeror: hex::encode(escrow_pubkeys[0].to_bytes()),
                    submitter: hex::encode(escrow_pubkeys[1].to_bytes()),
                    evaluator: hex::encode(escrow_pubkeys[2].to_bytes()),
                },
                escrow_total: 2_000,
                network_fee_cap: 100,
                evaluator: evaluator.public_key().to_hex(),
                human_arbiter: arbiter.public_key().to_hex(),
                trust: "2-of-3 multisig; no trustless escrow is claimed".into(),
            },
        },
    };
    let minimal_condition_unsigned = encode_condition(&minimal_condition, "won-minimal-001")?;
    let minimal_condition_event = sign_won_event(
        &signer_key(&offeror),
        minimal_condition_unsigned.kind,
        CREATED_AT,
        minimal_condition_unsigned.tags,
        &minimal_condition_unsigned.content,
    )?;
    let minimal_condition_ref = EventRef {
        event_id: hex::encode(minimal_condition_event.id()),
        coordinate: Some(format!(
            "39101:{}:won-minimal-001",
            offeror.public_key().to_hex()
        )),
        relay_hint: Some(RELAY.into()),
        author_pubkey: Some(offeror.public_key().to_hex()),
    };
    let minimal_offer = Offer {
        v: 1,
        summary: "Write a one-page brief".into(),
        expires_at: EXPIRY,
    };
    let minimal_offer_unsigned = encode_offer(
        &minimal_offer,
        "won-minimal-001-offer",
        &minimal_condition_ref,
        &offeror.public_key().to_hex(),
    )?;
    let minimal_offer_event = sign_won_event(
        &signer_key(&offeror),
        minimal_offer_unsigned.kind,
        CREATED_AT + 60,
        minimal_offer_unsigned.tags,
        &minimal_offer_unsigned.content,
    )?;

    let mut milestone_content = serde_json::to_value(&minimal_condition)?;
    milestone_content["commission"]["schedule"] = json!("milestone");
    let milestone_condition =
        EventBuilder::new(Kind::from_u16(39101), milestone_content.to_string())
            .tags([
                tag(vec!["d".into(), "won-milestone-001".into()]),
                tag(vec!["t".into(), "won-condition".into()]),
            ])
            .custom_created_at(Timestamp::from_secs(CREATED_AT))
            .finalize(&offeror)?;

    let keys_json = json!({
        "warning": "Deterministic test keys only. Never use on mainnet or with real funds.",
        "nostr": {
            "offeror": hex::encode(offeror.secret_key().as_secret_bytes()),
            "submitter": hex::encode(submitter.secret_key().as_secret_bytes()),
            "evaluator": hex::encode(evaluator.secret_key().as_secret_bytes()),
            "arbiter": hex::encode(arbiter.secret_key().as_secret_bytes())
        },
        "escrow": {
            "offeror": hex::encode(escrow_offeror.secret_bytes()),
            "submitter": hex::encode(escrow_submitter.secret_bytes()),
            "evaluator": hex::encode(escrow_evaluator.secret_bytes())
        }
    });

    write_json(dir, "keys.json", &keys_json)?;
    write_text(dir, "condition.json", &condition_event.to_json())?;
    write_text(dir, "offer.json", &offer_event.to_json())?;
    write_text(dir, "commit.json", &commit_event.to_json())?;
    write_text(dir, "submission.json", &submission_event.to_json())?;
    write_text(dir, "rubric-result.json", &rubric_event.to_json())?;
    write_text(
        dir,
        "rubric-result-rejected.json",
        &rubric_rejected.to_json(),
    )?;
    write_text(dir, "escalation.json", &escalation_event.to_json())?;
    write_text(dir, "review-record.json", &review_record.as_json())?;
    write_text(dir, "no-delivery-attestation.json", &no_delivery.as_json())?;
    write_text(dir, "repo-announcement.json", &repo_announcement.to_json())?;
    write_text(dir, "repo-state.json", &repo_state.to_json())?;
    write_json(
        dir,
        "txset.json",
        &json!({
            "plaintext": txset_plaintext,
            "funding_tx_hex": tx_hex(&funding),
            "funding_txid": funding_txid.to_string(),
            "funding_vout": 0,
            "witness_script_hex": hex::encode(witness_script.as_bytes()),
            "sorted_pubkeys": sorted_pubkeys.iter().map(|pk| hex::encode(pk.to_bytes())).collect::<Vec<_>>(),
            "escrow_total": ESCROW_TOTAL,
            "network_fee_cap": NETWORK_FEE,
            "refund_timelock": REFUND_TIMELOCK,
            "addresses": {
                "offeror": addresses.offeror.to_string(),
                "submitter": addresses.submitter.to_string(),
                "evaluator": addresses.evaluator.to_string()
            }
        }),
    )?;
    write_json(
        dir,
        "settlement-satisfied.json",
        &json!({"row": "satisfied", "tx_hex": tx_hex(&satisfied_tx)}),
    )?;
    write_json(
        dir,
        "settlement-rejected.json",
        &json!({"row": "rejected", "tx_hex": tx_hex(&rejected_tx)}),
    )?;
    write_json(
        dir,
        "settlement-timeout.json",
        &json!({"row": "timeout", "tx_hex": tx_hex(&timeout_tx)}),
    )?;
    write_json(dir, "negative-cases.json", &json!({"cases": negative}))?;
    write_text(
        dir,
        "minimal-condition.json",
        &minimal_condition_event.to_json(),
    )?;
    write_text(dir, "minimal-offer.json", &minimal_offer_event.to_json())?;
    write_text(
        dir,
        "milestone-condition.json",
        &milestone_condition.as_json(),
    )?;
    write_json(
        dir,
        "manifest.json",
        &json!({
            "condition_id": hex::encode(condition_event.id()),
            "offer_id": hex::encode(offer_event.id()),
            "commit_id": hex::encode(commit_event.id()),
            "submission_id": hex::encode(submission_event.id()),
            "rubric_result_id": hex::encode(rubric_event.id()),
            "rubric_result_rejected_id": hex::encode(rubric_rejected.id()),
            "minimal_condition_id": hex::encode(minimal_condition_event.id()),
            "minimal_offer_id": hex::encode(minimal_offer_event.id()),
            "milestone_condition_id": milestone_condition.id.to_hex(),
            "repo_announcement_id": hex::encode(repo_announcement.id()),
            "repo_state_id": hex::encode(repo_state.id()),
            "delivery_commit": HEAD_COMMIT,
        }),
    )?;
    println!("scenario generated in {}", dir.display());
    Ok(())
}

struct FsArtifactStore<'a>(&'a Path);

impl ArtifactStore for FsArtifactStore<'_> {
    fn fetch(&self, uri: &str) -> Result<Vec<u8>, ArtifactError> {
        if uri.contains("://") {
            return Err(ArtifactError::UnsupportedScheme(uri.into()));
        }
        fs::read(self.0.join(uri)).map_err(|error| ArtifactError::Retrieval(error.to_string()))
    }
}

struct ScenarioChain {
    funding_tx: Transaction,
    median_time_past: u32,
}

impl ChainState for ScenarioChain {
    fn utxo(&self, outpoint: &OutPoint) -> Option<TxOut> {
        if outpoint.txid == self.funding_tx.compute_txid() && outpoint.vout == 0 {
            self.funding_tx.output.first().cloned()
        } else {
            None
        }
    }

    fn median_time_past(&self) -> u32 {
        self.median_time_past
    }
}

pub fn verify(dir: &Path) -> Result<()> {
    let mut checks: Vec<Value> = Vec::new();
    let mut failures = 0usize;
    let mut record = |name: &str, result: Result<()>| {
        let (pass, detail) = match result {
            Ok(()) => (true, "ok".to_string()),
            Err(error) => (false, error.to_string()),
        };
        if !pass {
            failures += 1;
        }
        checks.push(json!({"check": name, "pass": pass, "detail": detail}));
    };

    let keys = read_json(dir, "keys.json")?;
    let offeror = Keys::parse(
        keys["nostr"]["offeror"]
            .as_str()
            .context("required value")?,
    )?;
    let submitter = Keys::parse(
        keys["nostr"]["submitter"]
            .as_str()
            .context("required value")?,
    )?;
    let evaluator = Keys::parse(
        keys["nostr"]["evaluator"]
            .as_str()
            .context("required value")?,
    )?;
    let arbiter = Keys::parse(
        keys["nostr"]["arbiter"]
            .as_str()
            .context("required value")?,
    )?;

    let condition_event = read_event(dir, "condition.json").ok();
    let offer_event = read_event(dir, "offer.json").ok();
    let commit_event = read_event(dir, "commit.json")?;
    let submission_event = read_event(dir, "submission.json")?;
    let rubric_event = read_event(dir, "rubric-result.json")?;
    let rubric_rejected = read_event(dir, "rubric-result-rejected.json")?;
    let escalation_event = read_event(dir, "escalation.json")?;
    let review = read_event(dir, "review-record.json")?;
    let no_delivery = read_event(dir, "no-delivery-attestation.json")?;
    let repo_announcement = read_event(dir, "repo-announcement.json")?;
    let repo_state = read_event(dir, "repo-state.json")?;

    let mut signature_events = vec![
        ("commit", &commit_event),
        ("submission", &submission_event),
        ("rubric_result", &rubric_event),
        ("rubric_result_rejected", &rubric_rejected),
        ("escalation", &escalation_event),
        ("review_record", &review),
        ("no_delivery_attestation", &no_delivery),
        ("repo_announcement", &repo_announcement),
        ("repo_state", &repo_state),
    ];
    if let Some(event) = &condition_event {
        signature_events.push(("condition", event));
    }
    if let Some(event) = &offer_event {
        signature_events.push(("offer", event));
    }
    for (name, event) in signature_events {
        record(
            &format!("{name}_signature"),
            Event::from_json(&event.to_json())
                .map(|_| ())
                .map_err(|error| anyhow!(error.to_string())),
        );
    }
    let decoded_commit = decode_event(&commit_event);
    record(
        "commit_decodes",
        decoded_commit
            .as_ref()
            .map(|_| ())
            .map_err(|e| anyhow!(e.to_string())),
    );
    let decoded_submission = decode_event(&submission_event);
    record(
        "submission_decodes",
        decoded_submission
            .as_ref()
            .map(|_| ())
            .map_err(|e| anyhow!(e.to_string())),
    );
    let decoded_rubric = decode_event(&rubric_event);
    record(
        "rubric_result_decodes",
        decoded_rubric
            .as_ref()
            .map(|_| ())
            .map_err(|e| anyhow!(e.to_string())),
    );

    let decoded_escalation = decode_event(&escalation_event);
    record(
        "escalation_decodes",
        decoded_escalation
            .as_ref()
            .map(|_| ())
            .map_err(|e| anyhow!(e.to_string())),
    );

    let store = FsArtifactStore(dir);
    let verified_commitment = verify_commitment(&commit_event, &store)?;
    record("commit_verified", Ok(()));
    let source_label = match verified_commitment.source {
        PinnedSource::PinnedEvents => "pinned_events",
        PinnedSource::ArchivalBundle => "archival_bundle",
    };
    record(&format!("pinned_source_{source_label}"), Ok(()));
    let condition = verified_commitment.condition.clone();
    let commit: Commit = serde_json::from_str(commit_event.content())?;
    let condition_id: [u8; 32] = hex::decode(&verified_commitment.condition_event_id)?
        .try_into()
        .map_err(|_| anyhow!("condition id length"))?;
    record(
        "commit_countersignatures",
        verify_countersignatures(&condition_id, &commit).map_err(|e| anyhow!(e.to_string())),
    );
    record(
        "commit_roles",
        Ok(()).and_then(|_| {
            if commit.roles.submitter != submitter.public_key().to_hex()
                || commit.roles.evaluator != evaluator.public_key().to_hex()
                || commit.roles.human_arbiter != arbiter.public_key().to_hex()
            {
                bail!("roles");
            }
            Ok(())
        }),
    );

    let submission: Submission = serde_json::from_str(submission_event.content())?;
    record(
        "work_chain",
        verify_work_chain(&WorkChainEvents {
            condition_event: &verified_commitment.condition_event,
            offer_event: &verified_commitment.offer_event,
            commit_event: &commit_event,
            submission_event: &submission_event,
            result_event: &rubric_event,
        })
        .map_err(|e| anyhow!(e.to_string())),
    );
    record(
        "work_chain_rejected",
        verify_work_chain(&WorkChainEvents {
            condition_event: &verified_commitment.condition_event,
            offer_event: &verified_commitment.offer_event,
            commit_event: &commit_event,
            submission_event: &submission_event,
            result_event: &rubric_rejected,
        })
        .map_err(|e| anyhow!(e.to_string())),
    );
    record(
        "delivery_binding",
        Ok(()).and_then(|_| {
            let DeliveryTerms::GitNostrV1(terms) = &condition.delivery;
            let DeliveryProof::GitNostrV1(proof) = &submission.delivery;
            if terms.repository != proof.repository {
                bail!("repository mismatch");
            }
            if proof.commit != HEAD_COMMIT {
                bail!("commit mismatch");
            }
            if terms.base.as_deref() != Some(BASE_COMMIT) {
                bail!("base mismatch");
            }
            Ok(())
        }),
    );

    let ciphertext_document = resolve_ciphertext_document(&commit, &store)?;
    let ciphertexts = ciphertext_document["ciphertexts"]
        .as_array()
        .context("ciphertexts")?;
    let mut decrypted_plaintext: Option<String> = None;
    for (role, recipient) in [
        ("submitter", &submitter),
        ("evaluator", &evaluator),
        ("human_arbiter", &arbiter),
    ] {
        let entry = ciphertexts
            .iter()
            .find(|entry| entry["role"] == role)
            .ok_or_else(|| anyhow!("missing role"))?;
        let decrypted = nip44::decrypt(
            recipient.secret_key(),
            &offeror.public_key(),
            entry["ciphertext"].as_str().context("required value")?,
        )?;
        if let Some(expected) = &decrypted_plaintext {
            if &decrypted != expected {
                bail!("plaintext mismatch for {role}");
            }
        } else {
            decrypted_plaintext = Some(decrypted);
        }
    }
    let plaintext = decrypted_plaintext.context("no ciphertexts")?;
    record("nip44_recipient_set", Ok(()));
    let outsider = nostr_keys(99);
    let outsider_result = nip44::decrypt(
        outsider.secret_key(),
        &offeror.public_key(),
        ciphertexts[0]["ciphertext"]
            .as_str()
            .context("required value")?,
    );
    record(
        "nip44_non_recipient_refused",
        if outsider_result.is_err() {
            Ok(())
        } else {
            bail!("outsider decrypted")
        },
    );

    let txset = read_json(dir, "txset.json")?;
    let funding_tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
        txset["funding_tx_hex"].as_str().context("required value")?,
    )?)?;
    let chain = ScenarioChain {
        funding_tx,
        median_time_past: REFUND_TIMELOCK as u32 + 1,
    };
    let plaintext_json: Value = serde_json::from_str(&plaintext)?;
    record(
        "presigned_tx_set",
        verify_presigned_set(&condition, &commit, &plaintext_json, &chain)
            .map_err(|e| anyhow!(e.to_string())),
    );

    for (name, row) in [
        ("satisfied", SettlementRow::Satisfied),
        ("rejected", SettlementRow::Rejected),
        ("timeout", SettlementRow::Timeout),
    ] {
        let settlement = read_json(dir, &format!("settlement-{name}.json"))?;
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            settlement["tx_hex"].as_str().context("required value")?,
        )?)?;
        record(
            &format!("settlement_{name}"),
            verify_settlement(&SettlementRequest {
                condition: &condition,
                commit: &commit,
                row,
                tx: &tx,
                chain: &chain,
            })
            .map_err(|e| anyhow!(e.to_string())),
        );
    }

    let negative = read_json(dir, "negative-cases.json")?;
    for case in negative["cases"].as_array().context("required value")? {
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            case["tx_hex"].as_str().context("required value")?,
        )?)?;
        let row = match case["row"].as_str().context("required value")? {
            "satisfied" => SettlementRow::Satisfied,
            "rejected" => SettlementRow::Rejected,
            "timeout" => SettlementRow::Timeout,
            other => bail!("unknown row {other}"),
        };
        let expected = case["expected_error"].as_str().context("required value")?;
        let result = verify_settlement(&SettlementRequest {
            condition: &condition,
            commit: &commit,
            row,
            tx: &tx,
            chain: &chain,
        });
        let pass = match &result {
            Ok(()) => false,
            Err(error) => error.to_string().contains(expected),
        };
        if !pass {
            failures += 1;
        }
        checks.push(json!({
            "check": format!("negative_{}", case["name"].as_str().context("required value")?),
            "pass": pass,
            "detail": match result { Ok(()) => "unexpectedly valid".to_string(), Err(error) => error.to_string() }
        }));
    }

    let report = json!({
        "client": "won-interop-a",
        "version": env!("CARGO_PKG_VERSION"),
        "checks": checks,
        "failures": failures,
        "pass": failures == 0
    });
    write_json(dir, "report-a.json", &report)?;
    println!(
        "client A: {} checks, {} failures",
        report["checks"].as_array().context("required value")?.len(),
        failures
    );
    if failures > 0 {
        bail!("client A verification failed");
    }
    Ok(())
}

pub fn redact_keys(dir: &Path) -> Result<()> {
    let keys = read_json(dir, "keys.json")?;
    let mut redacted = json!({
        "warning": "Deterministic test keys only. Secret keys were redacted from this shared bundle; regenerate the scenario to verify.",
        "nostr_pubkeys": {},
        "escrow_pubkeys": {}
    });
    for role in ["offeror", "submitter", "evaluator", "arbiter"] {
        let secret = keys["nostr"][role]
            .as_str()
            .ok_or_else(|| anyhow!("missing nostr key"))?;
        let keys = Keys::parse(secret)?;
        redacted["nostr_pubkeys"][role] = json!(keys.public_key().to_hex());
    }
    let secp = Secp256k1::new();
    for role in ["offeror", "submitter", "evaluator"] {
        let secret = keys["escrow"][role]
            .as_str()
            .ok_or_else(|| anyhow!("missing escrow key"))?;
        let secret = BtcSecretKey::from_slice(&hex::decode(secret)?)?;
        redacted["escrow_pubkeys"][role] =
            json!(hex::encode(btc_public(&secp, &secret).to_bytes()));
    }
    write_json(dir, "keys.json", &redacted)?;
    println!("scenario keys redacted");
    Ok(())
}

/// Verify every event appendix in a micro-NIP markdown file with the NIP-01
/// implementation used by harness A.
pub fn verify_micro_nip(path: &Path) -> Result<()> {
    let text = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut in_json = false;
    let mut block = String::new();
    let mut events = 0usize;
    let mut failures = 0usize;
    for line in text.lines() {
        if line.starts_with("```json") {
            in_json = true;
            block.clear();
            continue;
        }
        if in_json && line.starts_with("```") {
            in_json = false;
            let value: Value = match serde_json::from_str(&block) {
                Ok(value) => value,
                Err(error) => {
                    println!("micro-NIP JSON block invalid: {error}");
                    failures += 1;
                    continue;
                }
            };
            if value.get("kind").is_some() && value.get("sig").is_some() {
                events += 1;
                match Event::from_json(&block) {
                    Ok(event) => {
                        let reserialized: Value =
                            serde_json::from_str(&event.to_json()).expect("reserialize");
                        if reserialized != value {
                            println!("micro-NIP event round-trip changed");
                            failures += 1;
                        }
                    }
                    Err(error) => {
                        println!("micro-NIP event parse failed: {error}");
                        failures += 1;
                    }
                }
            }
            continue;
        }
        if in_json {
            block.push_str(line);
            block.push('\n');
        }
    }
    if events < 12 {
        bail!("expected at least 12 event appendices, found {events}");
    }
    if failures > 0 {
        bail!("micro-NIP verification failed with {failures} failures");
    }
    println!("micro-NIP: {events} event appendices verified");
    Ok(())
}
