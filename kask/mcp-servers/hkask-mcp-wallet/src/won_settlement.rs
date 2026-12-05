//! WoN settlement proposal verification and the ApprovalPort gate.
//!
//! This module does not sign or broadcast Bitcoin transactions. It verifies a
//! candidate settlement against the ratified Condition and Commit, builds the
//! exact approval request, and returns it only after `ApprovalPort` approves.
//! Without approval there is no signed transaction and no settlement.

use bitcoin::Transaction;
use hkask_ipc_wire::wallet_wire::{WalletSpendApprovalWire, WalletSpendRequestWire};
use hkask_won::{
    ChainState, Commit, Condition, SettlementRequest, SettlementRow, verify_settlement,
};
use sha2::{Digest, Sha256};

use crate::approval::{ApprovalError, ApprovalPort};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WonSettlementProposal {
    pub row: SettlementRow,
    pub txid: String,
    pub tx_hex: String,
    pub network: String,
    pub amount_sats: u64,
    pub max_fee_sats: u64,
    pub destination_summary: String,
    pub destination_hash: String,
}

fn wire_network(network: hkask_won::Network) -> &'static str {
    match network {
        hkask_won::Network::BitcoinMainnet => "mainnet",
        // The wallet wire has no testnet label; signet is the closest
        // approval-surface equivalent and is never used for real funds here.
        hkask_won::Network::BitcoinTestnet => "signet",
        hkask_won::Network::BitcoinRegtest => "regtest",
    }
}

pub fn verify_won_settlement(
    condition: &Condition,
    commit: &Commit,
    row: SettlementRow,
    tx: &Transaction,
    chain: &dyn ChainState,
) -> Result<WonSettlementProposal, hkask_won::WonError> {
    verify_settlement(&SettlementRequest {
        condition,
        commit,
        row,
        tx,
        chain,
    })?;
    let txid = tx.compute_txid().to_string();
    let tx_bytes = bitcoin::consensus::encode::serialize(tx);
    let tx_hex = hex::encode(&tx_bytes);
    let destination_summary = format!("WoN {} settlement {txid}", row.as_str());
    let destination_hash = hex::encode(Sha256::digest(&tx_bytes));
    Ok(WonSettlementProposal {
        row,
        txid,
        tx_hex,
        network: wire_network(condition.commission.settlement.network).to_string(),
        amount_sats: condition.commission.settlement.escrow_total,
        max_fee_sats: condition.commission.settlement.network_fee_cap,
        destination_summary,
        destination_hash,
    })
}

pub fn approval_request(
    proposal: &WonSettlementProposal,
    intent_id: String,
    idempotency_key: String,
    created_at: u64,
) -> WalletSpendRequestWire {
    WalletSpendRequestWire {
        intent_id,
        idempotency_key,
        rail: "won-2-of-3-presigned-v1".to_string(),
        network: proposal.network.clone(),
        amount_sats: proposal.amount_sats,
        max_fee_sats: proposal.max_fee_sats,
        mint_url: None,
        destination_summary: proposal.destination_summary.clone(),
        destination_hash: proposal.destination_hash.clone(),
        bolt11: None,
        is_ecash_send: false,
        created_at,
        is_restore: false,
        won_tx_hex: Some(proposal.tx_hex.clone()),
        won_psbt: None,
        won_condition_id: None,
        won_commit_id: None,
    }
}

pub async fn request_settlement_approval(
    port: &dyn ApprovalPort,
    request: WalletSpendRequestWire,
) -> Result<WalletSpendApprovalWire, ApprovalError> {
    port.request_spend_approval(request).await
}
