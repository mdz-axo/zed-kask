use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::won_settlement::{
    WonSettlementProposal, approval_request, request_settlement_approval,
};
use hkask_won::SettlementRow;
use zeroize::Zeroizing;

fn proposal(row: SettlementRow) -> WonSettlementProposal {
    WonSettlementProposal {
        row,
        txid: "ab".repeat(32),
        tx_hex: "00".into(),
        network: "regtest".into(),
        amount_sats: 1_000_000,
        max_fee_sats: 1_000,
        destination_summary: format!("WoN {} settlement", row.as_str()),
        destination_hash: "cd".repeat(32),
    }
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
        Err(ApprovalError::Declined("operator declined".into()))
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
            approval_id: "approval-1".into(),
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
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        })
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }
}

#[tokio::test]
async fn every_settlement_row_fails_closed_without_approval() {
    for row in [
        SettlementRow::Satisfied,
        SettlementRow::Rejected,
        SettlementRow::Timeout,
    ] {
        let proposal = proposal(row);
        let request = approval_request(
            &proposal,
            format!("intent-{}", row.as_str()),
            format!("idem-{}", row.as_str()),
            0,
        );
        assert_eq!(request.rail, "won-2-of-3-presigned-v1");
        assert_eq!(request.amount_sats, 1_000_000);
        assert_eq!(request.max_fee_sats, 1_000);
        assert_eq!(request.destination_hash, "cd".repeat(32));
        assert_eq!(request.won_tx_hex.as_deref(), Some("00"));
        let error = request_settlement_approval(&DeclinePort, request)
            .await
            .expect_err("unapproved settlement must fail closed");
        assert!(matches!(error, ApprovalError::Declined(_)), "{error}");
    }
}

#[tokio::test]
async fn approved_settlement_returns_the_editor_receipt() {
    let proposal = proposal(SettlementRow::Satisfied);
    let request = approval_request(&proposal, "intent-1".into(), "idem-1".into(), 0);
    let approval = request_settlement_approval(&ApprovePort, request)
        .await
        .expect("approved");
    assert_eq!(approval.approval_id, "approval-1");
    assert_eq!(approval.amount_sats, 1_000_000);
    assert_eq!(approval.rail, "won-2-of-3-presigned-v1");
}
