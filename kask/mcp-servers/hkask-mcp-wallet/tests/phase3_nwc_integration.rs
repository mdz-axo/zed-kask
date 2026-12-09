//! Phase 3 Lightning NWC (NIP-47) integration tests against a mock NIP-47
//! wallet service boundary (D110 §7 Phase 3 verification gate).
//!
//! NWC payments are disabled: NIP-47 has no pre-settlement fee-cap field and
//! every spend intent carries a hard max fee. These tests pin that refusal,
//! the non-spend NWC operations that remain available (balance, make_invoice),
//! and reconciliation of legacy NWC rows written before the disable.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::config::WalletConfig;
use hkask_mcp_wallet::engine::{HttpConnectorFactory, WalletEngine, WalletError};
use hkask_mcp_wallet::storage::LedgerRow;
use hkask_mcp_wallet::test_support::insert_legacy_nwc_row;
use hkask_wallet_core::{WalletNetwork, decode_bolt11, sha256_hex};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

#[derive(Clone)]
struct PayBehavior {
    preimage: String,
    fee_sats: u64,
}

struct MockNwcApprovalPort {
    balance_sats: u64,
    pay_behavior: Mutex<PayBehavior>,
    lookup_responses: Mutex<HashMap<String, WalletNwcResultWire>>,
    approval_calls: Arc<AtomicU64>,
}

impl MockNwcApprovalPort {
    fn new(balance_sats: u64, initial_pay: PayBehavior) -> Self {
        Self {
            balance_sats,
            pay_behavior: Mutex::new(initial_pay),
            lookup_responses: Mutex::new(HashMap::new()),
            approval_calls: Arc::new(AtomicU64::new(0)),
        }
    }

    async fn register_lookup(&self, payment_hash: String, resp: WalletNwcResultWire) {
        self.lookup_responses
            .lock()
            .await
            .insert(payment_hash, resp);
    }
}

#[async_trait]
impl ApprovalPort for MockNwcApprovalPort {
    async fn request_db_unlock(
        &self,
    ) -> Result<(Zeroizing<String>, Zeroizing<[u8; 64]>), ApprovalError> {
        Ok((Zeroizing::new("e".repeat(64)), Zeroizing::new([3u8; 64])))
    }

    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        self.approval_calls.fetch_add(1, Ordering::SeqCst);
        let behavior = self.pay_behavior.lock().await.clone();
        Ok(WalletSpendApprovalWire {
            approval_id: format!("appr-{}", uuid::Uuid::new_v4()),
            intent_id: request.intent_id,
            amount_sats: request.amount_sats,
            max_fee_sats: request.max_fee_sats,
            destination_hash: request.destination_hash,
            network: request.network,
            rail: request.rail,
            expires_at: request.created_at + 120,
            mac_hex: "00".repeat(32),
            remaining_daily_cap_sats: 45_000,
            nwc_preimage: Some(behavior.preimage),
            nwc_fee_paid_sats: Some(behavior.fee_sats),
            nwc_payment_hash: request
                .bolt11
                .as_deref()
                .and_then(|b| decode_bolt11(b).ok())
                .map(|d| d.payment_hash),
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        })
    }

    async fn nwc_query(
        &self,
        operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        match operation {
            WalletNwcOperationWire::GetBalance => Ok(WalletNwcResultWire::Balance {
                balance_sats: self.balance_sats,
            }),
            WalletNwcOperationWire::MakeInvoice {
                amount_sats,
                description,
            } => {
                let inv = cdk_fake_wallet::create_fake_invoice(
                    amount_sats * 1_000,
                    description.unwrap_or_else(|| "nwc receive".to_string()),
                );
                let bolt11 = inv.to_string();
                let decoded = decode_bolt11(&bolt11).expect("decode fake invoice");
                Ok(WalletNwcResultWire::Invoice {
                    bolt11,
                    payment_hash: decoded.payment_hash,
                    amount_sats,
                    expiry: decoded.expires_at_secs,
                })
            }
            WalletNwcOperationWire::LookupInvoice { payment_hash } => self
                .lookup_responses
                .lock()
                .await
                .get(&payment_hash)
                .cloned()
                .ok_or_else(|| ApprovalError::Transport("unknown invoice".to_string())),
        }
    }
}

/// Build a signed BOLT11 invoice with a known preimage so SHA-256(preimage) == payment_hash.
fn build_signed_bolt11_with_known_preimage(
    amount_msat: u64,
    preimage_byte: u8,
) -> (String, String, String) {
    use cdk::lightning_invoice::{Currency, InvoiceBuilder};
    use cdk_common::bitcoin::hashes::{Hash as _, sha256};
    use cdk_common::bitcoin::secp256k1::{Secp256k1, SecretKey};

    let preimage = [preimage_byte; 32];
    let preimage_hex = hex::encode(preimage);
    let payment_hash_hex = sha256_hex(&preimage);
    let payment_hash = sha256::Hash::hash(&preimage);
    let secp = Secp256k1::new();
    let privkey = SecretKey::from_slice(&[0x11u8; 32]).expect("valid privkey");

    let invoice = InvoiceBuilder::new(Currency::Bitcoin)
        .description("nwc test payment".to_string())
        .payment_hash(payment_hash)
        .payment_secret(cdk::lightning_invoice::PaymentSecret([0x22u8; 32]))
        .amount_milli_satoshis(amount_msat)
        .current_timestamp()
        .min_final_cltv_expiry_delta(144)
        .build_signed(|hash| secp.sign_ecdsa_recoverable(hash, &privkey))
        .expect("build signed bolt11");

    (invoice.to_string(), preimage_hex, payment_hash_hex)
}

fn nwc_config(db_path: std::path::PathBuf) -> WalletConfig {
    WalletConfig {
        network: WalletNetwork::Mainnet,
        mainnet_enabled: true,
        per_tx_cap_sats: 10_000,
        daily_cap_sats: 50_000,
        max_fee_sats: 100,
        allowed_mints: Vec::new(),
        default_mint: String::new(),
        nwc_label: "wss://relay.getalby.com/v1".to_string(),
        db_path,
    }
}

#[tokio::test]
async fn nwc_non_spend_operations_remain_available_and_payments_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (bolt11_ok, _preimage_ok, _hash_ok) =
        build_signed_bolt11_with_known_preimage(250_000, 0xAA);
    let port = Arc::new(MockNwcApprovalPort::new(
        123_456,
        PayBehavior {
            preimage: "00".repeat(32),
            fee_sats: 3,
        },
    ));
    let engine = WalletEngine::open_encrypted(
        nwc_config(dir.path().join("nwc.db")),
        Zeroizing::new("f".repeat(64)),
        Zeroizing::new([6u8; 64]),
        port.clone(),
        Arc::new(HttpConnectorFactory::new(false)),
    )
    .await
    .expect("open nwc engine");

    // Receive/query operations remain available.
    let bal = engine.balance().await.expect("balance");
    assert!(bal.nwc_configured);
    assert_eq!(bal.nwc_balance_sats, Some(123_456));

    let created = engine
        .create_invoice("nwc", 500, None, Some("tip".into()))
        .await
        .expect("nwc make_invoice");
    assert_eq!(created.rail, "nwc");
    assert_eq!(created.amount_sats, 500);

    // Payments are refused before a ledger row or approval request exists.
    let err = engine
        .pay_invoice("nwc-idem-1", &bolt11_ok, "nwc", None)
        .await
        .expect_err("NWC payment must be disabled");
    assert!(
        matches!(err, WalletError::PolicyDenied(_)),
        "unexpected error: {err}"
    );
    assert!(
        err.to_string().contains("NWC payments are disabled"),
        "unexpected error: {err}"
    );
    assert_eq!(
        port.approval_calls.load(Ordering::SeqCst),
        0,
        "approval must not be requested for a disabled NWC payment"
    );
    let rows = engine
        .transactions(Some("nwc"), None, None, Some(10), Some(0))
        .expect("nwc rows");
    assert!(rows.is_empty(), "no ledger row may be written: {rows:?}");
}

/// F059 regression: the operator decision is to disable NWC wherever the fee
/// cap is a hard pre-settlement limit. Every spend intent carries such a cap,
/// so the payment is refused before the wallet can settle an over-cap fee.
#[tokio::test]
async fn nwc_fee_cap_decision_refuses_payment_before_settlement() {
    let dir = tempfile::tempdir().expect("tempdir");
    let port = Arc::new(MockNwcApprovalPort::new(
        123_456,
        PayBehavior {
            preimage: "00".repeat(32),
            fee_sats: 101, // config max_fee_sats is 100
        },
    ));
    let engine = WalletEngine::open_encrypted(
        nwc_config(dir.path().join("nwc.db")),
        Zeroizing::new("f".repeat(64)),
        Zeroizing::new([6u8; 64]),
        port.clone(),
        Arc::new(HttpConnectorFactory::new(false)),
    )
    .await
    .expect("open nwc engine");

    let (bolt11_fee, _preimage_fee, _hash_fee) =
        build_signed_bolt11_with_known_preimage(250_000, 0xDD);
    let err = engine
        .pay_invoice("nwc-idem-fee-cap", &bolt11_fee, "nwc", None)
        .await
        .expect_err("NWC payment must be disabled before settlement");
    assert!(
        matches!(err, WalletError::PolicyDenied(_)),
        "unexpected error: {err}"
    );
    assert_eq!(
        port.approval_calls.load(Ordering::SeqCst),
        0,
        "the wallet must not be asked to settle an over-cap payment"
    );
    let rows = engine
        .transactions(Some("nwc"), None, None, Some(10), Some(0))
        .expect("nwc rows");
    assert!(rows.is_empty(), "no ledger row may be written: {rows:?}");
}

/// Rows written by earlier versions must remain reconcilable after the
/// disable: a crash after the NWC row was written but before approval
/// returned cannot strand an uncertain payment.
#[tokio::test]
async fn reconcile_resolves_legacy_nwc_rows() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (_bolt11, preimage, payment_hash) = build_signed_bolt11_with_known_preimage(250_000, 0xCD);
    let port = Arc::new(MockNwcApprovalPort::new(
        0,
        PayBehavior {
            preimage: "00".repeat(32),
            fee_sats: 0,
        },
    ));
    let engine = WalletEngine::open_encrypted(
        nwc_config(dir.path().join("awaiting.db")),
        Zeroizing::new("e".repeat(64)),
        Zeroizing::new([5u8; 64]),
        port.clone(),
        Arc::new(HttpConnectorFactory::new(false)),
    )
    .await
    .expect("open nwc engine");

    let now = 1_700_000_000;
    insert_legacy_nwc_row(
        &engine,
        LedgerRow {
            id: uuid::Uuid::new_v4().to_string(),
            idempotency_key: "nwc-awaiting-crash".to_string(),
            direction: "outbound".to_string(),
            rail: "nwc".to_string(),
            network: "mainnet".to_string(),
            mint_url: None,
            payment_hash: Some(payment_hash.clone()),
            amount_sats: 250,
            fee_sats: 2,
            status: "awaiting_approval".to_string(),
            target_summary: "legacy NWC payment".to_string(),
            nostr_event_id: None,
            approval_id: None,
            created_at: now,
            updated_at: now,
            saga_id: None,
            quote_id: None,
            preimage: None,
        },
    )
    .expect("insert legacy row");

    port.register_lookup(
        payment_hash.clone(),
        WalletNwcResultWire::Lookup {
            payment_hash: payment_hash.clone(),
            state: "settled".to_string(),
            preimage: Some(preimage),
            fee_paid_sats: Some(2),
        },
    )
    .await;
    let report = engine.reconcile().await.expect("reconcile");
    assert_eq!(report.nwc_reconciled_settled, 1);
    assert_eq!(report.pending_ledger_rows_remaining, 0, "{report:?}");

    let rows = engine
        .transactions(Some("nwc"), None, None, Some(10), Some(0))
        .expect("all nwc rows");
    let row = rows
        .iter()
        .find(|row| row.idempotency_key == "nwc-awaiting-crash")
        .expect("legacy row exists");
    assert_eq!(row.status, "settled", "{row:?}");
}
