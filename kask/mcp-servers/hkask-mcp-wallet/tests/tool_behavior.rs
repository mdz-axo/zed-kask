//! Tool-behavior contract tests for `hkask-mcp-wallet` through the public
//! `Parameters<T>` MCP tool seam (required by `kask/scripts/check-mcp-tool-tests.sh`).

use std::sync::Arc;

use hkask_mcp_test_support::parse_envelope;
use hkask_mcp_wallet::approval::UnavailableApprovalPort;
use hkask_mcp_wallet::config::WalletConfig;
use hkask_mcp_wallet::engine::{HttpConnectorFactory, WalletEngine};
use hkask_mcp_wallet::server::{
    RailParam, WalletBalanceParams, WalletCreateInvoiceParams, WalletDecodePaymentParams,
    WalletPayInvoiceParams, WalletReceiveEcashParams, WalletRestoreFromSeedParams,
    WalletSendEcashParams, WalletServer, WalletStatusParams, WalletTransactionsParams,
};
use hkask_types::WebID;
use hkask_wallet_core::WalletNetwork;
use rmcp::handler::server::wrapper::Parameters;
use zeroize::Zeroizing;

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
        Arc::new(UnavailableApprovalPort),
        Arc::new(HttpConnectorFactory::new(true)),
    )
    .await
    .expect("in-memory engine");
    WalletServer::new(
        WebID::new(),
        Some(Arc::new(engine)),
        None,
        Arc::new(UnavailableApprovalPort),
    )
}

#[tokio::test]
async fn wallet_status_and_balance_and_transactions_return_annotated_json() {
    let server = test_server().await;

    let status_json = server
        .wallet_status(Parameters(WalletStatusParams {}))
        .await
        .expect("wallet_status");
    let status = parse_envelope(&status_json);
    assert_eq!(status["network"], "regtest");
    assert_eq!(status["mainnet_enabled"], false);
    assert_eq!(status["db_unlocked"], true);

    // Live-output schema pin: `wallet_status` payload deserializes cleanly
    // into the shared `WalletStatusResponseWire` DTO used by `nostr_panel`.
    let wire: hkask_ipc_wire::wallet_wire::WalletStatusResponseWire =
        serde_json::from_value(status.clone())
            .expect("live wallet_status output must match WalletStatusResponseWire");
    assert_eq!(wire.network.as_deref(), Some("regtest"));
    assert_eq!(wire.mainnet_enabled, Some(false));
    assert_eq!(wire.db_unlocked, Some(true));
    assert_eq!(wire.per_tx_cap_sats, Some(10_000));
    assert_eq!(wire.daily_cap_sats, Some(50_000));
    assert_eq!(wire.max_fee_sats, Some(100));
    assert_eq!(wire.pending_reconciliation_count, Some(0));
    assert!(wire.p2pk_xonly_pubkey.is_some());

    let bal_json = server
        .wallet_balance(Parameters(WalletBalanceParams {}))
        .await
        .expect("wallet_balance");
    let bal = parse_envelope(&bal_json);
    assert_eq!(bal["total_confirmed_sats"], 0);

    let tx_json = server
        .wallet_transactions(Parameters(WalletTransactionsParams::default()))
        .await
        .expect("wallet_transactions");
    let tx = parse_envelope(&tx_json);
    assert_eq!(tx["count"], 0);
}

#[tokio::test]
async fn wallet_decode_payment_and_invalid_inputs_fail_with_typed_errors() {
    let server = test_server().await;

    let lnaddr_json = server
        .wallet_decode_payment(Parameters(WalletDecodePaymentParams {
            input: "alice@example.com".to_string(),
        }))
        .await
        .expect("decode lightning address");
    let lnaddr = parse_envelope(&lnaddr_json);
    assert_eq!(lnaddr["kind"], "lightning_address");

    // Empty input is rejected
    assert!(
        server
            .wallet_decode_payment(Parameters(WalletDecodePaymentParams {
                input: "   ".to_string(),
            }))
            .await
            .is_err()
    );

    // Zero-amount create_invoice is rejected
    assert!(
        server
            .wallet_create_invoice(Parameters(WalletCreateInvoiceParams {
                rail: RailParam::Cashu,
                amount_sats: 0,
                mint_url: None,
                description: None,
            }))
            .await
            .is_err()
    );

    // Spend without approval port fails closed (T1)
    assert!(
        server
            .wallet_send_ecash(Parameters(WalletSendEcashParams {
                idempotency_key: "idem-1".to_string(),
                amount_sats: 100,
                mint_url: None,
                p2pk_pubkey: None,
                memo: None,
            }))
            .await
            .is_err()
    );
    assert!(
        server
            .wallet_pay_invoice(Parameters(WalletPayInvoiceParams {
                idempotency_key: "idem-2".to_string(),
                bolt11: "not-a-bolt11".to_string(),
                rail: RailParam::Cashu,
                mint_url: None,
            }))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn locked_wallet_server_reports_locked_status_and_refuses_balance() {
    let server = WalletServer::new(
        WebID::new(),
        None,
        Some("keychain locked".to_string()),
        Arc::new(UnavailableApprovalPort),
    );
    let status_json = server
        .wallet_status(Parameters(WalletStatusParams {}))
        .await
        .expect("locked status succeeds");
    let status = parse_envelope(&status_json);
    assert_eq!(status["db_unlocked"], false);

    let err = server
        .wallet_balance(Parameters(WalletBalanceParams {}))
        .await
        .expect_err("locked server must refuse wallet_balance");
    assert_eq!(err.kind, hkask_types::McpErrorKind::FailedPrecondition);

    // Pure-local decode works even while the wallet DB is locked
    let decoded_json = server
        .wallet_decode_payment(Parameters(WalletDecodePaymentParams {
            input: "alice@example.com".to_string(),
        }))
        .await
        .expect("pure-local decode must work while locked");
    let decoded = parse_envelope(&decoded_json);
    assert_eq!(decoded["kind"], "lightning_address");
}

#[tokio::test]
async fn wallet_send_ecash_fails_fast_on_per_tx_cap_with_permission_denied() {
    let server = test_server().await;
    let err = server
        .wallet_send_ecash(Parameters(WalletSendEcashParams {
            idempotency_key: "idem-over-cap".to_string(),
            amount_sats: 20_000,
            mint_url: None,
            p2pk_pubkey: None,
            memo: None,
        }))
        .await
        .expect_err("over per_tx_cap_sats must fail fast");
    assert_eq!(err.kind, hkask_types::McpErrorKind::PermissionDenied);
    assert!(
        err.to_string().contains("per-transaction cap"),
        "expected per-transaction cap refusal, got: {err}"
    );
}

/// A7 (`exp_a2be8e6e7445464585ad131f4519eed4`) task 2: `acn_commit_escrow_approval_gate`.
///
/// expect: an unattended ACN escrow spend through `wallet_send_ecash` without
/// native editor `ApprovalPort::request_spend_approval` approval deterministically
/// fails closed with zero sats spent and zero settled transactions.
#[tokio::test]
async fn acn_commit_escrow_approval_gate() {
    let server = test_server().await;

    let send_err = server
        .wallet_send_ecash(Parameters(WalletSendEcashParams {
            idempotency_key: "a7-acn-escrow-001".to_string(),
            amount_sats: 100,
            mint_url: None,
            memo: Some("ACN commit escrow lock: a7-loopback-ask-001".to_string()),
            p2pk_pubkey: None,
        }))
        .await
        .expect_err("unattended ACN escrow spend must be refused without ApprovalPort");
    assert!(
        !send_err.to_string().is_empty(),
        "refusal carries a diagnostic reason"
    );

    let pay_err = server
        .wallet_pay_invoice(Parameters(WalletPayInvoiceParams {
            idempotency_key: "a7-acn-pay-001".to_string(),
            rail: RailParam::Nwc,
            bolt11: "lnbcrt100n1p0test".to_string(),
            mint_url: None,
        }))
        .await
        .expect_err("unattended NWC settlement must be refused without ApprovalPort");
    assert!(
        !pay_err.to_string().is_empty(),
        "NWC refusal carries a diagnostic reason"
    );

    let tx_json = server
        .wallet_transactions(Parameters(WalletTransactionsParams::default()))
        .await
        .expect("wallet_transactions");
    let tx = parse_envelope(&tx_json);
    assert_eq!(
        tx["count"], 0,
        "zero transactions settle when ApprovalPort is absent"
    );
}

/// WoN settlement spend gate.
///
/// expect: a WoN-labelled settlement spend through `wallet_send_ecash` without
/// native editor `ApprovalPort::request_spend_approval` approval fails closed
/// with zero sats spent and zero settled transactions.
#[tokio::test]
async fn won_settlement_spend_requires_approval_port() {
    let server = test_server().await;

    let send_err = server
        .wallet_send_ecash(Parameters(WalletSendEcashParams {
            idempotency_key: "won-settlement-001".to_string(),
            amount_sats: 250_000,
            mint_url: None,
            memo: Some("WoN settlement: synthetic regtest commit".to_string()),
            p2pk_pubkey: None,
        }))
        .await
        .expect_err("unattended WoN settlement spend must be refused without ApprovalPort");
    assert!(
        !send_err.to_string().is_empty(),
        "refusal carries a diagnostic reason"
    );

    let tx_json = server
        .wallet_transactions(Parameters(WalletTransactionsParams::default()))
        .await
        .expect("wallet_transactions");
    let tx = parse_envelope(&tx_json);
    assert_eq!(
        tx["count"], 0,
        "zero transactions settle when ApprovalPort is absent"
    );
}

#[tokio::test]
async fn wallet_receive_ecash_enforces_mutual_exclusivity_mint_allowlist_and_lock_state() {
    let server = test_server().await;

    // Neither token nor mint_url+proofs_json
    let neither = server
        .wallet_receive_ecash(Parameters(WalletReceiveEcashParams {
            token: None,
            mint_url: None,
            proofs_json: None,
            nostr_event_id: None,
        }))
        .await
        .expect_err("neither token nor nutzap proofs must fail");
    assert_eq!(neither.kind, hkask_types::McpErrorKind::InvalidArgument);

    // Both token and mint_url+proofs_json (mutually exclusive)
    let both = server
        .wallet_receive_ecash(Parameters(WalletReceiveEcashParams {
            token: Some("cashuAeyJ0b2tlbiI6W119".to_string()),
            mint_url: Some("https://mint.example".to_string()),
            proofs_json: Some(vec!["{}".to_string()]),
            nostr_event_id: None,
        }))
        .await
        .expect_err("both token and nutzap proofs must fail");
    assert_eq!(both.kind, hkask_types::McpErrorKind::InvalidArgument);

    // Incomplete nutzap pair (mint_url without proofs_json)
    let partial = server
        .wallet_receive_ecash(Parameters(WalletReceiveEcashParams {
            token: None,
            mint_url: Some("https://mint.example".to_string()),
            proofs_json: None,
            nostr_event_id: None,
        }))
        .await
        .expect_err("mint_url without proofs_json must fail");
    assert_eq!(partial.kind, hkask_types::McpErrorKind::InvalidArgument);

    // Untrusted mint URL is refused against empty allowlist
    let untrusted = server
        .wallet_receive_ecash(Parameters(WalletReceiveEcashParams {
            token: None,
            mint_url: Some("https://untrusted-mint.example".to_string()),
            proofs_json: Some(vec!["{}".to_string()]),
            nostr_event_id: None,
        }))
        .await
        .expect_err("untrusted mint must be refused");
    assert_ne!(untrusted.kind, hkask_types::McpErrorKind::Internal);

    // Locked wallet DB refuses receive_ecash with FailedPrecondition
    let locked = WalletServer::new(
        WebID::new(),
        None,
        Some("keychain locked".to_string()),
        Arc::new(UnavailableApprovalPort),
    );
    let locked_err = locked
        .wallet_receive_ecash(Parameters(WalletReceiveEcashParams {
            token: Some("cashuAeyJ0b2tlbiI6W119".to_string()),
            mint_url: None,
            proofs_json: None,
            nostr_event_id: None,
        }))
        .await
        .expect_err("locked server must refuse wallet_receive_ecash");
    assert_eq!(
        locked_err.kind,
        hkask_types::McpErrorKind::FailedPrecondition
    );
}

#[tokio::test]
async fn wallet_restore_from_seed_fails_closed_when_locked_unallowlisted_or_unapproved() {
    let locked = WalletServer::new(
        WebID::new(),
        None,
        Some("keychain locked".to_string()),
        Arc::new(UnavailableApprovalPort),
    );
    let locked_err = locked
        .wallet_restore_from_seed(Parameters(WalletRestoreFromSeedParams { mint_url: None }))
        .await
        .expect_err("locked server must refuse wallet_restore_from_seed");
    assert_eq!(
        locked_err.kind,
        hkask_types::McpErrorKind::FailedPrecondition
    );

    let server = test_server().await;
    let unallowlisted = server
        .wallet_restore_from_seed(Parameters(WalletRestoreFromSeedParams {
            mint_url: Some("https://untrusted-mint.example".to_string()),
        }))
        .await
        .expect_err("unallowlisted mint must be refused");
    assert_ne!(unallowlisted.kind, hkask_types::McpErrorKind::Internal);

    let no_approval = server
        .wallet_restore_from_seed(Parameters(WalletRestoreFromSeedParams { mint_url: None }))
        .await
        .expect_err("restore without approval port / allowlisted mints must fail closed");
    assert_ne!(no_approval.kind, hkask_types::McpErrorKind::Internal);
}

#[tokio::test]
async fn wallet_spend_tools_enforce_mainnet_gate_and_nonblank_idempotency_key() {
    // Mainnet with mainnet_enabled=false must fail closed before any spend
    let dir = tempfile::tempdir().expect("tempdir");
    let mainnet_cfg = WalletConfig {
        network: WalletNetwork::Mainnet,
        mainnet_enabled: false,
        per_tx_cap_sats: 10_000,
        daily_cap_sats: 50_000,
        max_fee_sats: 100,
        allowed_mints: vec![],
        default_mint: String::new(),
        nwc_label: String::new(),
        db_path: dir.path().join("mainnet-gated.db"),
    };
    let mainnet_engine = WalletEngine::open_in_memory(
        mainnet_cfg,
        Zeroizing::new([2u8; 64]),
        Arc::new(UnavailableApprovalPort),
        Arc::new(HttpConnectorFactory::new(true)),
    )
    .await
    .expect("in-memory mainnet-gated engine");
    let mainnet_server = WalletServer::new(
        WebID::new(),
        Some(Arc::new(mainnet_engine)),
        None,
        Arc::new(UnavailableApprovalPort),
    );

    let send_mainnet = mainnet_server
        .wallet_send_ecash(Parameters(WalletSendEcashParams {
            idempotency_key: "idem-mainnet-send".to_string(),
            amount_sats: 100,
            mint_url: None,
            p2pk_pubkey: None,
            memo: None,
        }))
        .await
        .expect_err("mainnet send must be refused when mainnet_enabled=false");
    assert_eq!(
        send_mainnet.kind,
        hkask_types::McpErrorKind::PermissionDenied,
        "expected PermissionDenied for mainnet gate, got: {send_mainnet}"
    );

    let signed_mainnet_bolt11 = {
        use cdk::lightning_invoice::{Currency, InvoiceBuilder, PaymentSecret};
        use cdk_common::bitcoin::hashes::{Hash as _, sha256};
        use cdk_common::bitcoin::secp256k1::{Secp256k1, SecretKey};

        let secp = Secp256k1::new();
        let privkey = SecretKey::from_slice(&[0x11u8; 32]).expect("valid privkey");
        InvoiceBuilder::new(Currency::Bitcoin)
            .description("mainnet gate test".to_string())
            .payment_hash(sha256::Hash::hash(&[0x33u8; 32]))
            .payment_secret(PaymentSecret([0x22u8; 32]))
            .amount_milli_satoshis(100_000)
            .current_timestamp()
            .min_final_cltv_expiry_delta(144)
            .build_signed(|hash| secp.sign_ecdsa_recoverable(hash, &privkey))
            .expect("build signed mainnet bolt11")
            .to_string()
    };

    let pay_mainnet = mainnet_server
        .wallet_pay_invoice(Parameters(WalletPayInvoiceParams {
            idempotency_key: "idem-mainnet-pay".to_string(),
            bolt11: signed_mainnet_bolt11,
            rail: RailParam::Cashu,
            mint_url: None,
        }))
        .await
        .expect_err("mainnet pay must be refused when mainnet_enabled=false");
    assert_eq!(
        pay_mainnet.kind,
        hkask_types::McpErrorKind::PermissionDenied,
        "expected PermissionDenied for mainnet gate, got: {pay_mainnet}"
    );

    // Blank idempotency_key must be rejected on both spend tools
    let regtest = test_server().await;
    let blank_send = regtest
        .wallet_send_ecash(Parameters(WalletSendEcashParams {
            idempotency_key: "   ".to_string(),
            amount_sats: 100,
            mint_url: None,
            p2pk_pubkey: None,
            memo: None,
        }))
        .await
        .expect_err("blank idempotency_key must fail on wallet_send_ecash");
    assert_eq!(blank_send.kind, hkask_types::McpErrorKind::InvalidArgument);

    let blank_pay = regtest
        .wallet_pay_invoice(Parameters(WalletPayInvoiceParams {
            idempotency_key: "   ".to_string(),
            bolt11: "lnbcrt100n1p0test".to_string(),
            rail: RailParam::Cashu,
            mint_url: None,
        }))
        .await
        .expect_err("blank idempotency_key must fail on wallet_pay_invoice");
    assert_eq!(blank_pay.kind, hkask_types::McpErrorKind::InvalidArgument);
}
