//! Shared fixtures for the wallet integration tests.
#![allow(dead_code)]

use std::sync::Arc;

use hkask_mcp_wallet::approval::ApprovalPort;
use hkask_mcp_wallet::config::WalletConfig;
use hkask_mcp_wallet::engine::{HttpConnectorFactory, WalletEngine};
use hkask_mcp_wallet::server::WalletServer;
use hkask_types::WebID;
use hkask_wallet_core::WalletNetwork;
use zeroize::Zeroizing;

/// In-memory regtest wallet server with the caller's approval port.
pub async fn test_server(approval: Arc<dyn ApprovalPort>) -> WalletServer {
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
        approval.clone(),
        Arc::new(HttpConnectorFactory::new(true)),
    )
    .await
    .expect("in-memory engine");
    WalletServer::new(WebID::new(), Some(Arc::new(engine)), None, approval)
}
