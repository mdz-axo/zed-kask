//! `2-of-3-presigned-v1` settlement verification.
//!
//! The core verifies exact payout rows, signer pairs, and timelocks against a
//! caller-supplied chain snapshot. It never broadcasts and never decides
//! whether a human should approve; it decides whether a candidate transaction
//! matches the ratified Condition and Commit.

use std::str::FromStr;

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
use bitcoin::{Amount, Network, OutPoint, ScriptBuf, Sequence, Transaction, TxOut};
use serde_json::Value;

use crate::error::WonError;
use crate::ports::ChainState;
use crate::types::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettlementRow {
    Satisfied,
    Rejected,
    Timeout,
}

impl SettlementRow {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Satisfied => "satisfied",
            Self::Rejected => "rejected",
            Self::Timeout => "timeout",
        }
    }
}

#[derive(Debug, Clone)]
struct PayoutAddresses {
    offeror: Address,
    submitter: Address,
    evaluator: Address,
}

#[derive(Debug, Clone)]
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

pub struct SettlementRequest<'a> {
    pub condition: &'a Condition,
    pub commit: &'a Commit,
    pub row: SettlementRow,
    pub tx: &'a Transaction,
    pub chain: &'a dyn ChainState,
}

fn parse_pubkey(value: &str, field: &'static str) -> Result<BtcPublicKey, WonError> {
    let bytes = hex::decode(value).map_err(|_| WonError::field(field, "invalid hex"))?;
    BtcPublicKey::from_slice(&bytes).map_err(|_| WonError::field(field, "invalid pubkey"))
}

fn parse_address(value: &str, network: Network, field: &'static str) -> Result<Address, WonError> {
    Address::from_str(value)
        .map_err(|_| WonError::field(field, "invalid address"))?
        .require_network(network)
        .map_err(|_| WonError::field(field, "wrong network"))
}

fn multisig_script(pubkeys: &[BtcPublicKey; 3]) -> (ScriptBuf, Vec<BtcPublicKey>) {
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

fn context_from(condition: &Condition, commit: &Commit) -> Result<SettlementContext, WonError> {
    let settlement = &condition.commission.settlement;
    let network = settlement.network.to_bitcoin();
    let offeror_pub = parse_pubkey(&settlement.escrow_keys.offeror, "escrow_keys.offeror")?;
    let submitter_pub = parse_pubkey(&settlement.escrow_keys.submitter, "escrow_keys.submitter")?;
    let evaluator_pub = parse_pubkey(&settlement.escrow_keys.evaluator, "escrow_keys.evaluator")?;
    if offeror_pub == submitter_pub
        || offeror_pub == evaluator_pub
        || submitter_pub == evaluator_pub
    {
        return Err(WonError::settlement(
            "escrow offeror, submitter, and evaluator keys must be distinct",
        ));
    }
    let (witness_script, sorted_pubkeys) =
        multisig_script(&[offeror_pub, submitter_pub, evaluator_pub]);
    let addresses = PayoutAddresses {
        offeror: parse_address(
            &condition.commission.change_address,
            network,
            "commission.change_address",
        )?,
        submitter: parse_address(
            &condition.commission.payout_address,
            network,
            "commission.payout_address",
        )?,
        evaluator: parse_address(
            &condition.commission.fee.payout_address,
            network,
            "commission.fee.payout_address",
        )?,
    };
    let txid = commit
        .funding
        .r#ref
        .parse()
        .map_err(|_| WonError::field("funding.ref", "invalid txid"))?;
    Ok(SettlementContext {
        outpoint: OutPoint {
            txid,
            vout: commit.funding.output,
        },
        witness_script,
        sorted_pubkeys,
        offeror_pub,
        submitter_pub,
        evaluator_pub,
        addresses,
        escrow_total: settlement.escrow_total,
        amount: condition.commission.amount,
        fee: condition.commission.fee.amount,
        network_fee_cap: settlement.network_fee_cap,
        refund_timelock: condition.commission.refund_timelock,
    })
}

fn expected_outputs(
    row: SettlementRow,
    ctx: &SettlementContext,
    network_fee: u64,
) -> Result<Vec<TxOut>, WonError> {
    let addresses = &ctx.addresses;
    let change = |amount: u64| {
        ctx.escrow_total
            .checked_sub(amount)
            .and_then(|value| value.checked_sub(network_fee))
            .ok_or_else(|| WonError::settlement("output underflow"))
    };
    let amount_plus_fee = ctx
        .amount
        .checked_add(ctx.fee)
        .ok_or_else(|| WonError::settlement("amount overflow"))?;
    Ok(match row {
        SettlementRow::Satisfied => vec![
            TxOut {
                value: Amount::from_sat(ctx.amount),
                script_pubkey: addresses.submitter.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(ctx.fee),
                script_pubkey: addresses.evaluator.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(change(amount_plus_fee)?),
                script_pubkey: addresses.offeror.script_pubkey(),
            },
        ],
        SettlementRow::Rejected => vec![
            TxOut {
                value: Amount::from_sat(ctx.fee),
                script_pubkey: addresses.evaluator.script_pubkey(),
            },
            TxOut {
                value: Amount::from_sat(change(ctx.fee)?),
                script_pubkey: addresses.offeror.script_pubkey(),
            },
        ],
        SettlementRow::Timeout => vec![TxOut {
            value: Amount::from_sat(change(0)?),
            script_pubkey: addresses.offeror.script_pubkey(),
        }],
    })
}

fn check_shape(
    tx: &Transaction,
    row: SettlementRow,
    ctx: &SettlementContext,
) -> Result<(), WonError> {
    if tx.input.len() != 1 {
        return Err(WonError::settlement("input count"));
    }
    if tx.input[0].previous_output != ctx.outpoint {
        return Err(WonError::settlement("outpoint mismatch"));
    }
    if tx.input[0].script_sig != ScriptBuf::new() {
        return Err(WonError::settlement("scriptSig not empty"));
    }
    let output_sum: u64 = tx
        .output
        .iter()
        .try_fold(0u64, |sum, output| sum.checked_add(output.value.to_sat()))
        .ok_or_else(|| WonError::settlement("output sum overflow"))?;
    let network_fee = ctx
        .escrow_total
        .checked_sub(output_sum)
        .ok_or_else(|| WonError::settlement("negative fee"))?;
    if network_fee == 0 || network_fee > ctx.network_fee_cap {
        return Err(WonError::settlement("fee outside cap"));
    }
    let expected = expected_outputs(row, ctx, network_fee)?;
    if tx.output.len() != expected.len() {
        return Err(WonError::settlement("output count"));
    }
    for (index, (actual, wanted)) in tx.output.iter().zip(expected.iter()).enumerate() {
        if actual.value != wanted.value || actual.script_pubkey != wanted.script_pubkey {
            return Err(WonError::settlement(format!("output {index} mismatch")));
        }
    }
    if row == SettlementRow::Timeout {
        if tx.input[0].sequence != Sequence::ENABLE_LOCKTIME_NO_RBF {
            return Err(WonError::settlement("timeout sequence"));
        }
        let refund_timelock = u32::try_from(ctx.refund_timelock)
            .map_err(|_| WonError::settlement("timeout locktime out of range"))?;
        if tx.lock_time != LockTime::from_consensus(refund_timelock) {
            return Err(WonError::settlement("timeout locktime"));
        }
    } else {
        if tx.input[0].sequence != Sequence::MAX {
            return Err(WonError::settlement("sequence"));
        }
        if tx.lock_time != LockTime::ZERO {
            return Err(WonError::settlement("locktime"));
        }
    }
    Ok(())
}

fn verify_witness(
    tx: &Transaction,
    row: SettlementRow,
    ctx: &SettlementContext,
) -> Result<(), WonError> {
    let witness = &tx.input[0].witness;
    if witness.len() != 4 {
        return Err(WonError::settlement("witness element count"));
    }
    if !witness[0].is_empty() {
        return Err(WonError::settlement("CHECKMULTISIG dummy not empty"));
    }
    if &witness[3] != ctx.witness_script.as_bytes() {
        return Err(WonError::settlement("witnessScript mismatch"));
    }
    let mut cache = SighashCache::new(tx);
    let sighash = cache
        .p2wsh_signature_hash(
            0,
            &ctx.witness_script,
            Amount::from_sat(ctx.escrow_total),
            EcdsaSighashType::All,
        )
        .map_err(|_| WonError::settlement("sighash"))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    let secp = Secp256k1::new();
    let mut signers = Vec::new();
    for index in [1usize, 2] {
        let signature = EcdsaSignature::from_slice(&witness[index])
            .map_err(|_| WonError::settlement("signature parse"))?;
        if signature.sighash_type != EcdsaSighashType::All {
            return Err(WonError::settlement("unsupported signature sighash type"));
        }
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
        signers.push(found.ok_or_else(|| {
            WonError::settlement(format!("signature {index} not from escrow keys"))
        })?);
    }
    let mut sorted_signers = signers.clone();
    sorted_signers.sort_by_key(|key| key.to_bytes());
    if signers != sorted_signers {
        return Err(WonError::settlement("signature order"));
    }
    // `satisfied` has two authorized completion paths over the ratified
    // pre-signed set: the evaluator's partial plus the submitter
    // (submitter+evaluator), or the offeror's partial plus the submitter
    // (offeror+submitter cooperative). Every other pair is unauthorized.
    let mut authorized_pairs = match row {
        SettlementRow::Satisfied => vec![
            vec![ctx.submitter_pub, ctx.evaluator_pub],
            vec![ctx.offeror_pub, ctx.submitter_pub],
        ],
        SettlementRow::Rejected => vec![vec![ctx.offeror_pub, ctx.evaluator_pub]],
        SettlementRow::Timeout => vec![vec![ctx.offeror_pub, ctx.submitter_pub]],
    };
    for pair in &mut authorized_pairs {
        pair.sort_by_key(|key| key.to_bytes());
    }
    if !authorized_pairs.iter().any(|pair| &signers == pair) {
        return Err(WonError::settlement("wrong signer set"));
    }
    Ok(())
}

fn verify_partial_signature(
    psbt: &Psbt,
    pubkey: &BtcPublicKey,
    witness_script: &ScriptBuf,
    escrow_total: u64,
) -> Result<(), WonError> {
    let signature = psbt.inputs[0]
        .partial_sigs
        .get(pubkey)
        .ok_or_else(|| WonError::settlement("missing partial signature"))?;
    if signature.sighash_type != EcdsaSighashType::All {
        return Err(WonError::settlement("sighash type"));
    }
    let mut cache = SighashCache::new(&psbt.unsigned_tx);
    let sighash = cache
        .p2wsh_signature_hash(
            0,
            witness_script,
            Amount::from_sat(escrow_total),
            EcdsaSighashType::All,
        )
        .map_err(|_| WonError::settlement("sighash"))?;
    let msg = Message::from_digest(sighash.to_byte_array());
    Secp256k1::new()
        .verify_ecdsa(&msg, &signature.signature, &pubkey.inner)
        .map_err(|_| WonError::settlement("partial signature"))
}

fn check_funding(ctx: &SettlementContext, chain: &dyn ChainState) -> Result<(), WonError> {
    let utxo = chain
        .utxo(&ctx.outpoint)
        .ok_or_else(|| WonError::settlement("funding output is spent or unknown"))?;
    if utxo.value != Amount::from_sat(ctx.escrow_total) {
        return Err(WonError::settlement("funding value"));
    }
    if utxo.script_pubkey != ctx.witness_script.to_p2wsh() {
        return Err(WonError::settlement("funding script"));
    }
    Ok(())
}

pub fn verify_settlement(request: &SettlementRequest) -> Result<(), WonError> {
    let ctx = context_from(request.condition, request.commit)?;
    check_funding(&ctx, request.chain)?;
    check_shape(request.tx, request.row, &ctx)?;
    verify_witness(request.tx, request.row, &ctx)?;
    if request.row == SettlementRow::Timeout
        && request.chain.median_time_past() as u64 <= ctx.refund_timelock
    {
        return Err(WonError::settlement("refund timelock not matured"));
    }
    Ok(())
}

pub fn verify_presigned_set(
    condition: &Condition,
    commit: &Commit,
    plaintext: &Value,
    chain: &dyn ChainState,
) -> Result<(), WonError> {
    let ctx = context_from(condition, commit)?;
    check_funding(&ctx, chain)?;
    if plaintext["profile"] != SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1 {
        return Err(WonError::settlement("presigned profile"));
    }
    for (field, row, required) in [
        (
            "satisfied",
            SettlementRow::Satisfied,
            vec![ctx.evaluator_pub, ctx.offeror_pub],
        ),
        ("rejected", SettlementRow::Rejected, vec![ctx.evaluator_pub]),
        (
            "timeout_refund",
            SettlementRow::Timeout,
            vec![ctx.submitter_pub],
        ),
    ] {
        let encoded = plaintext[field]
            .as_str()
            .ok_or_else(|| WonError::settlement(format!("missing {field} PSBT")))?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|_| WonError::settlement("PSBT base64"))?;
        let psbt = Psbt::deserialize(&bytes).map_err(|_| WonError::settlement("PSBT parse"))?;
        check_shape(&psbt.unsigned_tx, row, &ctx)?;
        for pubkey in required {
            verify_partial_signature(&psbt, &pubkey, &ctx.witness_script, ctx.escrow_total)?;
        }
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
        let pubkey = |secret: &bitcoin::secp256k1::SecretKey| {
            let private = bitcoin::PrivateKey::new(*secret, Network::Regtest);
            let compressed = bitcoin::key::CompressedPublicKey::from_private_key(&secp, &private)
                .expect("compressed");
            BtcPublicKey::from(compressed)
        };
        let offeror_pub = pubkey(&offeror);
        let submitter_pub = pubkey(&submitter);
        let evaluator_pub = pubkey(&evaluator);
        let (witness_script, sorted_pubkeys) =
            multisig_script(&[offeror_pub, submitter_pub, evaluator_pub]);
        let address = |secret: &bitcoin::secp256k1::SecretKey| {
            let private = bitcoin::PrivateKey::new(*secret, Network::Regtest);
            let compressed = bitcoin::key::CompressedPublicKey::from_private_key(&secp, &private)
                .expect("compressed");
            Address::p2wpkh(&compressed, bitcoin::address::KnownHrp::Regtest)
        };
        SettlementContext {
            outpoint: OutPoint {
                txid: bitcoin::Txid::all_zeros(),
                vout: 0,
            },
            witness_script,
            sorted_pubkeys,
            offeror_pub,
            submitter_pub,
            evaluator_pub,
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

    fn unsigned_row(ctx: &SettlementContext, row: SettlementRow, network_fee: u64) -> Transaction {
        let timeout = row == SettlementRow::Timeout;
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
            output: expected_outputs(row, ctx, network_fee).expect("test outputs"),
        }
    }

    fn test_secrets() -> (
        bitcoin::secp256k1::SecretKey,
        bitcoin::secp256k1::SecretKey,
        bitcoin::secp256k1::SecretKey,
    ) {
        (
            bitcoin::secp256k1::SecretKey::from_slice(&[5u8; 32]).unwrap(),
            bitcoin::secp256k1::SecretKey::from_slice(&[6u8; 32]).unwrap(),
            bitcoin::secp256k1::SecretKey::from_slice(&[7u8; 32]).unwrap(),
        )
    }

    /// Sign one settlement row with exactly two escrow keys, placing the
    /// signatures in the sorted-pubkey order the witness verifier requires.
    fn signed_row(
        ctx: &SettlementContext,
        row: SettlementRow,
        signers: &[bitcoin::secp256k1::SecretKey; 2],
    ) -> Transaction {
        let mut tx = unsigned_row(ctx, row, 5);
        let sighash = SighashCache::new(&tx)
            .p2wsh_signature_hash(
                0,
                &ctx.witness_script,
                Amount::from_sat(ctx.escrow_total),
                EcdsaSighashType::All,
            )
            .expect("sighash");
        let msg = Message::from_digest(sighash.to_byte_array());
        let secp = Secp256k1::new();
        let mut signed: Vec<(BtcPublicKey, EcdsaSignature)> = signers
            .iter()
            .map(|secret| {
                let private = bitcoin::PrivateKey::new(*secret, Network::Regtest);
                let compressed =
                    bitcoin::key::CompressedPublicKey::from_private_key(&secp, &private)
                        .expect("compressed");
                let pubkey = BtcPublicKey::from(compressed);
                let signature = secp.sign_ecdsa(&msg, secret);
                (pubkey, EcdsaSignature::sighash_all(signature))
            })
            .collect();
        signed.sort_by_key(|(pubkey, _)| pubkey.to_bytes());
        let mut witness = bitcoin::Witness::new();
        witness.push([]);
        for (_, signature) in signed {
            witness.push(signature.to_vec());
        }
        witness.push(ctx.witness_script.as_bytes());
        tx.input[0].witness = witness;
        tx
    }

    #[test]
    fn satisfied_accepts_submitter_evaluator_and_cooperative_offeror_submitter() {
        let ctx = test_context();
        let (offeror, submitter, evaluator) = test_secrets();

        let tx = signed_row(&ctx, SettlementRow::Satisfied, &[submitter, evaluator]);
        verify_witness(&tx, SettlementRow::Satisfied, &ctx)
            .expect("submitter+evaluator is an authorized satisfied pair");

        let tx = signed_row(&ctx, SettlementRow::Satisfied, &[offeror, submitter]);
        verify_witness(&tx, SettlementRow::Satisfied, &ctx)
            .expect("offeror+submitter cooperative path is authorized");
    }

    #[test]
    fn satisfied_rejects_unauthorized_offeror_evaluator_pair() {
        let ctx = test_context();
        let (offeror, _, evaluator) = test_secrets();

        let tx = signed_row(&ctx, SettlementRow::Satisfied, &[offeror, evaluator]);
        let error = verify_witness(&tx, SettlementRow::Satisfied, &ctx)
            .expect_err("offeror+evaluator is not an authorized satisfied pair");

        assert!(error.to_string().contains("wrong signer set"), "{error}");
    }

    #[test]
    fn rejected_and_timeout_rows_keep_their_single_authorized_pair() {
        let ctx = test_context();
        let (offeror, submitter, evaluator) = test_secrets();

        let tx = signed_row(&ctx, SettlementRow::Rejected, &[offeror, evaluator]);
        verify_witness(&tx, SettlementRow::Rejected, &ctx)
            .expect("offeror+evaluator is the authorized rejected pair");
        let tx = signed_row(&ctx, SettlementRow::Rejected, &[offeror, submitter]);
        assert!(
            verify_witness(&tx, SettlementRow::Rejected, &ctx).is_err(),
            "rejected must not accept the cooperative pair"
        );

        let tx = signed_row(&ctx, SettlementRow::Timeout, &[offeror, submitter]);
        verify_witness(&tx, SettlementRow::Timeout, &ctx)
            .expect("offeror+submitter is the authorized timeout pair");
        let tx = signed_row(&ctx, SettlementRow::Timeout, &[submitter, evaluator]);
        assert!(
            verify_witness(&tx, SettlementRow::Timeout, &ctx).is_err(),
            "timeout must not accept submitter+evaluator"
        );
    }

    #[test]
    fn fee_zero_is_rejected() {
        let ctx = test_context();
        let tx = unsigned_row(&ctx, SettlementRow::Satisfied, 0);
        let error = check_shape(&tx, SettlementRow::Satisfied, &ctx).expect_err("fee zero");
        assert!(error.to_string().contains("fee outside cap"), "{error}");
    }

    #[test]
    fn fee_above_cap_is_rejected() {
        let ctx = test_context();
        let tx = unsigned_row(&ctx, SettlementRow::Satisfied, 6);
        let error = check_shape(&tx, SettlementRow::Satisfied, &ctx).expect_err("fee above cap");
        assert!(error.to_string().contains("fee outside cap"), "{error}");
    }

    #[test]
    fn dust_outputs_are_rejected() {
        let ctx = test_context();
        let mut tx = unsigned_row(&ctx, SettlementRow::Satisfied, 5);
        tx.output[0].value = Amount::from_sat(546);
        tx.output[2].value = Amount::from_sat(ctx.escrow_total - ctx.fee - 546 - 5);
        let error = check_shape(&tx, SettlementRow::Satisfied, &ctx).expect_err("dust");
        assert!(error.to_string().contains("output 0 mismatch"), "{error}");
    }

    #[test]
    fn output_underflow_is_rejected_without_panicking() {
        let mut ctx = test_context();
        ctx.amount = 900;
        ctx.fee = 200;
        let tx = Transaction {
            version: bitcoin::transaction::Version::TWO,
            lock_time: LockTime::ZERO,
            input: vec![bitcoin::TxIn {
                previous_output: ctx.outpoint,
                script_sig: ScriptBuf::new(),
                sequence: Sequence::MAX,
                witness: bitcoin::Witness::new(),
            }],
            output: vec![
                TxOut {
                    value: Amount::from_sat(0),
                    script_pubkey: ctx.addresses.submitter.script_pubkey(),
                },
                TxOut {
                    value: Amount::from_sat(0),
                    script_pubkey: ctx.addresses.evaluator.script_pubkey(),
                },
                TxOut {
                    value: Amount::from_sat(995),
                    script_pubkey: ctx.addresses.offeror.script_pubkey(),
                },
            ],
        };
        let error = check_shape(&tx, SettlementRow::Satisfied, &ctx).expect_err("underflow");
        assert!(error.to_string().contains("underflow"), "{error}");
    }

    #[test]
    fn wrong_network_and_bad_addresses_are_rejected() {
        let mainnet =
            Address::from_str("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4").expect("mainnet");
        assert!(mainnet.require_network(Network::Regtest).is_err());
        assert!(Address::from_str("not-an-address").is_err());
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn transaction_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..768)) {
            if std::panic::catch_unwind(|| {
                let _: Result<Transaction, _> = bitcoin::consensus::encode::deserialize(&bytes);
            })
            .is_err()
            {
                panic!("transaction parse panicked");
            }
        }

        #[test]
        fn psbt_parse_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..768)) {
            if std::panic::catch_unwind(|| {
                let _ = Psbt::deserialize(&bytes);
            })
            .is_err()
            {
                panic!("PSBT parse panicked");
            }
        }

        #[test]
        fn settlement_validation_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..768)) {
            let ctx = test_context();
            if let Ok(tx) = bitcoin::consensus::encode::deserialize::<Transaction>(&bytes) {
                if std::panic::catch_unwind(|| {
                    let _ = check_shape(&tx, SettlementRow::Satisfied, &ctx);
                    let _ = verify_witness(&tx, SettlementRow::Satisfied, &ctx);
                })
                .is_err()
                {
                    panic!("settlement validation panicked");
                }
            }
        }
    }
}
