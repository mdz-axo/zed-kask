#![forbid(unsafe_code)]
//! WoN interoperability client A.
//!
//! Generates a complete local scenario for the WoN draft (signed NIP-01
//! events, per-recipient NIP-44 ciphertexts, regtest P2WSH 2-of-3 PSBTs and
//! final settlement transactions) and verifies it. No network, no real sats.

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
use nostr::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

const ESCROW_TOTAL: u64 = 1_000_000;
const AMOUNT: u64 = 250_000;
const FEE: u64 = 25_000;
const NETWORK_FEE: u64 = 1_000;
const EXPIRY: u64 = 1_767_225_600;
const EVAL_DEADLINE: u64 = 1_767_268_800;
const REFUND_TIMELOCK: u64 = 1_767_312_000;
const CREATED_AT: u64 = 1_767_139_200;
const RELAY: &str = "ws://127.0.0.1:43455";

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
            "usage: won-client-a <generate|verify|redact-keys> <scenario-dir> | verify-micro-nip <micro-nip.md>"
        ),
    }
}

fn nostr_keys(byte: u8) -> Keys {
    let mut bytes = [0u8; 32];
    bytes[31] = byte;
    Keys::parse(&hex::encode(bytes)).expect("deterministic nostr key")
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

fn tag(parts: Vec<String>) -> Tag {
    Tag::parse(parts).expect("non-empty tag")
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
    Event::from_json(text).with_context(|| format!("parse {}", path.display()))
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn nostr_sig_hex(signature: &nostr::event::Signature) -> String {
    let bytes: &[u8] = signature.as_ref();
    hex::encode(bytes)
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

fn tx_hex(tx: &Transaction) -> String {
    hex::encode(bitcoin::consensus::encode::serialize(tx))
}

fn psbt_b64(psbt: &Psbt) -> String {
    base64::engine::general_purpose::STANDARD.encode(psbt.serialize())
}

fn event_tags_condition() -> Vec<Tag> {
    vec![
        tag(vec!["d".into(), "won-video-001".into()]),
        tag(vec!["t".into(), "won-condition".into()]),
    ]
}

#[derive(Clone, Copy, Default)]
pub struct ScenarioOptions {
    pub archival_bundle: bool,
    pub external_txset: bool,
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

    let condition_content = json!({
        "v": 1,
        "relay_set": [RELAY],
        "deliverables": [
            {"id": "video", "description": "90-second captioned video, 1080p H.264", "required": true},
            {"id": "captions", "description": "WebVTT caption track", "required": true},
            {"id": "project_file", "description": "Editor project file", "required": true},
            {"id": "asset_list", "description": "Licensed asset list", "required": true}
        ],
        "methodologies": [
            {"id": "m1", "description": "Use supplied footage and licensed audio only", "checkability": "attestable", "evidence": "project file and asset list"}
        ],
        "rubrics": [
            {"id": "r1", "criterion": "Duration 85-95s, 1080p, captions present", "test_method": "ffprobe and caption-track inspection", "threshold": "all true", "authority": "deterministic", "evidence": "probe output"}
        ],
        "commission": {
            "amount": AMOUNT,
            "unit": "sat",
            "fee": {"amount": FEE, "payee": evaluator.public_key().to_hex(), "payout_address": addresses.evaluator.to_string()},
            "payout_address": addresses.submitter.to_string(),
            "change_address": addresses.offeror.to_string(),
            "schedule": "single",
            "expiry": EXPIRY,
            "evaluation_deadline": EVAL_DEADLINE,
            "refund_timelock": REFUND_TIMELOCK,
            "settlement": {
                "profile": "2-of-3-presigned-v1",
                "network": "bitcoin-regtest",
                "escrow_keys": {
                    "offeror": hex::encode(escrow_pubkeys[0].to_bytes()),
                    "submitter": hex::encode(escrow_pubkeys[1].to_bytes()),
                    "evaluator": hex::encode(escrow_pubkeys[2].to_bytes())
                },
                "escrow_total": ESCROW_TOTAL,
                "network_fee_cap": NETWORK_FEE,
                "evaluator": evaluator.public_key().to_hex(),
                "human_arbiter": arbiter.public_key().to_hex(),
                "trust": "2-of-3 multisig; evaluator co-signs only the exact payout rows; no trustless escrow is claimed"
            }
        }
    });
    let condition = EventBuilder::new(Kind::from_u16(39101), condition_content.to_string())
        .tags(event_tags_condition())
        .custom_created_at(Timestamp::from_secs(CREATED_AT))
        .finalize(&offeror)?;

    let offer_content = json!({
        "v": 1,
        "summary": "Produce a 90-second captioned video from supplied footage",
        "expires_at": EXPIRY
    });
    let offer = EventBuilder::new(Kind::from_u16(39102), offer_content.to_string())
        .tags([
            tag(vec!["d".into(), "won-video-001-offer".into()]),
            tag(vec![
                "e".into(),
                condition.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec![
                "a".into(),
                format!("39101:{}:won-video-001", offeror.public_key().to_hex()),
                RELAY.into(),
            ]),
            tag(vec!["p".into(), offeror.public_key().to_hex()]),
            tag(vec!["t".into(), "won-offer".into()]),
        ])
        .custom_created_at(Timestamp::from_secs(CREATED_AT + 60))
        .finalize(&offeror)?;

    let mut psbt_satisfied = make_psbt(
        &funding,
        &witness_script,
        settlement_transaction(outpoint, "satisfied", &addresses),
    )?;
    sign_psbt(&mut psbt_satisfied, &escrow_evaluator, &witness_script)?;
    sign_psbt(&mut psbt_satisfied, &escrow_offeror, &witness_script)?;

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
        "satisfied": psbt_b64(&psbt_satisfied),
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

    let condition_id = condition.id.to_hex();
    let submitter_countersign = submitter.sign_schnorr(condition.id.as_bytes());
    let evaluator_countersign = evaluator.sign_schnorr(condition.id.as_bytes());
    let ciphertext_document = json!({
        "v": 1,
        "encoding": "nip44",
        "ciphertexts": ciphertexts
    });
    let presigned_tx_set = if options.external_txset {
        let bytes = serde_json::to_vec(&ciphertext_document)?;
        write_bytes(dir, "presigned-tx-set.json", &bytes)?;
        json!({"uri": "presigned-tx-set.json", "sha256": sha256_hex(&bytes)})
    } else {
        json!({
            "encoding": "nip44",
            "ciphertexts": ciphertext_document["ciphertexts"].clone()
        })
    };
    let mut commit_content = json!({
        "v": 1,
        "condition_hash": condition_id,
        "countersignatures": {
            "submitter": nostr_sig_hex(&submitter_countersign),
            "evaluator": nostr_sig_hex(&evaluator_countersign)
        },
        "funding": {
            "profile": "2-of-3-presigned-v1",
            "ref": funding_txid.to_string(),
            "output": 0
        },
        "roles": {
            "submitter": submitter.public_key().to_hex(),
            "evaluator": evaluator.public_key().to_hex(),
            "human_arbiter": arbiter.public_key().to_hex()
        },
        "presigned_tx_set": presigned_tx_set
    });
    if options.archival_bundle {
        let bundle = json!([condition.as_json(), offer.as_json()]);
        let bytes = serde_json::to_vec(&bundle)?;
        write_bytes(dir, "archival-bundle.json", &bytes)?;
        commit_content["archival_bundle"] = json!({
            "uri": "archival-bundle.json",
            "sha256": sha256_hex(&bytes)
        });
    } else {
        commit_content["pinned_events"] = json!({
            "condition": condition.as_json(),
            "offer": offer.as_json()
        });
    }
    let commit = EventBuilder::new(Kind::from_u16(4601), commit_content.to_string())
        .tags([
            tag(vec![
                "e".into(),
                offer.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                condition.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec!["p".into(), submitter.public_key().to_hex()]),
            tag(vec!["p".into(), evaluator.public_key().to_hex()]),
            tag(vec!["p".into(), arbiter.public_key().to_hex()]),
            tag(vec!["t".into(), "won-commit".into()]),
        ])
        .custom_created_at(Timestamp::from_secs(CREATED_AT + 120))
        .finalize(&offeror)?;

    let deliverables = json!([
        {"id": "video", "uri": "https://example.invalid/video.mp4", "sha256": sha256_hex(b"video"), "media_type": "video/mp4"},
        {"id": "captions", "uri": "https://example.invalid/captions.vtt", "sha256": sha256_hex(b"captions"), "media_type": "text/vtt"},
        {"id": "project_file", "uri": "https://example.invalid/project.zip", "sha256": sha256_hex(b"project"), "media_type": "application/zip"},
        {"id": "asset_list", "uri": "https://example.invalid/assets.json", "sha256": sha256_hex(b"assets"), "media_type": "application/json"}
    ]);
    let submission_content = json!({
        "v": 1,
        "deliverables": deliverables,
        "notes": "All supporting materials are declared deliverables and hash-bound."
    });
    let submission = EventBuilder::new(Kind::from_u16(39103), submission_content.to_string())
        .tags([
            tag(vec!["d".into(), "won-video-001-submission-v1".into()]),
            tag(vec![
                "e".into(),
                offer.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                commit.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec!["p".into(), offeror.public_key().to_hex()]),
            tag(vec!["p".into(), evaluator.public_key().to_hex()]),
            tag(vec!["t".into(), "won-submission".into()]),
        ])
        .custom_created_at(Timestamp::from_secs(CREATED_AT + 180))
        .finalize(&submitter)?;

    let rubric_content = json!({
        "v": 1,
        "verdict": "satisfied",
        "rubrics": [
            {"id": "r1", "outcome": "pass", "authority": "deterministic", "evidence": [{"kind": "sha256", "value": sha256_hex(b"video")}]}
        ],
        "notes": "Duration, resolution, and caption track verified"
    });
    let rubric_result = EventBuilder::new(Kind::from_u16(4602), rubric_content.to_string())
        .tags([
            tag(vec![
                "e".into(),
                submission.id.to_hex(),
                RELAY.into(),
                submitter.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                condition.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec!["p".into(), submitter.public_key().to_hex()]),
            tag(vec!["p".into(), offeror.public_key().to_hex()]),
            tag(vec!["p".into(), arbiter.public_key().to_hex()]),
            tag(vec!["t".into(), "won-rubric-result".into()]),
        ])
        .custom_created_at(Timestamp::from_secs(CREATED_AT + 240))
        .finalize(&evaluator)?;

    let escalation_content = json!({
        "v": 1,
        "issue": "verdict_contest",
        "statement": "Contesting the rubric result for review",
        "evidence_refs": [rubric_result.id.to_hex()]
    });
    let escalation = EventBuilder::new(Kind::from_u16(4603), escalation_content.to_string())
        .tags([
            tag(vec![
                "e".into(),
                condition.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                commit.id.to_hex(),
                RELAY.into(),
                offeror.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                submission.id.to_hex(),
                RELAY.into(),
                submitter.public_key().to_hex(),
            ]),
            tag(vec![
                "e".into(),
                rubric_result.id.to_hex(),
                RELAY.into(),
                evaluator.public_key().to_hex(),
            ]),
            tag(vec!["p".into(), arbiter.public_key().to_hex()]),
            tag(vec!["t".into(), "won-escalation".into()]),
        ])
        .custom_created_at(Timestamp::from_secs(CREATED_AT + 300))
        .finalize(&submitter)?;

    let review_record = EventBuilder::new(
        Kind::from_u16(1),
        json!({"v": 1, "review": "Evidence reviewed; no second verdict.", "escalation": escalation.id.to_hex()}).to_string(),
    )
    .tags([
        tag(vec![
            "e".into(),
            escalation.id.to_hex(),
            RELAY.into(),
            submitter.public_key().to_hex(),
        ]),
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
            "condition": condition.id.to_hex(),
            "commit": commit.id.to_hex()
        })
        .to_string(),
    )
    .tags([
        tag(vec![
            "e".into(),
            condition.id.to_hex(),
            RELAY.into(),
            offeror.public_key().to_hex(),
        ]),
        tag(vec![
            "e".into(),
            commit.id.to_hex(),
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
    let satisfied_tx = finalize_psbt(
        &psbt_satisfied_final,
        &witness_script,
        &sorted_pair(&[submitter_pub, evaluator_pub]),
    );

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

    let rejected_rubric_content = json!({
        "v": 1,
        "verdict": "rejected",
        "rubrics": [
            {"id": "r1", "outcome": "fail", "authority": "deterministic", "evidence": [{"kind": "sha256", "value": sha256_hex(b"video")}]}
        ],
        "notes": "Duration outside the declared 85-95s window"
    });
    let rubric_rejected =
        EventBuilder::new(Kind::from_u16(4602), rejected_rubric_content.to_string())
            .tags([
                tag(vec![
                    "e".into(),
                    submission.id.to_hex(),
                    RELAY.into(),
                    submitter.public_key().to_hex(),
                ]),
                tag(vec![
                    "e".into(),
                    condition.id.to_hex(),
                    RELAY.into(),
                    offeror.public_key().to_hex(),
                ]),
                tag(vec!["p".into(), submitter.public_key().to_hex()]),
                tag(vec!["p".into(), offeror.public_key().to_hex()]),
                tag(vec!["p".into(), arbiter.public_key().to_hex()]),
                tag(vec!["t".into(), "won-rubric-result".into()]),
            ])
            .custom_created_at(Timestamp::from_secs(CREATED_AT + 260))
            .finalize(&evaluator)?;

    let minimal_condition_content = json!({
        "v": 1,
        "relay_set": [RELAY],
        "deliverables": [{"id": "doc", "description": "One-page brief", "required": true}],
        "methodologies": [{"id": "m1", "description": "Use the supplied source notes", "checkability": "attestable", "evidence": "source list"}],
        "rubrics": [{"id": "r1", "criterion": "One page, PDF", "test_method": "pdfinfo", "threshold": "all true", "authority": "deterministic", "evidence": "pdfinfo output"}],
        "commission": {
            "amount": 1000,
            "unit": "sat",
            "fee": {"amount": 100, "payee": evaluator.public_key().to_hex(), "payout_address": addresses.evaluator.to_string()},
            "payout_address": addresses.submitter.to_string(),
            "change_address": addresses.offeror.to_string(),
            "schedule": "single",
            "expiry": EXPIRY,
            "evaluation_deadline": EVAL_DEADLINE,
            "refund_timelock": REFUND_TIMELOCK,
            "settlement": {
                "profile": "2-of-3-presigned-v1",
                "network": "bitcoin-regtest",
                "escrow_keys": {
                    "offeror": hex::encode(escrow_pubkeys[0].to_bytes()),
                    "submitter": hex::encode(escrow_pubkeys[1].to_bytes()),
                    "evaluator": hex::encode(escrow_pubkeys[2].to_bytes())
                },
                "escrow_total": 2000,
                "network_fee_cap": 100,
                "evaluator": evaluator.public_key().to_hex(),
                "human_arbiter": arbiter.public_key().to_hex(),
                "trust": "2-of-3 multisig; evaluator co-signs only the exact payout rows; no trustless escrow is claimed"
            }
        }
    });
    let minimal_condition =
        EventBuilder::new(Kind::from_u16(39101), minimal_condition_content.to_string())
            .tags([
                tag(vec!["d".into(), "won-minimal-001".into()]),
                tag(vec!["t".into(), "won-condition".into()]),
            ])
            .custom_created_at(Timestamp::from_secs(CREATED_AT))
            .finalize(&offeror)?;
    let minimal_offer = EventBuilder::new(
        Kind::from_u16(39102),
        json!({"v": 1, "summary": "Write a one-page brief", "expires_at": EXPIRY}).to_string(),
    )
    .tags([
        tag(vec!["d".into(), "won-minimal-001-offer".into()]),
        tag(vec![
            "e".into(),
            minimal_condition.id.to_hex(),
            RELAY.into(),
            offeror.public_key().to_hex(),
        ]),
        tag(vec![
            "a".into(),
            format!("39101:{}:won-minimal-001", offeror.public_key().to_hex()),
            RELAY.into(),
        ]),
        tag(vec!["p".into(), offeror.public_key().to_hex()]),
        tag(vec!["t".into(), "won-offer".into()]),
    ])
    .custom_created_at(Timestamp::from_secs(CREATED_AT + 60))
    .finalize(&offeror)?;
    let mut milestone_content = minimal_condition_content;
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
    write_text(dir, "condition.json", &condition.as_json())?;
    write_text(dir, "offer.json", &offer.as_json())?;
    write_text(dir, "commit.json", &commit.as_json())?;
    write_text(dir, "submission.json", &submission.as_json())?;
    write_text(dir, "rubric-result.json", &rubric_result.as_json())?;
    write_text(dir, "escalation.json", &escalation.as_json())?;
    write_text(dir, "review-record.json", &review_record.as_json())?;
    write_text(dir, "no-delivery-attestation.json", &no_delivery.as_json())?;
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
        "rubric-result-rejected.json",
        &rubric_rejected.as_json(),
    )?;
    write_text(dir, "minimal-condition.json", &minimal_condition.as_json())?;
    write_text(dir, "minimal-offer.json", &minimal_offer.as_json())?;
    write_text(
        dir,
        "milestone-condition.json",
        &milestone_condition.as_json(),
    )?;
    write_json(
        dir,
        "manifest.json",
        &json!({
            "condition_id": condition.id.to_hex(),
            "offer_id": offer.id.to_hex(),
            "commit_id": commit.id.to_hex(),
            "submission_id": submission.id.to_hex(),
            "rubric_result_id": rubric_result.id.to_hex(),
            "rubric_result_rejected_id": rubric_rejected.id.to_hex(),
            "minimal_condition_id": minimal_condition.id.to_hex(),
            "minimal_offer_id": minimal_offer.id.to_hex(),
            "milestone_condition_id": milestone_condition.id.to_hex(),
            "escalation_id": escalation.id.to_hex(),
            "review_record_id": review_record.id.to_hex(),
            "no_delivery_attestation_id": no_delivery.id.to_hex(),
            "funding_txid": funding_txid.to_string()
        }),
    )?;

    println!("scenario generated in {}", dir.display());
    Ok(())
}

fn sorted_pair(pair: &[BtcPublicKey; 2]) -> Vec<BtcPublicKey> {
    let mut pair = pair.to_vec();
    pair.sort_by_key(|key| key.to_bytes());
    pair
}

struct SettlementContext {
    outpoint: OutPoint,
    witness_script: ScriptBuf,
    sorted_pubkeys: Vec<BtcPublicKey>,
    offeror_pub: BtcPublicKey,
    submitter_pub: BtcPublicKey,
    evaluator_pub: BtcPublicKey,
    addresses: PayoutAddresses,
    escrow_total: u64,
    amount: u64,
    fee: u64,
    network_fee_cap: u64,
    refund_timelock: u64,
}

fn expected_outputs(row: &str, ctx: &SettlementContext, network_fee: u64) -> Vec<TxOut> {
    let addresses = &ctx.addresses;
    match row {
        "satisfied" => vec![
            TxOut {
                value: Amount::from_sat(ctx.amount),
                script_pubkey: addresses.submitter.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(ctx.fee),
                script_pubkey: addresses.evaluator.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(ctx.escrow_total - ctx.amount - ctx.fee - network_fee),
                script_pubkey: addresses.offeror.script_pubkey(),
            },
        ],
        "rejected" => vec![
            TxOut {
                value: Amount::from_sat(ctx.fee),
                script_pubkey: addresses.evaluator.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(ctx.escrow_total - ctx.fee - network_fee),
                script_pubkey: addresses.offeror.script_pubkey(),
            },
        ],
        "timeout" => vec![TxOut {
            value: Amount::from_sat(ctx.escrow_total - network_fee),
            script_pubkey: addresses.offeror.script_pubkey(),
        }],
        _ => Vec::new(),
    }
}

fn check_shape(tx: &Transaction, row: &str, ctx: &SettlementContext) -> Result<()> {
    if tx.input.len() != 1 {
        bail!("input count");
    }
    if tx.input[0].previous_output != ctx.outpoint {
        bail!("outpoint mismatch");
    }
    if tx.input[0].script_sig != ScriptBuf::new() {
        bail!("scriptSig not empty");
    }
    let output_sum: u64 = tx.output.iter().map(|output| output.value.to_sat()).sum();
    let network_fee = ctx
        .escrow_total
        .checked_sub(output_sum)
        .ok_or_else(|| anyhow!("negative fee"))?;
    if network_fee == 0 || network_fee > ctx.network_fee_cap {
        bail!("fee outside cap");
    }
    let expected = expected_outputs(row, ctx, network_fee);
    if tx.output.len() != expected.len() {
        bail!("output count");
    }
    for (index, (actual, wanted)) in tx.output.iter().zip(expected.iter()).enumerate() {
        if actual.value != wanted.value || actual.script_pubkey != wanted.script_pubkey {
            bail!("output {index} mismatch");
        }
    }
    if row == "timeout" {
        if tx.input[0].sequence != Sequence::ENABLE_LOCKTIME_NO_RBF {
            bail!("timeout sequence");
        }
        if tx.lock_time != LockTime::from_consensus(ctx.refund_timelock as u32) {
            bail!("timeout locktime");
        }
    } else {
        if tx.input[0].sequence != Sequence::MAX {
            bail!("sequence");
        }
        if tx.lock_time != LockTime::ZERO {
            bail!("locktime");
        }
    }
    Ok(())
}

fn validate_settlement(tx: &Transaction, row: &str, ctx: &SettlementContext) -> Result<()> {
    check_shape(tx, row, ctx)?;
    let witness = &tx.input[0].witness;
    if witness.len() != 4 {
        bail!("witness element count");
    }
    if !witness[0].is_empty() {
        bail!("CHECKMULTISIG dummy not empty");
    }
    if &witness[3] != ctx.witness_script.as_bytes() {
        bail!("witnessScript mismatch");
    }
    let mut cache = SighashCache::new(tx);
    let sighash = cache.p2wsh_signature_hash(
        0,
        &ctx.witness_script,
        Amount::from_sat(ctx.escrow_total),
        EcdsaSighashType::All,
    )?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let secp = Secp256k1::new();
    let mut signers = Vec::new();
    for index in [1usize, 2] {
        let signature = EcdsaSignature::from_slice(&witness[index])?;
        let mut found = None;
        for pubkey in &ctx.sorted_pubkeys {
            if secp
                .verify_ecdsa(&msg, &signature.signature, &pubkey.inner)
                .is_ok()
            {
                found = Some(*pubkey);
                break;
            }
        }
        signers.push(found.ok_or_else(|| anyhow!("signature {index} not from escrow keys"))?);
    }
    let mut sorted_signers = signers.clone();
    sorted_signers.sort_by_key(|key| key.to_bytes());
    if signers != sorted_signers {
        bail!("signature order");
    }
    let expected_pair = match row {
        "satisfied" => vec![ctx.submitter_pub, ctx.evaluator_pub],
        "rejected" => vec![ctx.offeror_pub, ctx.evaluator_pub],
        "timeout" => vec![ctx.offeror_pub, ctx.submitter_pub],
        _ => bail!("unknown row"),
    };
    let mut expected_pair = expected_pair;
    expected_pair.sort_by_key(|key| key.to_bytes());
    if signers != expected_pair {
        bail!("wrong signer set");
    }
    Ok(())
}

fn verify_partial_signature(
    psbt: &Psbt,
    pubkey: &BtcPublicKey,
    witness_script: &ScriptBuf,
    escrow_total: u64,
) -> Result<()> {
    let signature = psbt.inputs[0]
        .partial_sigs
        .get(pubkey)
        .ok_or_else(|| anyhow!("missing partial signature"))?;
    let mut cache = SighashCache::new(&psbt.unsigned_tx);
    let sighash = cache.p2wsh_signature_hash(
        0,
        witness_script,
        Amount::from_sat(escrow_total),
        EcdsaSighashType::All,
    )?;
    let msg = Message::from_digest(sighash.to_byte_array());
    Secp256k1::new().verify_ecdsa(&msg, &signature.signature, &pubkey.inner)?;
    Ok(())
}

fn retrieve_external(dir: &Path, reference: &Value) -> Result<Vec<u8>> {
    let uri = reference["uri"].as_str().context("required value")?;
    let expected = reference["sha256"].as_str().context("required value")?;
    let bytes = if let Some(path) = uri.strip_prefix("file://") {
        fs::read(path).with_context(|| format!("read {uri}"))?
    } else if uri.contains("://") {
        bail!("unsupported uri scheme: {uri}");
    } else {
        let path = dir.join(uri);
        fs::read(&path).with_context(|| format!("read {}", path.display()))?
    };
    let actual = sha256_hex(&bytes);
    if actual != expected {
        bail!("sha256 mismatch for {uri}");
    }
    Ok(bytes)
}

fn resolve_pinned_events(
    dir: &Path,
    commit_content: &Value,
) -> Result<(Event, Event, &'static str)> {
    if let Some(pinned) = commit_content.get("pinned_events") {
        let condition = Event::from_json(pinned["condition"].as_str().context("required value")?)?;
        let offer = Event::from_json(pinned["offer"].as_str().context("required value")?)?;
        return Ok((condition, offer, "pinned_events"));
    }
    if let Some(bundle_ref) = commit_content.get("archival_bundle") {
        let bytes = retrieve_external(dir, bundle_ref)?;
        let bundle: Value = serde_json::from_slice(&bytes)?;
        let items = bundle.as_array().context("archival bundle array")?;
        if items.len() != 2 {
            bail!("archival bundle length");
        }
        let mut condition = None;
        let mut offer = None;
        for item in items {
            let event = Event::from_json(item.as_str().context("archival bundle entry")?)?;
            match event.kind.as_u16() {
                39101 => condition = Some(event),
                39102 => offer = Some(event),
                _ => bail!("archival bundle kind"),
            }
        }
        return Ok((
            condition.context("archival condition missing")?,
            offer.context("archival offer missing")?,
            "archival_bundle",
        ));
    }
    bail!("commit has neither pinned_events nor archival_bundle");
}

fn resolve_ciphertext_document(dir: &Path, commit_content: &Value) -> Result<Value> {
    let tx_set = &commit_content["presigned_tx_set"];
    if tx_set.get("ciphertexts").is_some() {
        return Ok(tx_set.clone());
    }
    if tx_set.get("uri").is_some() {
        let bytes = retrieve_external(dir, tx_set)?;
        return Ok(serde_json::from_slice(&bytes)?);
    }
    bail!("presigned_tx_set has neither ciphertexts nor uri");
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

    let commit = read_event(dir, "commit.json")?;
    let commit_content: Value = serde_json::from_str(&commit.content)?;
    let (condition, offer, pinned_source) = resolve_pinned_events(dir, &commit_content)?;
    let submission = read_event(dir, "submission.json")?;
    let rubric = read_event(dir, "rubric-result.json")?;
    let rubric_rejected = read_event(dir, "rubric-result-rejected.json")?;
    let minimal_condition = read_event(dir, "minimal-condition.json")?;
    let minimal_offer = read_event(dir, "minimal-offer.json")?;
    let milestone_condition = read_event(dir, "milestone-condition.json")?;
    let escalation = read_event(dir, "escalation.json")?;
    let review = read_event(dir, "review-record.json")?;
    let no_delivery = read_event(dir, "no-delivery-attestation.json")?;

    for (name, event) in [
        ("condition", &condition),
        ("offer", &offer),
        ("commit", &commit),
        ("submission", &submission),
        ("rubric_result", &rubric),
        ("rubric_result_rejected", &rubric_rejected),
        ("minimal_condition", &minimal_condition),
        ("minimal_offer", &minimal_offer),
        ("milestone_condition", &milestone_condition),
        ("escalation", &escalation),
        ("review_record", &review),
        ("no_delivery_attestation", &no_delivery),
    ] {
        record(
            &format!("{name}_signature"),
            event.verify().map_err(|e| anyhow!(e.to_string())),
        );
    }
    record(
        "kinds",
        Ok(()).and_then(|_| {
            let expected = [
                (&condition, 39101),
                (&offer, 39102),
                (&commit, 4601),
                (&submission, 39103),
                (&rubric, 4602),
                (&escalation, 4603),
                (&review, 1),
                (&no_delivery, 1),
            ];
            for (event, kind) in expected {
                if event.kind.as_u16() != kind {
                    bail!("kind mismatch");
                }
            }
            Ok(())
        }),
    );

    record(
        "signers_and_tags",
        Ok(()).and_then(|_| {
            let expectations = [
                (&condition, &offeror, "won-condition", Some("won-video-001")),
                (&offer, &offeror, "won-offer", Some("won-video-001-offer")),
                (&commit, &offeror, "won-commit", None),
                (
                    &submission,
                    &submitter,
                    "won-submission",
                    Some("won-video-001-submission-v1"),
                ),
                (&rubric, &evaluator, "won-rubric-result", None),
                (&rubric_rejected, &evaluator, "won-rubric-result", None),
                (&escalation, &submitter, "won-escalation", None),
                (
                    &minimal_condition,
                    &offeror,
                    "won-condition",
                    Some("won-minimal-001"),
                ),
                (
                    &minimal_offer,
                    &offeror,
                    "won-offer",
                    Some("won-minimal-001-offer"),
                ),
                (
                    &milestone_condition,
                    &offeror,
                    "won-condition",
                    Some("won-milestone-001"),
                ),
            ];
            for (event, signer, type_tag, d_tag) in expectations {
                if event.pubkey != signer.public_key() {
                    bail!("unexpected signer");
                }
                if !event
                    .tags
                    .iter()
                    .any(|tag| tag.kind() == "t" && tag.content() == Some(type_tag))
                {
                    bail!("missing t tag");
                }
                if let Some(d_tag) = d_tag {
                    if !event
                        .tags
                        .iter()
                        .any(|tag| tag.kind() == "d" && tag.content() == Some(d_tag))
                    {
                        bail!("missing d tag");
                    }
                }
            }
            if review.pubkey != arbiter.public_key() {
                bail!("review signer");
            }
            if no_delivery.pubkey != evaluator.public_key() {
                bail!("attestation signer");
            }
            Ok(())
        }),
    );
    let condition_content: Value = serde_json::from_str(&condition.content)?;
    let offer_content: Value = serde_json::from_str(&offer.content)?;
    let submission_content: Value = serde_json::from_str(&submission.content)?;
    let rubric_content: Value = serde_json::from_str(&rubric.content)?;
    record(
        "commit_condition_hash",
        Ok(()).and_then(|_| {
            if commit_content["condition_hash"] != condition.id.to_hex() {
                bail!("condition hash");
            }
            Ok(())
        }),
    );
    record(
        "escalation_issue",
        Ok(()).and_then(|_| {
            let content: Value = serde_json::from_str(&escalation.content)?;
            let issue = content["issue"].as_str().ok_or_else(|| anyhow!("issue"))?;
            if !["evaluator_silence", "verdict_contest", "rail_mismatch"].contains(&issue) {
                bail!("unknown issue");
            }
            Ok(())
        }),
    );

    record(
        "condition_schema",
        Ok(()).and_then(|_| {
            if condition_content["relay_set"][0] != RELAY {
                bail!("relay_set");
            }
            if condition_content["commission"]["evaluation_deadline"] != EVAL_DEADLINE {
                bail!("evaluation_deadline");
            }
            if condition_content["commission"]["settlement"]["network"] != "bitcoin-regtest" {
                bail!("network");
            }
            if condition_content["deliverables"]
                .as_array()
                .map(|d| d.len())
                != Some(4)
            {
                bail!("deliverables");
            }
            Ok(())
        }),
    );
    record(
        "offer_pins_condition",
        Ok(()).and_then(|_| {
            let e = offer
                .tags
                .iter()
                .find(|t| t.kind() == "e")
                .ok_or_else(|| anyhow!("no e"))?;
            if e.content() != Some(condition.id.to_hex().as_str()) {
                bail!("offer e id");
            }
            if offer_content["expires_at"] != EXPIRY {
                bail!("expires_at");
            }
            Ok(())
        }),
    );
    record(
        "commit_countersignatures",
        verify_countersignatures(&condition, &commit_content, &submitter, &evaluator),
    );
    record(&format!("pinned_source_{pinned_source}"), Ok(()));
    record(
        "commit_references_pinned",
        Ok(()).and_then(|_| {
            for id in [offer.id.to_hex(), condition.id.to_hex()] {
                if !commit
                    .tags
                    .iter()
                    .any(|tag| tag.kind() == "e" && tag.content() == Some(id.as_str()))
                {
                    bail!("commit missing pinned reference");
                }
            }
            Ok(())
        }),
    );
    record(
        "commit_roles",
        Ok(()).and_then(|_| {
            let roles = &commit_content["roles"];
            if roles["submitter"] != submitter.public_key().to_hex() {
                bail!("submitter role");
            }
            if roles["evaluator"] != evaluator.public_key().to_hex() {
                bail!("evaluator role");
            }
            if roles["human_arbiter"] != arbiter.public_key().to_hex() {
                bail!("human arbiter role");
            }
            Ok(())
        }),
    );
    record(
        "p_tags_nip01_shape",
        Ok(()).and_then(|_| {
            for event in [&commit, &submission, &rubric, &escalation] {
                for tag in event.tags.iter().filter(|tag| tag.kind() == "p") {
                    if tag.as_slice().len() > 3 {
                        bail!("p tag carries a non-NIP-01 annotation");
                    }
                }
            }
            Ok(())
        }),
    );
    record(
        "submission_matches_condition",
        Ok(()).and_then(|_| {
            let required: Vec<String> = condition_content["deliverables"]
                .as_array()
                .context("required value")?
                .iter()
                .map(|d| Ok(d["id"].as_str().context("required value")?.to_string()))
                .collect::<Result<_>>()?;
            let submitted: Vec<String> = submission_content["deliverables"]
                .as_array()
                .context("required value")?
                .iter()
                .map(|d| Ok(d["id"].as_str().context("required value")?.to_string()))
                .collect::<Result<_>>()?;
            if required != submitted {
                bail!("deliverable ids differ");
            }
            Ok(())
        }),
    );
    record(
        "rubric_verdict",
        Ok(()).and_then(|_| {
            if rubric_content["verdict"] != "satisfied" {
                bail!("verdict");
            }
            Ok(())
        }),
    );
    record(
        "escalation_references",
        Ok(()).and_then(|_| {
            let refs: Vec<String> = escalation
                .tags
                .iter()
                .filter(|t| t.kind() == "e")
                .filter_map(|t| t.content().map(String::from))
                .collect();
            for id in [
                condition.id.to_hex(),
                commit.id.to_hex(),
                submission.id.to_hex(),
                rubric.id.to_hex(),
            ] {
                if !refs.contains(&id) {
                    bail!("missing escalation ref");
                }
            }
            Ok(())
        }),
    );
    record(
        "review_record_references",
        Ok(()).and_then(|_| {
            let review_content: Value = serde_json::from_str(&review.content)?;
            if review_content["escalation"] != escalation.id.to_hex() {
                bail!("review escalation");
            }
            Ok(())
        }),
    );
    record(
        "no_delivery_attestation",
        Ok(()).and_then(|_| {
            let content: Value = serde_json::from_str(&no_delivery.content)?;
            if content["attestation"] != "no_delivery" {
                bail!("attestation");
            }
            if content["condition"] != condition.id.to_hex() {
                bail!("condition");
            }
            if content["commit"] != commit.id.to_hex() {
                bail!("commit");
            }
            Ok(())
        }),
    );

    let txset = read_json(dir, "txset.json")?;
    let ciphertext_document = resolve_ciphertext_document(dir, &commit_content)?;
    let ciphertexts = ciphertext_document["ciphertexts"]
        .as_array()
        .context("required value")?;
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
    if let Some(expected) = txset["plaintext"].as_str() {
        if expected != plaintext {
            bail!("txset plaintext mismatch");
        }
    }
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

    let witness_script = ScriptBuf::from_bytes(hex::decode(
        txset["witness_script_hex"]
            .as_str()
            .context("required value")?,
    )?);
    let sorted_pubkeys: Vec<BtcPublicKey> = txset["sorted_pubkeys"]
        .as_array()
        .context("required value")?
        .iter()
        .map(|value| {
            Ok(BtcPublicKey::from_slice(
                &hex::decode(value.as_str().context("required value")?)
                    .context("required value")?,
            )
            .context("required value")?)
        })
        .collect::<Result<Vec<_>>>()?;
    let escrow_offeror = BtcSecretKey::from_slice(&hex::decode(
        keys["escrow"]["offeror"]
            .as_str()
            .context("required value")?,
    )?)?;
    let escrow_submitter = BtcSecretKey::from_slice(&hex::decode(
        keys["escrow"]["submitter"]
            .as_str()
            .context("required value")?,
    )?)?;
    let escrow_evaluator = BtcSecretKey::from_slice(&hex::decode(
        keys["escrow"]["evaluator"]
            .as_str()
            .context("required value")?,
    )?)?;
    let secp = Secp256k1::new();
    let commission = &condition_content["commission"];
    let escrow_total = commission["settlement"]["escrow_total"]
        .as_u64()
        .ok_or_else(|| anyhow!("escrow_total"))?;
    let amount = commission["amount"]
        .as_u64()
        .ok_or_else(|| anyhow!("amount"))?;
    let fee = commission["fee"]["amount"]
        .as_u64()
        .ok_or_else(|| anyhow!("fee"))?;
    let network_fee_cap = commission["settlement"]["network_fee_cap"]
        .as_u64()
        .ok_or_else(|| anyhow!("network_fee_cap"))?;
    let refund_timelock = commission["refund_timelock"]
        .as_u64()
        .ok_or_else(|| anyhow!("refund_timelock"))?;
    let addresses = PayoutAddresses {
        offeror: Address::from_str(
            commission["change_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(Network::Regtest)?,
        submitter: Address::from_str(
            commission["payout_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(Network::Regtest)?,
        evaluator: Address::from_str(
            commission["fee"]["payout_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(Network::Regtest)?,
    };
    let ctx = SettlementContext {
        outpoint: OutPoint {
            txid: txset["funding_txid"]
                .as_str()
                .context("required value")?
                .parse()?,
            vout: 0,
        },
        witness_script: witness_script.clone(),
        sorted_pubkeys: sorted_pubkeys.clone(),
        offeror_pub: btc_public(&secp, &escrow_offeror),
        submitter_pub: btc_public(&secp, &escrow_submitter),
        evaluator_pub: btc_public(&secp, &escrow_evaluator),
        addresses,
        escrow_total,
        amount,
        fee,
        network_fee_cap,
        refund_timelock,
    };

    let funding_tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
        txset["funding_tx_hex"].as_str().context("required value")?,
    )?)?;
    record(
        "funding_binding",
        Ok(()).and_then(|_| {
            if funding_tx.compute_txid().to_string()
                != txset["funding_txid"].as_str().context("required value")?
            {
                bail!("funding txid");
            }
            if funding_tx.output[0].value != Amount::from_sat(ctx.escrow_total) {
                bail!("funding value");
            }
            if funding_tx.output[0].script_pubkey != witness_script.to_p2wsh() {
                bail!("funding script");
            }
            if commit_content["funding"]["ref"]
                != txset["funding_txid"].as_str().context("required value")?
            {
                bail!("commit funding ref");
            }
            Ok(())
        }),
    );
    record(
        "condition_escrow_binding",
        Ok(()).and_then(|_| {
            let settlement = &condition_content["commission"]["settlement"];
            let mut keys = Vec::new();
            for role in ["offeror", "submitter", "evaluator"] {
                let hex_key = settlement["escrow_keys"][role]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing escrow key"))?;
                keys.push(BtcPublicKey::from_slice(&hex::decode(hex_key)?)?);
            }
            let (derived_script, derived_sorted) = multisig_script(&keys);
            if derived_script != witness_script {
                bail!("witness script does not match condition");
            }
            if derived_sorted != sorted_pubkeys {
                bail!("sorted pubkeys do not match condition");
            }
            Ok(())
        }),
    );
    let txset_plain: Value = serde_json::from_str(&plaintext)?;
    for (field, row, required) in [
        (
            "satisfied",
            "satisfied",
            vec![ctx.evaluator_pub, ctx.offeror_pub],
        ),
        ("rejected", "rejected", vec![ctx.evaluator_pub]),
        ("timeout_refund", "timeout", vec![ctx.submitter_pub]),
    ] {
        let result = (|| -> Result<()> {
            let bytes = base64::engine::general_purpose::STANDARD.decode(
                txset_plain[field]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing psbt"))?,
            )?;
            let psbt = Psbt::deserialize(&bytes)?;
            check_shape(&psbt.unsigned_tx, row, &ctx)?;
            for pubkey in required {
                verify_partial_signature(&psbt, &pubkey, &ctx.witness_script, ctx.escrow_total)?;
            }
            Ok(())
        })();
        record(&format!("psbt_{field}_presigned"), result);
    }

    for (name, row) in [
        ("satisfied", "satisfied"),
        ("rejected", "rejected"),
        ("timeout", "timeout"),
    ] {
        let settlement = read_json(dir, &format!("settlement-{name}.json"))?;
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            settlement["tx_hex"].as_str().context("required value")?,
        )?)?;
        record(
            &format!("settlement_{name}"),
            validate_settlement(&tx, row, &ctx),
        );
    }

    let negative = read_json(dir, "negative-cases.json")?;
    for case in negative["cases"].as_array().context("required value")? {
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            case["tx_hex"].as_str().context("required value")?,
        )?)?;
        let row = case["row"].as_str().context("required value")?;
        let expected = case["expected_error"].as_str().context("required value")?;
        let result = validate_settlement(&tx, row, &ctx);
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
        "client": "won-client-a",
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

fn verify_countersignatures(
    condition: &Event,
    commit_content: &Value,
    submitter: &Keys,
    evaluator: &Keys,
) -> Result<()> {
    let secp = Secp256k1::new();
    let msg = Message::from_digest_slice(condition.id.as_bytes())?;
    for (role, keys) in [("submitter", submitter), ("evaluator", evaluator)] {
        let sig_hex = commit_content["countersignatures"][role]
            .as_str()
            .ok_or_else(|| anyhow!("missing countersignature"))?;
        let sig = bitcoin::secp256k1::schnorr::Signature::from_slice(&hex::decode(sig_hex)?)?;
        let xonly = bitcoin::secp256k1::XOnlyPublicKey::from_slice(&keys.public_key().to_bytes())?;
        secp.verify_schnorr(&sig, &msg, &xonly)?;
    }
    Ok(())
}

/// Replace the scenario's secret keys with public keys only, for sharing.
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
/// implementation used by client A.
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
                        if let Err(error) = event.verify() {
                            println!("micro-NIP event signature invalid: {error}");
                            failures += 1;
                        }
                        let reserialized: Value =
                            serde_json::from_str(&event.as_json()).expect("reserialize");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> SettlementContext {
        let secp = Secp256k1::new();
        let offeror = btc_secret(5);
        let submitter = btc_secret(6);
        let evaluator = btc_secret(7);
        SettlementContext {
            outpoint: OutPoint {
                txid: Txid::all_zeros(),
                vout: 0,
            },
            witness_script: ScriptBuf::new(),
            sorted_pubkeys: Vec::new(),
            offeror_pub: btc_public(&secp, &offeror),
            submitter_pub: btc_public(&secp, &submitter),
            evaluator_pub: btc_public(&secp, &evaluator),
            addresses: PayoutAddresses {
                offeror: payout_address(&offeror),
                submitter: payout_address(&submitter),
                evaluator: payout_address(&evaluator),
            },
            escrow_total: 1_000,
            amount: 100,
            fee: 10,
            network_fee_cap: 5,
            refund_timelock: 500_000_000,
        }
    }

    #[test]
    fn shape_uses_condition_terms() {
        let ctx = test_context();
        let mut tx = Transaction {
            version: BtcVersion::TWO,
            lock_time: LockTime::ZERO,
            input: vec![TxIn {
                previous_output: ctx.outpoint,
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: Witness::new(),
            }],
            output: expected_outputs("satisfied", &ctx, 5),
        };
        assert!(check_shape(&tx, "satisfied", &ctx).is_ok());
        tx.output[0].value = Amount::from_sat(99);
        assert!(check_shape(&tx, "satisfied", &ctx).is_err());
    }
}
