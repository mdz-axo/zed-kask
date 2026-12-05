//! WoN interoperability client B.
//!
//! Independent verifier for the WoN draft scenario. Event parsing and
//! signature verification use `hkask-nostr-core`; settlement parsing and
//! payout checks are implemented separately from client A. No network, no
//! real sats.

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use bitcoin::absolute::LockTime;
use bitcoin::address::Address;
use bitcoin::blockdata::script::Builder;
use bitcoin::ecdsa::Signature as EcdsaSignature;
use bitcoin::hashes::Hash;
use bitcoin::key::PublicKey as BtcPublicKey;
use bitcoin::opcodes::all::{OP_CHECKMULTISIG, OP_PUSHNUM_2, OP_PUSHNUM_3};
use bitcoin::psbt::Psbt;
use bitcoin::secp256k1::{Message, Secp256k1};
use bitcoin::sighash::{EcdsaSighashType, SighashCache};
use bitcoin::{Amount, OutPoint, ScriptBuf, Sequence, Transaction, TxOut};
use hkask_nostr_core::{Event as HEvent, verify_schnorr};
use nostr::prelude::{Keys, nip44};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;


pub fn run() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let dir = PathBuf::from(args.next().unwrap_or_else(|| "scenario".to_string()));
    if command != "verify" {
        bail!("usage: won-client-b verify <scenario-dir>");
    }
    verify(&dir)
}

fn read_json(dir: &Path, name: &str) -> Result<Value> {
    let path = dir.join(name);
    let bytes = fs::read(&path).with_context(|| format!("read {}", path.display()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn read_event(dir: &Path, name: &str) -> Result<HEvent> {
    let path = dir.join(name);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    HEvent::from_json(&text).map_err(|error| anyhow!("{name}: {error}"))
}

fn has_tag(event: &HEvent, name: &str, value: &str) -> bool {
    event.tags().iter().any(|tag| {
        tag.first().map(String::as_str) == Some(name)
            && tag.get(1).map(String::as_str) == Some(value)
    })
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

struct PayoutAddresses {
    offeror: Address,
    submitter: Address,
    evaluator: Address,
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

fn check_shape(tx: &Transaction, row: &str, ctx: &SettlementContext) -> Result<()> {
    if tx.input.len() != 1 {
        bail!("input count");
    }
    if tx.input[0].previous_output != ctx.outpoint {
        bail!("outpoint mismatch");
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

fn check_settlement(tx: &Transaction, row: &str, ctx: &SettlementContext) -> Result<()> {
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
        let mut matched = None;
        for pubkey in &ctx.sorted_pubkeys {
            if secp
                .verify_ecdsa(&msg, &signature.signature, &pubkey.inner)
                .is_ok()
            {
                matched = Some(*pubkey);
                break;
            }
        }
        signers.push(matched.ok_or_else(|| anyhow!("signature {index} not from escrow keys"))?);
    }
    let mut sorted_signers = signers.clone();
    sorted_signers.sort_by_key(|key| key.to_bytes());
    if signers != sorted_signers {
        bail!("signature order");
    }
    let mut expected_pair = match row {
        "satisfied" => vec![ctx.submitter_pub, ctx.evaluator_pub],
        "rejected" => vec![ctx.offeror_pub, ctx.evaluator_pub],
        "timeout" => vec![ctx.offeror_pub, ctx.submitter_pub],
        _ => bail!("unknown row"),
    };
    expected_pair.sort_by_key(|key| key.to_bytes());
    if signers != expected_pair {
        bail!("wrong signer set");
    }
    Ok(())
}

fn derive_witness_script(pubkeys: &[BtcPublicKey]) -> (ScriptBuf, Vec<BtcPublicKey>) {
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
    let offeror = Keys::parse(keys["nostr"]["offeror"].as_str().unwrap())?;
    let submitter = Keys::parse(keys["nostr"]["submitter"].as_str().unwrap())?;
    let evaluator = Keys::parse(keys["nostr"]["evaluator"].as_str().unwrap())?;
    let arbiter = Keys::parse(keys["nostr"]["arbiter"].as_str().unwrap())?;

    let condition = read_event(dir, "condition.json")?;
    let offer = read_event(dir, "offer.json")?;
    let commit = read_event(dir, "commit.json")?;
    let submission = read_event(dir, "submission.json")?;
    let rubric = read_event(dir, "rubric-result.json")?;
    let escalation = read_event(dir, "escalation.json")?;
    let review = read_event(dir, "review-record.json")?;
    let no_delivery = read_event(dir, "no-delivery-attestation.json")?;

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
                if event.kind() != kind {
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
                (&submission, &submitter, "won-submission", Some("won-video-001-submission-v1")),
                (&rubric, &evaluator, "won-rubric-result", None),
                (&escalation, &submitter, "won-escalation", None),
            ];
            for (event, signer, type_tag, d_tag) in expectations {
                if event.pubkey() != &signer.public_key().to_bytes() {
                    bail!("unexpected signer");
                }
                if !has_tag(event, "t", type_tag) {
                    bail!("missing t tag");
                }
                if let Some(d_tag) = d_tag {
                    if !has_tag(event, "d", d_tag) {
                        bail!("missing d tag");
                    }
                }
            }
            if review.pubkey() != &arbiter.public_key().to_bytes() {
                bail!("review signer");
            }
            if no_delivery.pubkey() != &evaluator.public_key().to_bytes() {
                bail!("attestation signer");
            }
            Ok(())
        }),
    );
    record(
        "escalation_issue",
        Ok(()).and_then(|_| {
            let content: Value = serde_json::from_str(escalation.content())?;
            let issue = content["issue"].as_str().ok_or_else(|| anyhow!("issue"))?;
            if !["evaluator_silence", "verdict_contest", "rail_mismatch"].contains(&issue) {
                bail!("unknown issue");
            }
            Ok(())
        }),
    );

    record(
        "condition_id_matches_commit_hash",
        Ok(()).and_then(|_| {
            let commit_content: Value = serde_json::from_str(commit.content())?;
            if commit_content["condition_hash"] != hex::encode(condition.id()) {
                bail!("condition hash");
            }
            Ok(())
        }),
    );
    record(
        "offer_references",
        Ok(()).and_then(|_| {
            if !has_tag(&offer, "e", &hex::encode(condition.id())) {
                bail!("offer does not reference condition");
            }
            let coordinate = format!(
                "39101:{}:won-video-001",
                hex::encode(offeror.public_key().to_bytes())
            );
            if !has_tag(&offer, "a", &coordinate) {
                bail!("offer coordinate");
            }
            Ok(())
        }),
    );
    record(
        "commit_references",
        Ok(()).and_then(|_| {
            for id in [hex::encode(offer.id()), hex::encode(condition.id())] {
                if !has_tag(&commit, "e", &id) {
                    bail!("commit missing e reference");
                }
            }
            Ok(())
        }),
    );
    record(
        "submission_references",
        Ok(()).and_then(|_| {
            for id in [hex::encode(offer.id()), hex::encode(commit.id())] {
                if !has_tag(&submission, "e", &id) {
                    bail!("submission missing e reference");
                }
            }
            Ok(())
        }),
    );
    record(
        "rubric_references",
        Ok(()).and_then(|_| {
            for id in [hex::encode(submission.id()), hex::encode(condition.id())] {
                if !has_tag(&rubric, "e", &id) {
                    bail!("rubric missing e reference");
                }
            }
            Ok(())
        }),
    );
    record(
        "escalation_references",
        Ok(()).and_then(|_| {
            for id in [
                hex::encode(condition.id()),
                hex::encode(commit.id()),
                hex::encode(submission.id()),
                hex::encode(rubric.id()),
            ] {
                if !has_tag(&escalation, "e", &id) {
                    bail!("escalation missing e reference");
                }
            }
            Ok(())
        }),
    );
    record(
        "review_record_references",
        Ok(()).and_then(|_| {
            if !has_tag(&review, "e", &hex::encode(escalation.id())) {
                bail!("review does not reference escalation");
            }
            Ok(())
        }),
    );
    record(
        "no_delivery_attestation",
        Ok(()).and_then(|_| {
            let content: Value = serde_json::from_str(no_delivery.content())?;
            if content["attestation"] != "no_delivery" {
                bail!("attestation type");
            }
            if content["condition"] != hex::encode(condition.id()) {
                bail!("attestation condition");
            }
            if content["commit"] != hex::encode(commit.id()) {
                bail!("attestation commit");
            }
            Ok(())
        }),
    );

    let commit_content: Value = serde_json::from_str(commit.content())?;
    record(
        "countersignatures",
        Ok(()).and_then(|_| {
            for (role, keys) in [("submitter", &submitter), ("evaluator", &evaluator)] {
                let sig_hex = commit_content["countersignatures"][role]
                    .as_str()
                    .ok_or_else(|| anyhow!("missing countersignature"))?;
                let sig: [u8; 64] = hex::decode(sig_hex)?
                    .try_into()
                    .map_err(|_| anyhow!("signature length"))?;
                verify_schnorr(&keys.public_key().to_bytes(), condition.id(), &sig)?;
            }
            Ok(())
        }),
    );
    record(
        "pinned_events",
        Ok(()).and_then(|_| {
            let pinned_condition = HEvent::from_json(
                commit_content["pinned_events"]["condition"]
                    .as_str()
                    .ok_or_else(|| anyhow!("pinned condition missing"))?,
            )?;
            let pinned_offer = HEvent::from_json(
                commit_content["pinned_events"]["offer"]
                    .as_str()
                    .ok_or_else(|| anyhow!("pinned offer missing"))?,
            )?;
            if pinned_condition.id() != condition.id() || pinned_offer.id() != offer.id() {
                bail!("pinned ids differ");
            }
            Ok(())
        }),
    );

    let txset = read_json(dir, "txset.json")?;
    let plaintext = txset["plaintext"].as_str().unwrap();
    if commit_content["presigned_tx_set"]["encoding"] != "nip44" {
        bail!("presigned_tx_set encoding");
    }
    let ciphertexts = commit_content["presigned_tx_set"]["ciphertexts"]
        .as_array()
        .ok_or_else(|| anyhow!("ciphertexts missing"))?;
    for (role, recipient) in [
        ("submitter", &submitter),
        ("evaluator", &evaluator),
        ("human_arbiter", &arbiter),
    ] {
        let entry = ciphertexts
            .iter()
            .find(|entry| entry["role"] == role)
            .ok_or_else(|| anyhow!("missing role"))?;
        if entry["recipient"] != recipient.public_key().to_hex() {
            bail!("recipient field mismatch for {role}");
        }
        let decrypted = nip44::decrypt(
            recipient.secret_key(),
            &offeror.public_key(),
            entry["ciphertext"].as_str().unwrap(),
        )?;
        if decrypted != plaintext {
            bail!("plaintext mismatch for {role}");
        }
    }
    record("nip44_recipient_set", Ok(()));
    let outsider = Keys::parse(&hex::encode([99u8; 32]))?;
    let outsider_result = nip44::decrypt(
        outsider.secret_key(),
        &offeror.public_key(),
        ciphertexts[0]["ciphertext"].as_str().unwrap(),
    );
    record(
        "nip44_non_recipient_refused",
        if outsider_result.is_err() {
            Ok(())
        } else {
            bail!("outsider decrypted")
        },
    );

    let witness_script =
        ScriptBuf::from_bytes(hex::decode(txset["witness_script_hex"].as_str().unwrap())?);
    let sorted_pubkeys: Vec<BtcPublicKey> = txset["sorted_pubkeys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| {
            BtcPublicKey::from_slice(&hex::decode(value.as_str().unwrap()).unwrap()).unwrap()
        })
        .collect();
    let escrow_offeror = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
        keys["escrow"]["offeror"].as_str().unwrap(),
    )?)?;
    let escrow_submitter = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
        keys["escrow"]["submitter"].as_str().unwrap(),
    )?)?;
    let escrow_evaluator = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
        keys["escrow"]["evaluator"].as_str().unwrap(),
    )?)?;
    let secp = Secp256k1::new();
    let condition_content: Value = serde_json::from_str(condition.content())?;
    let commission = &condition_content["commission"];
    let escrow_total = commission["settlement"]["escrow_total"]
        .as_u64()
        .ok_or_else(|| anyhow!("escrow_total"))?;
    let amount = commission["amount"].as_u64().ok_or_else(|| anyhow!("amount"))?;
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
        offeror: Address::from_str(commission["change_address"].as_str().unwrap())?
            .require_network(bitcoin::Network::Regtest)?,
        submitter: Address::from_str(commission["payout_address"].as_str().unwrap())?
            .require_network(bitcoin::Network::Regtest)?,
        evaluator: Address::from_str(
            commission["fee"]["payout_address"].as_str().unwrap(),
        )?
        .require_network(bitcoin::Network::Regtest)?,
    };
    let ctx = SettlementContext {
        outpoint: OutPoint {
            txid: txset["funding_txid"].as_str().unwrap().parse()?,
            vout: 0,
        },
        witness_script,
        sorted_pubkeys,
        offeror_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_offeror, bitcoin::Network::Regtest),
        ),
        submitter_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_submitter, bitcoin::Network::Regtest),
        ),
        evaluator_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_evaluator, bitcoin::Network::Regtest),
        ),
        addresses,
        escrow_total,
        amount,
        fee,
        network_fee_cap,
        refund_timelock,
    };

    let funding_tx: Transaction = bitcoin::consensus::encode::deserialize(
        &hex::decode(txset["funding_tx_hex"].as_str().unwrap())?,
    )?;
    record(
        "funding_binding",
        Ok(()).and_then(|_| {
            if funding_tx.compute_txid().to_string() != txset["funding_txid"].as_str().unwrap() {
                bail!("funding txid");
            }
            if funding_tx.output[0].value != Amount::from_sat(ctx.escrow_total) {
                bail!("funding value");
            }
            if funding_tx.output[0].script_pubkey != ctx.witness_script.to_p2wsh() {
                bail!("funding script");
            }
            if commit_content["funding"]["ref"] != txset["funding_txid"].as_str().unwrap() {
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
            let (derived_script, derived_sorted) = derive_witness_script(&keys);
            if derived_script != ctx.witness_script {
                bail!("witness script does not match condition");
            }
            if derived_sorted != ctx.sorted_pubkeys {
                bail!("sorted pubkeys do not match condition");
            }
            Ok(())
        }),
    );
    let txset_plain: Value = serde_json::from_str(plaintext)?;
    for (field, row, required) in [
        ("satisfied", "satisfied", vec![ctx.evaluator_pub, ctx.offeror_pub]),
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
            settlement["tx_hex"].as_str().unwrap(),
        )?)?;
        record(
            &format!("settlement_{name}"),
            check_settlement(&tx, row, &ctx),
        );
    }

    let negative = read_json(dir, "negative-cases.json")?;
    for case in negative["cases"].as_array().unwrap() {
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            case["tx_hex"].as_str().unwrap(),
        )?)?;
        let row = case["row"].as_str().unwrap();
        let expected = case["expected_error"].as_str().unwrap();
        let result = check_settlement(&tx, row, &ctx);
        let pass = match &result {
            Ok(()) => false,
            Err(error) => error.to_string().contains(expected),
        };
        if !pass {
            failures += 1;
        }
        checks.push(json!({
            "check": format!("negative_{}", case["name"].as_str().unwrap()),
            "pass": pass,
            "detail": match result {
                Ok(()) => "unexpectedly valid".to_string(),
                Err(error) => error.to_string(),
            }
        }));
    }

    let report = json!({
        "client": "won-client-b",
        "version": env!("CARGO_PKG_VERSION"),
        "event_implementation": "hkask-nostr-core",
        "checks": checks,
        "failures": failures,
        "pass": failures == 0
    });
    let path = dir.join("report-b.json");
    fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "client B: {} checks, {} failures",
        report["checks"].as_array().unwrap().len(),
        failures
    );
    if failures > 0 {
        bail!("client B verification failed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> SettlementContext {
        let secp = Secp256k1::new();
        let offeror = bitcoin::secp256k1::SecretKey::from_slice(&[5u8; 32]).unwrap();
        let submitter = bitcoin::secp256k1::SecretKey::from_slice(&[6u8; 32]).unwrap();
        let evaluator = bitcoin::secp256k1::SecretKey::from_slice(&[7u8; 32]).unwrap();
        let address = |sk: &bitcoin::secp256k1::SecretKey| {
            let private = bitcoin::PrivateKey::new(*sk, bitcoin::Network::Regtest);
            let compressed =
                bitcoin::key::CompressedPublicKey::from_private_key(&Secp256k1::new(), &private)
                    .unwrap();
            Address::p2wpkh(&compressed, bitcoin::address::KnownHrp::Regtest)
        };
        SettlementContext {
            outpoint: OutPoint {
                txid: bitcoin::Txid::all_zeros(),
                vout: 0,
            },
            witness_script: ScriptBuf::new(),
            sorted_pubkeys: Vec::new(),
            offeror_pub: BtcPublicKey::from_private_key(
                &secp,
                &bitcoin::PrivateKey::new(offeror, bitcoin::Network::Regtest),
            ),
            submitter_pub: BtcPublicKey::from_private_key(
                &secp,
                &bitcoin::PrivateKey::new(submitter, bitcoin::Network::Regtest),
            ),
            evaluator_pub: BtcPublicKey::from_private_key(
                &secp,
                &bitcoin::PrivateKey::new(evaluator, bitcoin::Network::Regtest),
            ),
            addresses: PayoutAddresses {
                offeror: address(&offeror),
                submitter: address(&submitter),
                evaluator: address(&evaluator),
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
            version: bitcoin::transaction::Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![bitcoin::TxIn {
                previous_output: ctx.outpoint,
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: bitcoin::Witness::new(),
            }],
            output: expected_outputs("satisfied", &ctx, 5),
        };
        assert!(check_shape(&tx, "satisfied", &ctx).is_ok());
        tx.output[0].value = Amount::from_sat(99);
        assert!(check_shape(&tx, "satisfied", &ctx).is_err());
    }
}
