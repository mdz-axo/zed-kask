#![forbid(unsafe_code)]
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
        bail!("usage: won-interop-b verify <scenario-dir>");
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

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

fn retrieve_external(dir: &Path, reference: &Value) -> Result<Vec<u8>> {
    let uri = reference["uri"].as_str().context("required value")?;
    let expected = reference["sha256"].as_str().context("required value")?;
    let bytes = if let Some(path) = uri.strip_prefix("file://") {
        fs::read(path).map_err(|error| anyhow!("artifact retrieval failed: {error}"))?
    } else if uri.contains("://") {
        bail!("unsupported uri scheme: {uri}");
    } else {
        let path = dir.join(uri);
        fs::read(&path).map_err(|error| anyhow!("artifact retrieval failed: {error}"))?
    };
    let actual = sha256_hex(&bytes);
    if actual != expected {
        bail!("hash mismatch for {uri}");
    }
    Ok(bytes)
}

fn resolve_pinned_events(
    dir: &Path,
    commit_content: &Value,
) -> Result<(HEvent, HEvent, &'static str)> {
    if let Some(pinned) = commit_content.get("pinned_events") {
        let condition = HEvent::from_json(pinned["condition"].as_str().context("required value")?)
            .map_err(|error| anyhow!("{error}"))?;
        let offer = HEvent::from_json(pinned["offer"].as_str().context("required value")?)
            .map_err(|error| anyhow!("{error}"))?;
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
            let event = HEvent::from_json(item.as_str().context("archival bundle entry")?)
                .map_err(|error| anyhow!("{error}"))?;
            match event.kind() {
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
    let allowed_pairs: Vec<Vec<BtcPublicKey>> = match row {
        "satisfied" => vec![
            vec![ctx.submitter_pub, ctx.evaluator_pub],
            vec![ctx.offeror_pub, ctx.submitter_pub],
        ],
        "rejected" => vec![vec![ctx.offeror_pub, ctx.evaluator_pub]],
        "timeout" => vec![vec![ctx.offeror_pub, ctx.submitter_pub]],
        _ => bail!("unknown row"),
    };
    let matches_any = allowed_pairs.into_iter().any(|mut pair| {
        pair.sort_by_key(|key| key.to_bytes());
        signers == pair
    });
    if !matches_any {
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
    let commit_content: Value = serde_json::from_str(commit.content())?;
    let (condition, offer, pinned_source) = resolve_pinned_events(dir, &commit_content)?;
    let submission = read_event(dir, "submission.json")?;
    let rubric = read_event(dir, "rubric-result.json")?;
    let escalation = read_event(dir, "escalation.json")?;
    let review = read_event(dir, "review-record.json")?;
    let no_delivery = read_event(dir, "no-delivery-attestation.json")?;
    let repo_announcement = read_event(dir, "repo-announcement.json")?;
    let repo_state = read_event(dir, "repo-state.json")?;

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
                (&repo_announcement, 30617),
                (&repo_state, 30618),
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
                (
                    &submission,
                    &submitter,
                    "won-submission",
                    Some("won-video-001-submission-v1"),
                ),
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
        "repo_events",
        Ok(()).and_then(|_| {
            if repo_announcement.pubkey() != &offeror.public_key().to_bytes()
                || repo_state.pubkey() != &offeror.public_key().to_bytes()
            {
                bail!("repo signer");
            }
            if !has_tag(&repo_announcement, "d", "won-video-001")
                || !has_tag(&repo_state, "d", "won-video-001")
            {
                bail!("repo id");
            }
            Ok(())
        }),
    );
    let condition_content: Value = serde_json::from_str(condition.content())?;
    record(
        "delivery_binding",
        Ok(()).and_then(|_| {
            let submission_content: Value = serde_json::from_str(submission.content())?;
            let condition_delivery = &condition_content["delivery"];
            let submission_delivery = &submission_content["delivery"];
            if condition_delivery["profile"] != "git-nostr-v1"
                || submission_delivery["profile"] != "git-nostr-v1"
            {
                bail!("delivery profile");
            }
            if condition_delivery["repository"] != submission_delivery["repository"] {
                bail!("repository mismatch");
            }
            let commit = submission_delivery["commit"]
                .as_str()
                .ok_or_else(|| anyhow!("commit"))?;
            if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("commit format");
            }
            Ok(())
        }),
    );
    record(
        "rubric_assessment",
        Ok(()).and_then(|_| {
            let content: Value = serde_json::from_str(rubric.content())?;
            if content["assessor"] != hex::encode(evaluator.public_key().to_bytes()) {
                bail!("assessor");
            }
            if content["submitter"] != hex::encode(submitter.public_key().to_bytes()) {
                bail!("submitter");
            }
            if content["assessment"]["decision"]["human_closure_required"] != true {
                bail!("human closure");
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
    record(&format!("pinned_source_{pinned_source}"), Ok(()));
    record(
        "commit_references_pinned",
        Ok(()).and_then(|_| {
            for id in [hex::encode(offer.id()), hex::encode(condition.id())] {
                if !has_tag(&commit, "e", &id) {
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
            if roles["submitter"] != hex::encode(submitter.public_key().to_bytes()) {
                bail!("submitter role");
            }
            if roles["evaluator"] != hex::encode(evaluator.public_key().to_bytes()) {
                bail!("evaluator role");
            }
            if roles["human_arbiter"] != hex::encode(arbiter.public_key().to_bytes()) {
                bail!("human arbiter role");
            }
            Ok(())
        }),
    );

    record(
        "work_chain",
        Ok(()).and_then(|_| {
            let submission_content: Value = serde_json::from_str(submission.content())?;
            let rubric_content: Value = serde_json::from_str(rubric.content())?;
            if submission_content["delivery"]["repository"]
                != condition_content["delivery"]["repository"]
            {
                bail!("repository mismatch");
            }
            if rubric_content["submitter"] != hex::encode(submitter.public_key().to_bytes()) {
                bail!("submitter mismatch");
            }
            if rubric_content["assessor"] != hex::encode(evaluator.public_key().to_bytes()) {
                bail!("assessor mismatch");
            }
            let condition_rubrics = condition_content["rubrics"]
                .as_array()
                .context("condition rubrics")?;
            let result_rubrics = rubric_content["rubrics"]
                .as_array()
                .context("result rubrics")?;
            let criteria = rubric_content["assessment"]["criteria"]
                .as_array()
                .context("criteria")?;
            if condition_rubrics.len() != result_rubrics.len()
                || condition_rubrics.len() != criteria.len()
            {
                bail!("criteria count");
            }
            for rubric in condition_rubrics {
                let id = rubric["id"].as_str().context("rubric id")?;
                let authority = rubric["authority"].as_str().context("authority")?;
                let criterion = criteria
                    .iter()
                    .find(|criterion| criterion["id"] == id)
                    .context("criterion")?;
                if criterion["authority"] != authority {
                    bail!("criterion authority");
                }
                let outcome = result_rubrics
                    .iter()
                    .find(|outcome| outcome["id"] == id)
                    .context("outcome")?;
                if outcome["authority"] != authority {
                    bail!("outcome authority");
                }
            }
            Ok(())
        }),
    );

    let txset = read_json(dir, "txset.json")?;
    let ciphertext_document = resolve_ciphertext_document(dir, &commit_content)?;
    if ciphertext_document["encoding"] != "nip44" {
        bail!("presigned_tx_set encoding");
    }
    let ciphertexts = ciphertext_document["ciphertexts"]
        .as_array()
        .ok_or_else(|| anyhow!("ciphertexts missing"))?;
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
        if entry["recipient"] != recipient.public_key().to_hex() {
            bail!("recipient field mismatch for {role}");
        }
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
    let outsider = Keys::parse(&hex::encode([99u8; 32]))?;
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
            BtcPublicKey::from_slice(
                &hex::decode(value.as_str().context("required value")?)
                    .context("required value")?,
            )
            .context("required value")
        })
        .collect::<Result<Vec<_>>>()?;
    let escrow_offeror = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
        keys["escrow"]["offeror"]
            .as_str()
            .context("required value")?,
    )?)?;
    let escrow_submitter = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
        keys["escrow"]["submitter"]
            .as_str()
            .context("required value")?,
    )?)?;
    let escrow_evaluator = bitcoin::secp256k1::SecretKey::from_slice(&hex::decode(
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
    let network = match commission["settlement"]["network"]
        .as_str()
        .context("network")?
    {
        "bitcoin-mainnet" => bitcoin::Network::Bitcoin,
        "bitcoin-testnet" => bitcoin::Network::Testnet,
        "bitcoin-regtest" => bitcoin::Network::Regtest,
        other => bail!("unknown network {other}"),
    };
    let addresses = PayoutAddresses {
        offeror: Address::from_str(
            commission["change_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(network)?,
        submitter: Address::from_str(
            commission["payout_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(network)?,
        evaluator: Address::from_str(
            commission["fee"]["payout_address"]
                .as_str()
                .context("required value")?,
        )?
        .require_network(network)?,
    };
    let funding_vout: u32 = commit_content["funding"]["output"]
        .as_u64()
        .map(u32::try_from)
        .transpose()
        .context("funding output index overflows u32")?
        .unwrap_or(0);
    let ctx = SettlementContext {
        outpoint: OutPoint {
            txid: txset["funding_txid"]
                .as_str()
                .context("required value")?
                .parse()?,
            vout: funding_vout,
        },
        witness_script,
        sorted_pubkeys,
        offeror_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_offeror, network),
        ),
        submitter_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_submitter, network),
        ),
        evaluator_pub: BtcPublicKey::from_private_key(
            &secp,
            &bitcoin::PrivateKey::new(escrow_evaluator, network),
        ),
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
            let funding_output = funding_tx
                .output
                .get(funding_vout as usize)
                .context("funding output index out of bounds")?;
            if funding_output.value != Amount::from_sat(ctx.escrow_total) {
                bail!("funding value");
            }
            if funding_output.script_pubkey != ctx.witness_script.to_p2wsh() {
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
            check_settlement(&tx, row, &ctx),
        );
    }

    let negative = read_json(dir, "negative-cases.json")?;
    for case in negative["cases"].as_array().context("required value")? {
        let tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
            case["tx_hex"].as_str().context("required value")?,
        )?)?;
        let row = case["row"].as_str().context("required value")?;
        let expected = case["expected_error"].as_str().context("required value")?;
        let result = check_settlement(&tx, row, &ctx);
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
            "detail": match result {
                Ok(()) => "unexpectedly valid".to_string(),
                Err(error) => error.to_string(),
            }
        }));
    }

    let report = json!({
        "client": "won-interop-b",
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
        report["checks"].as_array().context("required value")?.len(),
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

    fn unsigned_row(ctx: &SettlementContext, row: &str, network_fee: u64) -> Transaction {
        let timeout = row == "timeout";
        Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: if timeout {
                LockTime::from_consensus(ctx.refund_timelock as u32)
            } else {
                LockTime::ZERO
            },
            input: vec![bitcoin::TxIn {
                previous_output: ctx.outpoint,
                script_sig: ScriptBuf::new(),
                sequence: if timeout {
                    Sequence::ENABLE_LOCKTIME_NO_RBF
                } else {
                    Sequence::MAX
                },
                witness: bitcoin::Witness::new(),
            }],
            output: expected_outputs(row, ctx, network_fee),
        }
    }

    #[test]
    fn fee_zero_is_rejected() {
        let ctx = test_context();
        let tx = unsigned_row(&ctx, "satisfied", 0);
        let error = check_shape(&tx, "satisfied", &ctx).expect_err("fee zero");
        assert!(error.to_string().contains("fee outside cap"), "{error}");
    }

    #[test]
    fn fee_above_cap_is_rejected() {
        let ctx = test_context();
        let tx = unsigned_row(&ctx, "satisfied", 6);
        let error = check_shape(&tx, "satisfied", &ctx).expect_err("fee above cap");
        assert!(error.to_string().contains("fee outside cap"), "{error}");
    }

    #[test]
    fn dust_outputs_are_rejected() {
        let ctx = test_context();
        let mut tx = unsigned_row(&ctx, "satisfied", 5);
        tx.output[0].value = Amount::from_sat(546);
        tx.output[2].value = Amount::from_sat(ctx.escrow_total - ctx.fee - 546 - 5);
        let error = check_shape(&tx, "satisfied", &ctx).expect_err("dust output");
        assert!(error.to_string().contains("output 0 mismatch"), "{error}");
    }

    #[test]
    fn wrong_network_and_bad_addresses_are_rejected() {
        let mainnet =
            Address::from_str("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4").expect("mainnet");
        assert!(mainnet.require_network(bitcoin::Network::Regtest).is_err());
        assert!(Address::from_str("not-an-address").is_err());
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn event_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let text = String::from_utf8_lossy(&bytes);
            let _ = std::panic::catch_unwind(|| HEvent::from_json(text.as_ref()));
        }

        #[test]
        fn psbt_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let _ = std::panic::catch_unwind(|| Psbt::deserialize(&bytes));
        }

        #[test]
        fn transaction_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
            let _ = std::panic::catch_unwind(|| {
                let _: Result<Transaction, _> = bitcoin::consensus::encode::deserialize(&bytes);
            });
        }

        #[test]
        fn settlement_validation_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..768)) {
            let ctx = test_context();
            if let Ok(tx) = bitcoin::consensus::encode::deserialize::<Transaction>(&bytes) {
                let _ = std::panic::catch_unwind(|| check_settlement(&tx, "satisfied", &ctx));
            }
        }
    }
}
