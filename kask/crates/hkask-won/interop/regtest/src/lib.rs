#![forbid(unsafe_code)]
//! Local Bitcoin regtest harness for WoN settlement.
//!
//! Starts a private `bitcoind -regtest` node, funds P2WSH 2-of-3 escrows, and
//! exercises satisfied, rejected, timeout, reorg, double-spend, and fee/RBF
//! behavior. Every settlement row is verified by `hkask-won` and gated by the
//! real `ApprovalPort` trait before broadcast. No mainnet, no real sats.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use bitcoin::absolute::LockTime;
use bitcoin::address::{Address, KnownHrp};
use bitcoin::blockdata::script::Builder;
use bitcoin::ecdsa::Signature as EcdsaSignature;
use bitcoin::hashes::Hash;
use bitcoin::key::{CompressedPublicKey, PrivateKey, PublicKey as BtcPublicKey};
use bitcoin::opcodes::all::{OP_CHECKMULTISIG, OP_PUSHNUM_2, OP_PUSHNUM_3};
use bitcoin::secp256k1::{Message, Secp256k1, SecretKey as BtcSecretKey};
use bitcoin::sighash::{EcdsaSighashType, SighashCache};
use bitcoin::transaction::Version as BtcVersion;
use bitcoin::{Amount, Network, OutPoint, ScriptBuf, Sequence, Transaction, TxIn, TxOut, Witness};
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::won_settlement::{
    approval_request, request_settlement_approval, verify_won_settlement,
};
use hkask_won::{
    ChainState, Commission, Condition, DeliveryTerms, DeliveryVisibility, EscrowKeys, Fee,
    GitNostrDeliveryTerms, Network as WonNetwork, RubricAuthority, RubricCriterion,
    SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1, Schedule, SettlementDescriptor, SettlementRow,
    verify_settlement,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use zeroize::Zeroizing;

const ESCROW_TOTAL: u64 = 1_000_000;
const AMOUNT: u64 = 250_000;
const FEE: u64 = 25_000;
const NETWORK_FEE: u64 = 1_000;
const FEE_CAP: u64 = 5_000;
const BASE_TIME: u64 = 1_700_000_000;
const EXPIRY: u64 = BASE_TIME + 1_000;
const EVAL_DEADLINE: u64 = BASE_TIME + 2_000;
const REFUND_TIMELOCK: u64 = BASE_TIME + 10_000;
const REPO_ID: &str = "won-regtest";

struct Rpc {
    url: String,
    user: String,
    pass: String,
    client: reqwest::Client,
    clock: AtomicU64,
}

impl Rpc {
    fn new(port: u16) -> Self {
        Self {
            url: format!("http://127.0.0.1:{port}"),
            user: "won".into(),
            pass: "won".into(),
            client: reqwest::Client::new(),
            clock: AtomicU64::new(BASE_TIME),
        }
    }

    /// Set the node's mock clock and make it the base for subsequent mining.
    async fn set_mock_time(&self, time: u64) -> Result<()> {
        self.call::<Value>("setmocktime", json!([time])).await?;
        self.clock.store(time, Ordering::SeqCst);
        Ok(())
    }

    /// Advance the mock clock and mine `blocks`.
    ///
    /// Block timestamps must strictly exceed median-time-past, and a reorg
    /// replacement must differ from the invalidated block; a frozen clock
    /// violates both. Advancing before every mining call keeps the chain
    /// monotonic and makes replacement blocks distinct.
    async fn mine(&self, blocks: u64, address: &str) -> Result<Vec<String>> {
        let next = self.clock.load(Ordering::SeqCst) + blocks.max(1);
        self.call::<Value>("setmocktime", json!([next])).await?;
        self.clock.store(next, Ordering::SeqCst);
        self.call("generatetoaddress", json!([blocks, address]))
            .await
    }

    async fn call<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T> {
        let body = json!({
            "jsonrpc": "1.0",
            "id": "won-regtest",
            "method": method,
            "params": params,
        });
        let response = self
            .client
            .post(&self.url)
            .basic_auth(&self.user, Some(&self.pass))
            .json(&body)
            .send()
            .await
            .with_context(|| format!("rpc {method} send"))?;
        let status = response.status();
        let value: Value = response
            .json()
            .await
            .with_context(|| format!("rpc {method} json"))?;
        if !status.is_success() {
            bail!("rpc {method} http {status}: {value}");
        }
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            bail!("rpc {method}: {error}");
        }
        serde_json::from_value(value.get("result").cloned().unwrap_or(Value::Null))
            .with_context(|| format!("rpc {method} result"))
    }
}

fn free_port() -> Result<u16> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

pub struct RegtestNode {
    _datadir: tempfile::TempDir,
    rpc: Rpc,
    child: Child,
}

impl RegtestNode {
    #[expect(
        clippy::disallowed_methods,
        reason = "the regtest harness owns and reaps a real bitcoind child; there is no UI thread to keep responsive"
    )]
    pub async fn start(bitcoind: &Path) -> Result<Self> {
        let datadir = tempfile::tempdir()?;
        let port = free_port()?;
        let child = Command::new(bitcoind)
            .arg("-regtest")
            .arg(format!("-datadir={}", datadir.path().display()))
            .arg(format!("-rpcport={port}"))
            .arg("-rpcuser=won")
            .arg("-rpcpassword=won")
            .arg("-fallbackfee=0.0001")
            .arg("-txindex=1")
            .arg("-server=1")
            .arg("-listen=0")
            .arg("-discover=0")
            .arg("-dnsseed=0")
            .arg("-upnp=0")
            .arg("-printtoconsole=0")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("spawn {}", bitcoind.display()))?;
        let rpc = Rpc::new(port);
        let node = Self {
            _datadir: datadir,
            rpc,
            child,
        };
        let mut ready = false;
        for _ in 0..120 {
            if node
                .rpc
                .call::<Value>("getblockchaininfo", json!([]))
                .await
                .is_ok()
            {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        if !ready {
            bail!("bitcoind did not become ready");
        }
        Ok(node)
    }

    pub async fn shutdown(mut self) -> Result<()> {
        if let Err(error) = self.rpc.call::<Value>("stop", json!([])).await {
            eprintln!("bitcoind stop rpc failed during shutdown: {error:#}");
        }
        for _ in 0..50 {
            if self.child.try_wait()?.is_some() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if let Err(error) = self.child.kill() {
            eprintln!("bitcoind kill failed during shutdown: {error}");
        }
        if let Err(error) = self.child.wait() {
            eprintln!("bitcoind wait failed during shutdown: {error}");
        }
        Ok(())
    }
}

impl Drop for RegtestNode {
    fn drop(&mut self) {
        if let Err(error) = self.child.kill() {
            eprintln!("bitcoind kill failed during drop: {error}");
        }
        if let Err(error) = self.child.wait() {
            eprintln!("bitcoind wait failed during drop: {error}");
        }
    }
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

fn btc_amount(sats: u64) -> String {
    format!("{}.{:08}", sats / 100_000_000, sats % 100_000_000)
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

struct Escrow {
    condition: Condition,
    commit: hkask_won::Commit,
    outpoint: OutPoint,
    witness_script: ScriptBuf,
    secrets: [BtcSecretKey; 3],
    addresses: [Address; 3],
}

async fn setup_escrow(rpc: &Rpc, mining_address: &str) -> Result<Escrow> {
    let secp = Secp256k1::new();
    let secrets = [btc_secret(5), btc_secret(6), btc_secret(7)];
    let pubkeys = [
        btc_public(&secp, &secrets[0]),
        btc_public(&secp, &secrets[1]),
        btc_public(&secp, &secrets[2]),
    ];
    let (witness_script, _) = multisig_script(&pubkeys);
    let escrow_address = Address::p2wsh(&witness_script, Network::Regtest);
    let txid: String = rpc
        .call(
            "sendtoaddress",
            json!([escrow_address.to_string(), btc_amount(ESCROW_TOTAL)]),
        )
        .await?;
    rpc.mine(1, mining_address).await?;
    let tx_json: Value = rpc.call("getrawtransaction", json!([txid, 2])).await?;
    let funding_tx: Transaction = bitcoin::consensus::encode::deserialize(&hex::decode(
        tx_json["hex"].as_str().context("funding hex")?,
    )?)?;
    let vout = funding_tx
        .output
        .iter()
        .position(|output| {
            output.value == Amount::from_sat(ESCROW_TOTAL)
                && output.script_pubkey == witness_script.to_p2wsh()
        })
        .context("funding vout")? as u32;
    let addresses = [
        payout_address(&secrets[0]),
        payout_address(&secrets[1]),
        payout_address(&secrets[2]),
    ];
    let condition = Condition {
        v: 1,
        relay_set: vec!["ws://127.0.0.1:43455".into()],
        delivery: DeliveryTerms::GitNostrV1(GitNostrDeliveryTerms {
            repository: format!("30617:{}:{REPO_ID}", "11".repeat(32)),
            base: Some("01".repeat(20)),
            path: ".".into(),
            visibility: DeliveryVisibility::Private,
        }),
        methodologies: vec![hkask_won::Methodology {
            id: "m1".into(),
            description: "Work through reviewable git commits".into(),
            checkability: hkask_won::Checkability::Machine,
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
            amount: AMOUNT,
            unit: "sat".into(),
            fee: Fee {
                amount: FEE,
                payee: "22".repeat(32),
                payout_address: addresses[2].to_string(),
            },
            payout_address: addresses[1].to_string(),
            change_address: addresses[0].to_string(),
            schedule: Schedule::Single,
            expiry: EXPIRY,
            evaluation_deadline: EVAL_DEADLINE,
            refund_timelock: REFUND_TIMELOCK,
            settlement: SettlementDescriptor {
                profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
                network: WonNetwork::BitcoinRegtest,
                escrow_keys: EscrowKeys {
                    offeror: hex::encode(pubkeys[0].to_bytes()),
                    submitter: hex::encode(pubkeys[1].to_bytes()),
                    evaluator: hex::encode(pubkeys[2].to_bytes()),
                },
                escrow_total: ESCROW_TOTAL,
                network_fee_cap: FEE_CAP,
                evaluator: "22".repeat(32),
                human_arbiter: "33".repeat(32),
                trust: "2-of-3 multisig; no trustless escrow is claimed".into(),
            },
        },
    };
    let commit = hkask_won::Commit {
        v: 1,
        condition_hash: "44".repeat(32),
        countersignatures: hkask_won::Countersignatures {
            submitter: "00".repeat(64),
            evaluator: "00".repeat(64),
        },
        roles: hkask_won::Roles {
            submitter: "55".repeat(32),
            evaluator: "22".repeat(32),
            human_arbiter: "33".repeat(32),
        },
        funding: hkask_won::Funding {
            profile: SETTLEMENT_PROFILE_2_OF_3_PRESIGNED_V1.into(),
            r#ref: txid,
            output: vout,
        },
        pinned_events: None,
        archival_bundle: None,
        presigned_tx_set: hkask_won::PresignedTxSet::Inline {
            encoding: "nip44".into(),
            ciphertexts: vec![
                hkask_won::Ciphertext {
                    recipient: "55".repeat(32),
                    role: "submitter".into(),
                    ciphertext: "ciphertext".into(),
                },
                hkask_won::Ciphertext {
                    recipient: "22".repeat(32),
                    role: "evaluator".into(),
                    ciphertext: "ciphertext".into(),
                },
            ],
        },
    };
    Ok(Escrow {
        condition,
        commit,
        outpoint: OutPoint {
            txid: funding_tx.compute_txid(),
            vout,
        },
        witness_script,
        secrets,
        addresses,
    })
}

fn settlement_tx(escrow: &Escrow, row: SettlementRow, network_fee: u64) -> Transaction {
    let timeout = row == SettlementRow::Timeout;
    let mut tx = Transaction {
        version: BtcVersion::TWO,
        lock_time: if timeout {
            LockTime::from_consensus(REFUND_TIMELOCK as u32)
        } else {
            LockTime::ZERO
        },
        input: vec![TxIn {
            previous_output: escrow.outpoint,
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
        SettlementRow::Satisfied => {
            tx.output.push(TxOut {
                value: Amount::from_sat(AMOUNT),
                script_pubkey: escrow.addresses[1].script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(FEE),
                script_pubkey: escrow.addresses[2].script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - AMOUNT - FEE - network_fee),
                script_pubkey: escrow.addresses[0].script_pubkey(),
            });
        }
        SettlementRow::Rejected => {
            tx.output.push(TxOut {
                value: Amount::from_sat(FEE),
                script_pubkey: escrow.addresses[2].script_pubkey(),
            });
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - FEE - network_fee),
                script_pubkey: escrow.addresses[0].script_pubkey(),
            });
        }
        SettlementRow::Timeout => {
            tx.output.push(TxOut {
                value: Amount::from_sat(ESCROW_TOTAL - network_fee),
                script_pubkey: escrow.addresses[0].script_pubkey(),
            });
        }
    }
    tx
}

fn sign_settlement(tx: &mut Transaction, escrow: &Escrow, signers: [&BtcSecretKey; 2]) {
    let secp = Secp256k1::new();
    let mut cache = SighashCache::new(&*tx);
    let sighash = cache
        .p2wsh_signature_hash(
            0,
            &escrow.witness_script,
            Amount::from_sat(ESCROW_TOTAL),
            EcdsaSighashType::All,
        )
        .expect("sighash");
    let msg = Message::from_digest(sighash.to_byte_array());
    let mut pairs: Vec<(BtcPublicKey, EcdsaSignature)> = signers
        .iter()
        .map(|secret| {
            let private = PrivateKey::new(**secret, Network::Regtest);
            let pubkey = BtcPublicKey::from_private_key(&secp, &private);
            let signature = secp.sign_ecdsa(&msg, secret);
            (
                pubkey,
                EcdsaSignature {
                    signature,
                    sighash_type: EcdsaSighashType::All,
                },
            )
        })
        .collect();
    pairs.sort_by_key(|(pubkey, _)| pubkey.to_bytes());
    let mut witness = Witness::new();
    witness.push(Vec::<u8>::new());
    for (_, signature) in pairs {
        witness.push(signature.to_vec());
    }
    witness.push(escrow.witness_script.as_bytes());
    tx.input[0].witness = witness;
}

struct RpcChain {
    utxos: HashMap<OutPoint, TxOut>,
    mtp: u32,
}

impl ChainState for RpcChain {
    fn utxo(&self, outpoint: &OutPoint) -> Option<TxOut> {
        self.utxos.get(outpoint).cloned()
    }

    fn median_time_past(&self) -> u32 {
        self.mtp
    }
}

async fn snapshot(rpc: &Rpc, outpoint: OutPoint) -> Result<RpcChain> {
    let txout: Value = rpc
        .call(
            "gettxout",
            json!([outpoint.txid.to_string(), outpoint.vout, false]),
        )
        .await?;
    let info: Value = rpc.call("getblockchaininfo", json!([])).await?;
    let mtp = info["mediantime"].as_u64().unwrap_or(0) as u32;
    let mut utxos = HashMap::new();
    if !txout.is_null() {
        let value_btc = txout["value"].as_f64().context("utxo value")?;
        let sats = (value_btc * 100_000_000.0).round() as u64;
        let script_hex = txout["scriptPubKey"]["hex"]
            .as_str()
            .context("utxo script")?;
        utxos.insert(
            outpoint,
            TxOut {
                value: Amount::from_sat(sats),
                script_pubkey: ScriptBuf::from_bytes(hex::decode(script_hex)?),
            },
        );
    }
    Ok(RpcChain { utxos, mtp })
}

struct DeclinePort;

#[async_trait]
impl ApprovalPort for DeclinePort {
    async fn request_db_unlock(
        &self,
    ) -> Result<(Zeroizing<String>, Zeroizing<[u8; 64]>), ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }

    async fn request_spend_approval(
        &self,
        _request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        Err(ApprovalError::Declined("regtest decline".into()))
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }
}

struct ApprovePort;

#[async_trait]
impl ApprovalPort for ApprovePort {
    async fn request_db_unlock(
        &self,
    ) -> Result<(Zeroizing<String>, Zeroizing<[u8; 64]>), ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }

    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        Ok(WalletSpendApprovalWire {
            approval_id: "regtest-approval".into(),
            intent_id: request.intent_id,
            amount_sats: request.amount_sats,
            max_fee_sats: request.max_fee_sats,
            destination_hash: request.destination_hash,
            network: request.network,
            rail: request.rail,
            expires_at: 0,
            mac_hex: "00".into(),
            remaining_daily_cap_sats: 0,
            nwc_preimage: None,
            nwc_fee_paid_sats: None,
            nwc_payment_hash: None,
            won_tx_hex: request.won_tx_hex,
            won_psbt: request.won_psbt,
            won_condition_id: request.won_condition_id,
            won_commit_id: request.won_commit_id,
        })
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }
}

async fn approve_and_broadcast(
    rpc: &Rpc,
    mining_address: &str,
    escrow: &Escrow,
    row: SettlementRow,
    tx: &Transaction,
) -> Result<Value> {
    let chain = snapshot(rpc, escrow.outpoint).await?;
    let proposal = verify_won_settlement(&escrow.condition, &escrow.commit, row, tx, &chain)?;
    let request = approval_request(
        &proposal,
        format!("intent-{}", row.as_str()),
        format!("idem-{}", row.as_str()),
        BASE_TIME,
    );
    let declined = request_settlement_approval(&DeclinePort, request.clone()).await;
    if !matches!(declined, Err(ApprovalError::Declined(_))) {
        bail!("{} row did not fail closed without approval", row.as_str());
    }
    let approval = request_settlement_approval(&ApprovePort, request).await?;
    if approval.won_tx_hex.as_deref() != Some(proposal.tx_hex.as_str()) {
        bail!("approval did not echo the exact transaction");
    }
    let txid: String = rpc
        .call("sendrawtransaction", json!([proposal.tx_hex]))
        .await?;
    rpc.mine(1, mining_address).await?;
    let confirmed: Value = rpc.call("getrawtransaction", json!([txid, 2])).await?;
    let confirmations = confirmed["confirmations"].as_u64().unwrap_or(0);
    if confirmations == 0 {
        bail!("{} settlement did not confirm", row.as_str());
    }
    Ok(json!({
        "row": row.as_str(),
        "verified": true,
        "declined_without_approval": true,
        "approved": true,
        "txid": txid,
        "confirmations": confirmations,
    }))
}

async fn run_satisfied(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut tx = settlement_tx(&escrow, SettlementRow::Satisfied, NETWORK_FEE);
    sign_settlement(&mut tx, &escrow, [&escrow.secrets[1], &escrow.secrets[2]]);
    approve_and_broadcast(rpc, mining_address, &escrow, SettlementRow::Satisfied, &tx).await
}

async fn run_rejected(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut tx = settlement_tx(&escrow, SettlementRow::Rejected, NETWORK_FEE);
    sign_settlement(&mut tx, &escrow, [&escrow.secrets[0], &escrow.secrets[2]]);
    approve_and_broadcast(rpc, mining_address, &escrow, SettlementRow::Rejected, &tx).await
}

async fn run_timeout(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut tx = settlement_tx(&escrow, SettlementRow::Timeout, NETWORK_FEE);
    sign_settlement(&mut tx, &escrow, [&escrow.secrets[0], &escrow.secrets[1]]);

    let chain = snapshot(rpc, escrow.outpoint).await?;
    let premature = verify_settlement(&hkask_won::SettlementRequest {
        condition: &escrow.condition,
        commit: &escrow.commit,
        row: SettlementRow::Timeout,
        tx: &tx,
        chain: &chain,
    });
    if premature.is_ok() {
        bail!("timeout verified before timelock maturity");
    }
    let tx_hex = hex::encode(bitcoin::consensus::encode::serialize(&tx));
    let premature_broadcast = rpc
        .call::<String>("sendrawtransaction", json!([tx_hex]))
        .await;
    if premature_broadcast.is_ok() {
        bail!("timeout broadcast before timelock maturity");
    }

    rpc.set_mock_time(REFUND_TIMELOCK + 100).await?;
    rpc.mine(6, mining_address).await?;
    let result =
        approve_and_broadcast(rpc, mining_address, &escrow, SettlementRow::Timeout, &tx).await?;
    Ok(json!({
        "row": "timeout",
        "premature_verification_rejected": true,
        "premature_broadcast_rejected": true,
        "mature": result,
    }))
}

async fn run_reorg(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut tx = settlement_tx(&escrow, SettlementRow::Satisfied, NETWORK_FEE);
    sign_settlement(&mut tx, &escrow, [&escrow.secrets[1], &escrow.secrets[2]]);
    let tx_hex = hex::encode(bitcoin::consensus::encode::serialize(&tx));
    let txid: String = rpc.call("sendrawtransaction", json!([tx_hex])).await?;
    let blocks = rpc.mine(1, mining_address).await?;
    let block_hash = blocks.first().context("block hash")?;
    rpc.call::<Value>("invalidateblock", json!([block_hash]))
        .await?;
    let restored = snapshot(rpc, escrow.outpoint).await?;
    if restored.utxo(&escrow.outpoint).is_none() {
        bail!("funding UTXO was not restored by the reorg");
    }
    rpc.mine(1, mining_address).await?;
    let confirmed: Value = rpc.call("getrawtransaction", json!([txid, 2])).await?;
    if confirmed["confirmations"].as_u64().unwrap_or(0) == 0 {
        bail!("settlement did not reconfirm after the reorg");
    }
    Ok(json!({
        "scenario": "reorg",
        "funding_restored": true,
        "reconfirmed": true,
        "txid": txid,
    }))
}

async fn run_double_spend(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut satisfied = settlement_tx(&escrow, SettlementRow::Satisfied, NETWORK_FEE);
    sign_settlement(
        &mut satisfied,
        &escrow,
        [&escrow.secrets[1], &escrow.secrets[2]],
    );
    let mut rejected = settlement_tx(&escrow, SettlementRow::Rejected, NETWORK_FEE);
    sign_settlement(
        &mut rejected,
        &escrow,
        [&escrow.secrets[0], &escrow.secrets[2]],
    );
    let satisfied_hex = hex::encode(bitcoin::consensus::encode::serialize(&satisfied));
    let rejected_hex = hex::encode(bitcoin::consensus::encode::serialize(&rejected));
    let first: String = rpc
        .call("sendrawtransaction", json!([satisfied_hex]))
        .await?;
    let conflict = rpc
        .call::<String>("sendrawtransaction", json!([rejected_hex]))
        .await;
    if conflict.is_ok() {
        bail!("conflicting settlement was accepted");
    }
    rpc.mine(1, mining_address).await?;
    let confirmed: Value = rpc.call("getrawtransaction", json!([first, 2])).await?;
    if confirmed["confirmations"].as_u64().unwrap_or(0) == 0 {
        bail!("first settlement did not confirm");
    }
    Ok(json!({
        "scenario": "double_spend",
        "first_accepted": true,
        "conflict_rejected": true,
        "confirmed": first,
    }))
}

async fn run_rbf(rpc: &Rpc, mining_address: &str) -> Result<Value> {
    let escrow = setup_escrow(rpc, mining_address).await?;
    let mut original = settlement_tx(&escrow, SettlementRow::Timeout, NETWORK_FEE);
    sign_settlement(
        &mut original,
        &escrow,
        [&escrow.secrets[0], &escrow.secrets[1]],
    );
    let mut replacement = settlement_tx(&escrow, SettlementRow::Timeout, NETWORK_FEE * 2);
    sign_settlement(
        &mut replacement,
        &escrow,
        [&escrow.secrets[0], &escrow.secrets[1]],
    );
    let original_hex = hex::encode(bitcoin::consensus::encode::serialize(&original));
    let replacement_hex = hex::encode(bitcoin::consensus::encode::serialize(&replacement));
    let original_txid: String = rpc
        .call("sendrawtransaction", json!([original_hex]))
        .await?;
    let replacement_txid: String = rpc
        .call("sendrawtransaction", json!([replacement_hex]))
        .await?;
    rpc.mine(1, mining_address).await?;
    let replacement_confirmed: Value = rpc
        .call("getrawtransaction", json!([replacement_txid, 2]))
        .await?;
    if replacement_confirmed["confirmations"].as_u64().unwrap_or(0) == 0 {
        bail!("replacement did not confirm");
    }
    let original_confirmed: Value = rpc
        .call("getrawtransaction", json!([original_txid, 2]))
        .await
        .unwrap_or(Value::Null);
    let original_replaced = original_confirmed.is_null()
        || original_confirmed["confirmations"].as_u64().unwrap_or(0) == 0;
    if !original_replaced {
        bail!("original timeout transaction was not replaced");
    }
    Ok(json!({
        "scenario": "rbf",
        "replacement_accepted": true,
        "original_replaced": true,
        "replacement_txid": replacement_txid,
    }))
}

pub async fn run_all(bitcoind: &Path, out_dir: &Path) -> Result<Value> {
    std::fs::create_dir_all(out_dir)?;
    let node = RegtestNode::start(bitcoind).await?;
    // Mock time must precede wallet creation: the wallet birthtime is stamped
    // from the (mocked) clock, and a wallet ignores blocks older than its
    // birthtime. Creating the wallet first strands the mined coinbases.
    node.rpc.set_mock_time(BASE_TIME).await?;
    node.rpc
        .call::<Value>("createwallet", json!(["won"]))
        .await?;
    let mining_address: String = node.rpc.call("getnewaddress", json!([])).await?;
    node.rpc.mine(101, &mining_address).await?;

    let satisfied = run_satisfied(&node.rpc, &mining_address).await?;
    let rejected = run_rejected(&node.rpc, &mining_address).await?;
    let timeout = run_timeout(&node.rpc, &mining_address).await?;
    let reorg = run_reorg(&node.rpc, &mining_address).await?;
    let double_spend = run_double_spend(&node.rpc, &mining_address).await?;
    let rbf = run_rbf(&node.rpc, &mining_address).await?;

    let report = json!({
        "bitcoind": {
            "path": bitcoind.display().to_string(),
            "chain": "regtest",
        },
        "scenarios": [satisfied, rejected, timeout],
        "reorg": reorg,
        "double_spend": double_spend,
        "rbf": rbf,
    });
    let report_path = out_dir.join("report.json");
    std::fs::write(&report_path, serde_json::to_vec_pretty(&report)?)?;
    println!("regtest report: {}", report_path.display());
    node.shutdown().await?;
    Ok(report)
}

/// Convenience for callers that only need the default output directory.
pub fn default_output_dir() -> PathBuf {
    PathBuf::from("/home/mdz-axolotl/Documents/zk-data/skills/won-escrow-design/2026-12-05-regtest")
}
