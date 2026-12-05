//! `wallet_won_settle` through the public `Parameters<T>` tool seam.

use std::sync::Arc;

use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_test_support::parse_envelope;
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::config::WalletConfig;
use hkask_mcp_wallet::engine::{HttpConnectorFactory, WalletEngine};
use hkask_mcp_wallet::server::{WalletServer, WalletWonSettleParams};
use hkask_types::WebID;
use hkask_wallet_core::WalletNetwork;
use rmcp::handler::server::wrapper::Parameters;
use serde_json::Value;
use zeroize::Zeroizing;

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
            approval_id: "approval-won-1".into(),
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

async fn test_server() -> WalletServer {
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = WalletConfig {
        network: WalletNetwork::Regtest,
        mainnet_enabled: false,
        per_tx_cap_sats: 10_000,
        daily_cap_sats: 50_000,
        max_fee_sats: 100,
        allowed_mints: vec![],
        default_mint: String::new(),
        nwc_label: String::new(),
        db_path: dir.path().join("wallet.db"),
    };
    let engine = WalletEngine::open_in_memory(
        cfg,
        Zeroizing::new([1u8; 64]),
        Arc::new(ApprovePort),
        Arc::new(HttpConnectorFactory::new(true)),
    )
    .await
    .expect("in-memory engine");
    WalletServer::new(
        WebID::new(),
        Some(Arc::new(engine)),
        None,
        Arc::new(ApprovePort),
    )
}

fn read_json(dir: &std::path::Path, name: &str) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join(name)).expect("scenario file"))
        .expect("scenario json")
}

fn scenario_params(dir: &std::path::Path) -> WalletWonSettleParams {
    won_interop_a::generate_with_options(dir, Default::default()).expect("scenario");
    let condition = read_json(dir, "condition.json");
    let commit = read_json(dir, "commit.json");
    let settlement = read_json(dir, "settlement-satisfied.json");
    let txset = read_json(dir, "txset.json");
    let funding_tx: bitcoin::Transaction = bitcoin::consensus::encode::deserialize(
        &hex::decode(txset["funding_tx_hex"].as_str().expect("funding hex"))
            .expect("funding hex decodes"),
    )
    .expect("funding tx");
    let vout = txset["funding_vout"].as_u64().expect("vout") as usize;
    let funding_output = &funding_tx.output[vout];
    WalletWonSettleParams {
        condition: condition["content"]
            .as_str()
            .expect("condition content")
            .into(),
        commit: commit["content"].as_str().expect("commit content").into(),
        row: "satisfied".into(),
        tx_hex: settlement["tx_hex"].as_str().expect("tx hex").into(),
        funding_txid: txset["funding_txid"].as_str().expect("funding txid").into(),
        funding_vout: vout as u32,
        funding_value_sats: funding_output.value.to_sat(),
        funding_script_pubkey_hex: hex::encode(funding_output.script_pubkey.as_bytes()),
        median_time_past: 0,
        idempotency_key: "idem-won-1".into(),
    }
}

#[tokio::test]
async fn wallet_won_settle_verifies_and_returns_the_editor_receipt() {
    let dir = tempfile::tempdir().expect("tempdir");
    let params = scenario_params(dir.path());
    let expected_tx_hex = params.tx_hex.clone();
    let server = test_server().await;
    let response = server
        .wallet_won_settle(Parameters(params))
        .await
        .expect("approved settlement");
    let value = parse_envelope(&response);
    assert_eq!(value["rail"], "won-2-of-3-presigned-v1");
    assert_eq!(value["won_tx_hex"].as_str(), Some(expected_tx_hex.as_str()));
    assert_eq!(value["approval_id"], "approval-won-1");
}

#[tokio::test]
async fn wallet_won_settle_does_not_require_an_unlocked_wallet() {
    let dir = tempfile::tempdir().expect("tempdir");
    let params = scenario_params(dir.path());
    let server = WalletServer::new(
        WebID::new(),
        None,
        Some("keychain locked".to_string()),
        Arc::new(ApprovePort),
    );
    let response = server
        .wallet_won_settle(Parameters(params))
        .await
        .expect("approval needs no wallet keys");
    let value = parse_envelope(&response);
    assert_eq!(value["approval_id"], "approval-won-1");
}

#[tokio::test]
async fn wallet_won_settle_rejects_a_bad_row() {
    let server = test_server().await;
    let error = server
        .wallet_won_settle(Parameters(WalletWonSettleParams {
            condition: "{}".into(),
            commit: "{}".into(),
            row: "maybe".into(),
            tx_hex: "00".into(),
            funding_txid: "00".repeat(32),
            funding_vout: 0,
            funding_value_sats: 0,
            funding_script_pubkey_hex: String::new(),
            median_time_past: 0,
            idempotency_key: "idem-won-2".into(),
        }))
        .await
        .expect_err("bad row must fail");
    assert_eq!(error.kind, hkask_types::McpErrorKind::InvalidArgument);
}
