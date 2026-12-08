//! Cross-crate test doubles for the wallet's approval port.
//!
//! Single-sourced here so the wallet's integration tests and the WoN regtest
//! harness share one implementation instead of drifting copies (the jscpd
//! cross-file clusters between `tests/won_settlement*.rs` and
//! `interop/regtest/src/lib.rs`). Compiled unconditionally, like the other
//! crates' `test_support` modules; never called from production paths.

use std::sync::Arc;

use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_types::WebID;
use hkask_wallet_core::WalletNetwork;
use zeroize::Zeroizing;

use crate::approval::{ApprovalError, ApprovalPort};
use crate::config::WalletConfig;
use crate::engine::{HttpConnectorFactory, WalletEngine, WalletError};
use crate::server::WalletServer;
use crate::storage::LedgerRow;

/// Approval port that approves every spend. `echo_won_fields` mirrors the
/// request's WoN settlement fields into the receipt, as the editor does for
/// a `won-2-of-3-presigned-v1` spend.
pub struct ApprovePort {
    approval_id: String,
    echo_won_fields: bool,
}

impl ApprovePort {
    pub fn new(approval_id: impl Into<String>, echo_won_fields: bool) -> Self {
        Self {
            approval_id: approval_id.into(),
            echo_won_fields,
        }
    }
}

/// Insert a legacy NWC ledger row so reconciliation tests can exercise rows
/// written before NWC payments were disabled.
pub fn insert_legacy_nwc_row(engine: &WalletEngine, row: LedgerRow) -> Result<(), WalletError> {
    engine.insert_ledger_row_for_test(&row)
}

/// In-memory regtest wallet server with the caller's approval port.
pub async fn test_server(approval: Arc<dyn ApprovalPort>) -> WalletServer {
    let config = WalletConfig {
        network: WalletNetwork::Regtest,
        mainnet_enabled: false,
        per_tx_cap_sats: 10_000,
        daily_cap_sats: 50_000,
        max_fee_sats: 100,
        allowed_mints: vec![],
        default_mint: String::new(),
        nwc_label: String::new(),
        db_path: std::env::temp_dir()
            .join(format!("hkask-wallet-test-{}.db", uuid::Uuid::new_v4())),
    };
    let engine = WalletEngine::open_in_memory(
        config,
        Zeroizing::new([1u8; 64]),
        approval.clone(),
        Arc::new(HttpConnectorFactory::new(true)),
    )
    .await
    .expect("in-memory engine");
    WalletServer::new(WebID::new(), Some(Arc::new(engine)), None, approval)
}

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
            approval_id: self.approval_id.clone(),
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
            won_tx_hex: if self.echo_won_fields {
                request.won_tx_hex
            } else {
                None
            },
            won_psbt: if self.echo_won_fields {
                request.won_psbt
            } else {
                None
            },
            won_condition_id: if self.echo_won_fields {
                request.won_condition_id
            } else {
                None
            },
            won_commit_id: if self.echo_won_fields {
                request.won_commit_id
            } else {
                None
            },
        })
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }
}
