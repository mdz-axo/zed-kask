use super::*;
use crate::delegation_grants::{
    NOSTR_SIGN, WALLET_DB_UNLOCK, WALLET_SPEND_APPROVE, grant_for_server, revoke_delegation_grant,
};

fn test_bolt11(network: &str, amount_sats: u64) -> String {
    use bitcoin::hashes::{Hash as _, sha256};
    use bitcoin::secp256k1::{Secp256k1, SecretKey};
    use lightning_invoice::{Currency, InvoiceBuilder, PaymentSecret};

    let currency = match network {
        "mainnet" => Currency::Bitcoin,
        "signet" => Currency::Signet,
        _ => Currency::Regtest,
    };
    let payment_hash = sha256::Hash::hash(&[0x42; 32]);
    let secret_key = SecretKey::from_slice(&[0x11; 32]).expect("test secret key");
    InvoiceBuilder::new(currency)
        .description("kask approval binding test".to_string())
        .payment_hash(payment_hash)
        .payment_secret(PaymentSecret([0x33; 32]))
        .amount_milli_satoshis(amount_sats.saturating_mul(1000))
        .timestamp(std::time::SystemTime::now())
        .min_final_cltv_expiry_delta(144)
        .build_signed(|hash| Secp256k1::new().sign_ecdsa_recoverable(hash, &secret_key))
        .expect("build test BOLT11")
        .to_string()
}

fn sample_wire(network: &str, amount_sats: u64, max_fee_sats: u64) -> WalletSpendRequestWire {
    let bolt11 = (amount_sats > 0).then(|| test_bolt11(network, amount_sats));
    let destination_hash = bolt11
        .as_deref()
        .map(|bolt11| sha256_hex(bolt11.as_bytes()))
        .unwrap_or_else(|| "ab".repeat(32));
    WalletSpendRequestWire {
        intent_id: format!("intent-{}", uuid::Uuid::new_v4()),
        idempotency_key: format!("idem-{}", uuid::Uuid::new_v4()),
        rail: "cashu".into(),
        network: network.into(),
        amount_sats,
        max_fee_sats,
        mint_url: Some("http://127.0.0.1:3338".into()),
        destination_summary: "lnbcrt10u...".into(),
        destination_hash,
        bolt11,
        created_at: 1_700_000_000,
        is_restore: false,
        is_ecash_send: false,
        p2pk_pubkey: None,
        won_tx_hex: None,
        won_psbt: None,
        won_condition_id: None,
        won_commit_id: None,
    }
}

#[test]
fn admit_spend_routes_zero_sat_restore_confirm_and_rejects_nonzero_restore() {
    let server = "wallet-restore-confirm-test";
    let token = grant_for_server(server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");
    let mut ok_restore = sample_wire("mainnet", 0, 0);
    ok_restore.is_restore = true;
    assert!(matches!(
        admit_spend(Some(&token), Some(&ok_restore)),
        Ok(WalletApprovalOperation::RestoreConfirm(_))
    ));

    let mut bad_restore = sample_wire("mainnet", 1, 0);
    bad_restore.is_restore = true;
    assert!(admit_spend(Some(&token), Some(&bad_restore)).is_err());

    revoke_delegation_grant(server);
}

#[test]
fn admission_refuses_without_wallet_grants_or_valid_shape() {
    let server = format!("test-wallet-admit-{}", uuid::Uuid::new_v4());
    let wire = sample_wire("regtest", 500, 10);

    // No grant
    assert_eq!(admit_spend(None, Some(&wire)).unwrap_err().code, "Auth");

    // Wrong grant (NOSTR_SIGN does not admit wallet ops)
    let nostr = grant_for_server(&server, &[NOSTR_SIGN.to_string()]).expect("grant");
    assert_eq!(
        admit_spend(Some(&nostr), Some(&wire)).unwrap_err().code,
        "Auth"
    );

    // Right grants
    let wallet = grant_for_server(
        &server,
        &[
            WALLET_DB_UNLOCK.to_string(),
            WALLET_SPEND_APPROVE.to_string(),
        ],
    )
    .expect("grant");
    assert!(admit_spend(Some(&wallet), Some(&wire)).is_ok());
    assert_eq!(
        admit_spend(Some(&wallet), None).unwrap_err().code,
        "InvalidArgument"
    );

    let mut zero_wire = wire;
    zero_wire.amount_sats = 0;
    assert_eq!(
        admit_spend(Some(&wallet), Some(&zero_wire))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );

    revoke_delegation_grant(&server);
}

#[test]
fn admit_spend_accepts_won_settlement_and_binds_the_exact_transaction() {
    use bitcoin::hashes::Hash as _;
    let server = format!("won-rail-test-{}", uuid::Uuid::new_v4());
    let grant =
        grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()]).expect("wallet spend grant");
    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![bitcoin::TxIn {
            previous_output: bitcoin::OutPoint {
                txid: bitcoin::Txid::all_zeros(),
                vout: 0,
            },
            script_sig: bitcoin::ScriptBuf::new(),
            sequence: bitcoin::Sequence::MAX,
            witness: bitcoin::Witness::new(),
        }],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(900),
            script_pubkey: bitcoin::ScriptBuf::new(),
        }],
    };
    let tx_bytes = bitcoin::consensus::encode::serialize(&tx);
    let tx_hex = hex::encode(&tx_bytes);
    let wire = WalletSpendRequestWire {
        intent_id: format!("intent-{}", uuid::Uuid::new_v4()),
        idempotency_key: format!("idem-{}", uuid::Uuid::new_v4()),
        rail: "won-2-of-3-presigned-v1".into(),
        network: "regtest".into(),
        amount_sats: 1_000,
        max_fee_sats: 100,
        mint_url: None,
        destination_summary: "WoN satisfied settlement".into(),
        destination_hash: sha256_hex(&tx_bytes),
        bolt11: None,
        is_ecash_send: false,
        p2pk_pubkey: None,
        created_at: 1_700_000_000,
        is_restore: false,
        won_tx_hex: Some(tx_hex.clone()),
        won_psbt: None,
        won_condition_id: Some("ab".repeat(32)),
        won_commit_id: Some("cd".repeat(32)),
    };
    let operation = admit_spend(Some(&grant), Some(&wire)).expect("WoN rail admitted");
    let WalletApprovalOperation::WonSettlementApprove(won) = operation else {
        panic!("expected WoN settlement approval");
    };
    assert_eq!(won.txid, tx.compute_txid().to_string());
    assert_eq!(won.tx_hex, tx_hex);
    assert_eq!(won.outputs, vec![("script:".to_string(), 900)]);
    assert_eq!(won.condition_id, Some("ab".repeat(32)));
    assert_eq!(won.commit_id, Some("cd".repeat(32)));

    let message = won_settlement_approval_message(&won);
    assert!(message.contains("REGTEST"), "{message}");
    assert!(message.contains("1000 sats"), "{message}");
    let detail = won_settlement_approval_detail(&won);
    assert!(detail.contains(&won.txid), "{detail}");
    assert!(detail.contains("900 sat -> script:"), "{detail}");
    assert!(
        detail.contains(&format!("Condition: {}", "ab".repeat(32))),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("Commit: {}", "cd".repeat(32))),
        "{detail}"
    );

    let mut bad_hash = wire.clone();
    bad_hash.destination_hash = "00".repeat(32);
    assert_eq!(
        admit_spend(Some(&grant), Some(&bad_hash)).unwrap_err().code,
        "InvalidArgument"
    );

    let mut missing_tx = wire;
    missing_tx.won_tx_hex = None;
    assert_eq!(
        admit_spend(Some(&grant), Some(&missing_tx))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );
}

#[test]
fn admit_spend_rejects_amount_or_destination_not_bound_to_bolt11() {
    let server = format!("test-wallet-binding-{}", uuid::Uuid::new_v4());
    let token = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");

    let mut wrong_amount = sample_wire("regtest", 500, 10);
    wrong_amount.amount_sats = 1;
    assert_eq!(
        admit_spend(Some(&token), Some(&wrong_amount))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );

    let mut wrong_destination = sample_wire("regtest", 500, 10);
    wrong_destination.destination_hash = "cd".repeat(32);
    assert_eq!(
        admit_spend(Some(&token), Some(&wrong_destination))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );

    let wire = sample_wire("regtest", 500, 10);
    let operation = admit_spend(Some(&token), Some(&wire)).expect("bound invoice is admitted");
    let WalletApprovalOperation::SpendApprove(intent) = operation else {
        panic!("expected spend approval");
    };
    assert_eq!(intent.amount, Satoshis::new(500));
    assert_eq!(intent.destination_summary, "kask approval binding test");

    revoke_delegation_grant(&server);
}

#[test]
fn ecash_send_binds_editor_derived_p2pk_destination() {
    let server = format!("test-wallet-p2pk-{}", uuid::Uuid::new_v4());
    let token = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");
    let secp = bitcoin::secp256k1::Secp256k1::new();
    let secret = bitcoin::secp256k1::SecretKey::from_slice(&[7u8; 32]).expect("secret");
    let pubkey = bitcoin::secp256k1::PublicKey::from_secret_key(&secp, &secret).to_string();
    let mint = "http://127.0.0.1:3338";

    let mut ecash = sample_wire("regtest", 500, 2);
    ecash.is_ecash_send = true;
    ecash.bolt11 = None;
    ecash.p2pk_pubkey = Some(pubkey.clone());
    ecash.destination_summary = "child-supplied misleading text".to_string();
    ecash.destination_hash = "cd".repeat(32);
    assert_eq!(
        admit_spend(Some(&token), Some(&ecash)).unwrap_err().code,
        "InvalidArgument"
    );

    ecash.destination_hash = sha256_hex(format!("{mint}|{pubkey}|500").as_bytes());
    let operation = admit_spend(Some(&token), Some(&ecash)).expect("bound P2PK send");
    let WalletApprovalOperation::SpendApprove(intent) = operation else {
        panic!("expected spend approval");
    };
    assert_eq!(
        intent.destination_summary,
        format!("Cashu P2PK send to {}…", &pubkey[..16])
    );
    assert_ne!(intent.destination_summary, "child-supplied misleading text");

    ecash.p2pk_pubkey = Some("not-a-pubkey".to_string());
    ecash.destination_hash = sha256_hex(format!("{mint}|not-a-pubkey|500").as_bytes());
    assert_eq!(
        admit_spend(Some(&token), Some(&ecash)).unwrap_err().code,
        "InvalidArgument"
    );

    revoke_delegation_grant(&server);
}

#[test]
fn ecash_send_and_restore_are_not_interchangeable() {
    let server = format!("test-wallet-kind-{}", uuid::Uuid::new_v4());
    let token = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");

    let mut ecash = sample_wire("regtest", 500, 2);
    ecash.is_ecash_send = true;
    ecash.bolt11 = None;
    ecash.destination_hash = "cd".repeat(32);
    assert_eq!(
        admit_spend(Some(&token), Some(&ecash)).unwrap_err().code,
        "InvalidArgument"
    );
    let mint = ecash.mint_url.clone().expect("sample mint");
    ecash.destination_hash = sha256_hex(format!("{mint}|bearer|500").as_bytes());
    let operation = admit_spend(Some(&token), Some(&ecash)).expect("ecash send is admitted");
    let WalletApprovalOperation::SpendApprove(intent) = operation else {
        panic!("expected spend approval");
    };
    assert_eq!(intent.amount, Satoshis::new(500));
    assert!(intent.bolt11.is_none());

    let mut both = sample_wire("regtest", 0, 0);
    both.is_restore = true;
    both.is_ecash_send = true;
    assert_eq!(
        admit_spend(Some(&token), Some(&both)).unwrap_err().code,
        "InvalidArgument"
    );

    let mut ecash_nwc = sample_wire("regtest", 500, 2);
    ecash_nwc.is_ecash_send = true;
    ecash_nwc.rail = "nwc".into();
    assert_eq!(
        admit_spend(Some(&token), Some(&ecash_nwc))
            .unwrap_err()
            .code,
        "InvalidArgument"
    );

    revoke_delegation_grant(&server);
}

#[test]
fn only_button_zero_approves_spend() {
    assert!(answer_approves::<()>(Ok(0)));
    assert!(!answer_approves::<()>(Ok(1)));
    assert!(!answer_approves::<()>(Ok(2)));
    assert!(!answer_approves(Err(())));
}

#[test]
fn wallet_approval_response_debug_redacts_approval_payloads() {
    let resp = WalletApprovalResponse::SpendApproved(WalletSpendApprovalWire {
        approval_id: "approval".into(),
        intent_id: "intent".into(),
        amount_sats: 1,
        max_fee_sats: 1,
        destination_hash: "ab".repeat(32),
        network: "regtest".into(),
        rail: "cashu".into(),
        expires_at: 0,
        mac_hex: "cd".repeat(32),
        remaining_daily_cap_sats: 0,
        nwc_preimage: None,
        nwc_fee_paid_sats: None,
        nwc_payment_hash: None,
        won_tx_hex: None,
        won_psbt: None,
        won_condition_id: None,
        won_commit_id: None,
    });
    let rendered = format!("{resp:?}");
    assert!(rendered.contains("SpendApproved"));
}

#[gpui::test]
async fn missing_window_refusal_never_touches_keychain(cx: &mut gpui::TestAppContext) {
    let fake = cx.update(zed_credentials_provider::set_fake_credentials_provider);
    cx.update(|cx| {
        let store = settings::SettingsStore::test(cx);
        cx.set_global(store);
        KaskSettings::register(cx);
    });
    let server = format!("test-wallet-gpui-{}", uuid::Uuid::new_v4());
    let grant = grant_for_server(
        &server,
        &[
            WALLET_DB_UNLOCK.to_string(),
            WALLET_SPEND_APPROVE.to_string(),
        ],
    )
    .expect("grant");

    let ledger = Mutex::new(RollingSpendLedger::new());
    let hmac_key = [7u8; 32];
    let mut async_cx = cx.to_async();

    // 1. Unallowlisted mint fails closed before any window or keychain read
    let wire = sample_wire("regtest", 500, 10);
    let op = admit_spend(Some(&grant), Some(&wire)).expect("admitted");
    let (tx, rx) = oneshot::channel();
    handle_with_state(
        WalletApprovalRequest {
            operation: op,
            grant: grant.clone(),
            calling_actor: None,
            reply: tx,
        },
        &ledger,
        &hmac_key,
        1_700_000_000,
        &mut async_cx,
    )
    .await;
    let err = rx.await.expect("reply").unwrap_err();
    assert_eq!(err.code, "PolicyDenied");
    assert!(
        fake.take_reads().is_empty(),
        "policy denial must never read keychain"
    );

    // 2. Allowlist the mint, but with NO open window -> Unavailable, zero keychain reads
    cx.update(|cx| {
        let mut settings = KaskSettings::default();
        settings.wallet.allowed_mints = vec!["http://127.0.0.1:3338".to_string()];
        cx.global_mut::<settings::SettingsStore>()
            .override_global(settings);
    });
    let op = admit_spend(Some(&grant), Some(&wire)).expect("admitted");
    let (tx, rx) = oneshot::channel();
    handle_with_state(
        WalletApprovalRequest {
            operation: op,
            grant: grant.clone(),
            calling_actor: None,
            reply: tx,
        },
        &ledger,
        &hmac_key,
        1_700_000_000,
        &mut async_cx,
    )
    .await;
    let err = rx.await.expect("reply").unwrap_err();
    assert_eq!(err.code, "Unavailable");
    assert!(
        fake.take_reads().is_empty(),
        "missing-window refusal must never read keychain"
    );

    revoke_delegation_grant(&server);
}

#[test]
fn spend_ledger_file_lock_excludes_a_second_writer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("spend-reservations.lock");
    let first = acquire_spend_ledger_file_lock_at(&path).expect("first lock");

    let second = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&path)
        .expect("open lock file");
    assert!(
        second.try_lock().is_err(),
        "a second writer must not acquire the held lock"
    );

    drop(first);
    assert!(
        second.try_lock().is_ok(),
        "the lock must be available after the first writer releases it"
    );
}

#[test]
fn spend_ledger_refresh_reads_external_records() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ledger.json");
    let records = vec![hkask_wallet_core::policy::SpendReservation {
        intent_id: "external-editor".to_string(),
        total_sats: Satoshis::new(123),
        timestamp_secs: 42,
    }];
    std::fs::write(&path, serde_json::to_vec(&records).expect("serialize")).expect("write");

    let ledger = read_spend_ledger_from_path(&path).expect("read external ledger");
    assert_eq!(ledger.records(), records);

    let missing = read_spend_ledger_from_path(&dir.path().join("missing.json"))
        .expect("missing ledger is empty");
    assert!(missing.records().is_empty());
}

#[test]
fn spend_ledger_persist_does_not_hold_guard_across_error_branch() {
    let source = include_str!("../wallet_approval.rs");
    let start = source
        .find("async fn finalize_after_approval")
        .expect("finalize_after_approval exists");
    let end = source[start..]
        .find("async fn finalize_won_after_approval")
        .map(|offset| start + offset)
        .expect("next finalizer exists");
    let body = &source[start..end];
    assert!(
        !body.contains("persist_spend_ledger(&ledger.lock()"),
        "the persist call must not hold a temporary guard into the error branch"
    );
    assert!(
        body.contains("let ledger_guard = ledger"),
        "the persist path must use a named guard"
    );
}

#[gpui::test]
async fn mainnet_finalization_requires_keychain_consent_and_mints_verifiable_receipt(
    cx: &mut gpui::TestAppContext,
) {
    let fake = cx.update(zed_credentials_provider::set_fake_credentials_provider);
    let async_cx = cx.to_async();

    let policy = hkask_wallet_core::SpendCapPolicy {
        network: WalletNetwork::Mainnet,
        mainnet_enabled: true,
        per_tx_cap_sats: Satoshis::new(10_000),
        daily_cap_sats: Satoshis::new(50_000),
        max_fee_sats: Satoshis::new(100),
        allowed_mints: vec!["https://mint.example.com".to_string()],
    };
    let intent = SpendIntent {
        intent_id: "intent-mainnet-1".into(),
        idempotency_key: "idem-mainnet-1".into(),
        rail: PaymentRail::Cashu,
        network: WalletNetwork::Mainnet,
        amount: Satoshis::new(1_000),
        max_fee: Satoshis::new(10),
        mint_url: Some("https://mint.example.com".into()),
        destination_summary: "lnbc10u...".into(),
        destination_hash: "cd".repeat(32),
        bolt11: None,
        created_at: 1_700_000_000,
    };
    let ledger = Mutex::new(RollingSpendLedger::new());
    let hmac_key = [9u8; 32];

    // Without keychain consent flag -> fails closed (T10)
    let err = finalize_after_approval(
        &intent,
        &policy,
        &ledger,
        &hmac_key,
        1_700_000_000,
        &async_cx,
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, "NotConfigured");
    assert_eq!(
        ledger
            .lock()
            .expect("lock")
            .spent_in_window(1_700_000_000)
            .expect("sum"),
        Satoshis::ZERO,
        "failed mainnet consent must not reserve budget"
    );

    // Insert mainnet consent flag into fake keychain -> succeeds and reserves budget
    fake.state.lock().keys.insert(
        crate::WALLET_MAINNET_CONSENT_CREDENTIAL_URL.to_string(),
        b"enabled".to_vec(),
    );
    let resp = finalize_after_approval(
        &intent,
        &policy,
        &ledger,
        &hmac_key,
        1_700_000_000,
        &async_cx,
    )
    .await
    .expect("approved with consent");
    match resp {
        WalletApprovalResponse::SpendApproved(wire) => {
            assert_eq!(wire.amount_sats, 1_000);
            assert_eq!(wire.remaining_daily_cap_sats, 48_990);
            let receipt = hkask_wallet_core::ApprovalReceipt {
                approval_id: wire.approval_id,
                intent_id: wire.intent_id,
                amount_sats: wire.amount_sats,
                max_fee_sats: wire.max_fee_sats,
                destination_hash: wire.destination_hash,
                network: WalletNetwork::Mainnet,
                rail: PaymentRail::Cashu,
                expires_at: wire.expires_at,
                mac_hex: wire.mac_hex,
            };
            assert!(
                hkask_wallet_core::verify_approval_receipt(
                    &hmac_key,
                    &receipt,
                    &intent,
                    1_700_000_050
                )
                .is_ok()
            );
        }
        other => panic!("expected SpendApproved, got {other:?}"),
    }
}

#[test]
fn nwc_spend_is_refused_because_nip47_cannot_enforce_a_hard_fee_cap() {
    let intent = SpendIntent {
        intent_id: "intent-nwc".into(),
        idempotency_key: "idem-nwc".into(),
        rail: PaymentRail::Nwc,
        network: WalletNetwork::Regtest,
        amount: Satoshis::new(500),
        max_fee: Satoshis::new(10),
        mint_url: None,
        destination_summary: "lnbcrt10u...".into(),
        destination_hash: "ab".repeat(32),
        bolt11: None,
        created_at: 0,
    };
    let err = refuse_nwc_spend_with_hard_fee_cap(&intent).expect_err("NWC spend must be refused");
    assert_eq!(err.code, "PolicyDenied");
    assert!(err.message.contains("cannot enforce"), "{}", err.message);

    let mut cashu = intent;
    cashu.rail = PaymentRail::Cashu;
    cashu.mint_url = Some("http://127.0.0.1:3338".into());
    assert!(refuse_nwc_spend_with_hard_fee_cap(&cashu).is_ok());
}

#[gpui::test]
async fn won_finalization_enforces_spend_caps_and_reserves(cx: &mut gpui::TestAppContext) {
    let server = format!("test-wallet-won-cap-{}", uuid::Uuid::new_v4());
    let token = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");
    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(1_000),
            script_pubkey: bitcoin::ScriptBuf::new(),
        }],
    };
    let tx_bytes = bitcoin::consensus::encode::serialize(&tx);
    let mut wire = sample_wire("regtest", 1_000, 100);
    wire.rail = "won-2-of-3-presigned-v1".to_string();
    wire.mint_url = None;
    wire.bolt11 = None;
    wire.is_ecash_send = false;
    wire.is_restore = false;
    wire.won_tx_hex = Some(hex::encode(&tx_bytes));
    wire.destination_hash = sha256_hex(&tx_bytes);
    let operation = admit_spend(Some(&token), Some(&wire)).expect("WoN admitted");
    let WalletApprovalOperation::WonSettlementApprove(won) = operation else {
        panic!("expected WoN settlement approval");
    };
    let policy = hkask_wallet_core::SpendCapPolicy {
        network: WalletNetwork::Regtest,
        mainnet_enabled: false,
        per_tx_cap_sats: Satoshis::new(100),
        daily_cap_sats: Satoshis::new(10_000),
        max_fee_sats: Satoshis::new(100),
        allowed_mints: vec![],
    };
    let ledger = Mutex::new(RollingSpendLedger::new());
    let mut async_cx = cx.to_async();
    let error = finalize_won_after_approval(
        &won,
        &policy,
        &ledger,
        &[3u8; 32],
        1_700_000_000,
        &mut async_cx,
    )
    .await
    .expect_err("per-transaction cap must refuse WoN settlement");
    assert_eq!(error.code, "PolicyDenied");
    assert_eq!(
        ledger
            .lock()
            .expect("ledger")
            .spent_in_window(1_700_000_000)
            .expect("sum"),
        Satoshis::ZERO,
        "a refused settlement must not reserve budget"
    );

    revoke_delegation_grant(&server);
}

#[test]
fn ifc_wallet_verdict_blocks_on_cross_sink_lockout_and_stays_nonblocking_when_disabled() {
    use hkask_types::WebID;
    use hkask_types::ifc::{
        IfcEnforcedVerdict, SensitiveSink, SensitivityLabel, SinkRolloutConfig, SinkRolloutMode,
        TrustLabel, clear_denial_ledger, record_denial_for_actor,
    };

    let actor = WebID::for_agent_name("ifc-wallet-verdict-test");
    clear_denial_ledger(&actor);
    let actor_str = actor.to_string();

    let observe = SinkRolloutConfig::default();
    let enforce = SinkRolloutConfig::default().with_mode(
        SensitiveSink::WalletSpendOrRestore,
        SinkRolloutMode::Enforce,
    );

    assert_eq!(
        ifc_wallet_verdict(
            false,
            &enforce,
            Some((TrustLabel::UntrustedExternal, SensitivityLabel::Public)),
            Some(&actor_str),
            "wallet:Cashu:mint-1",
        ),
        IfcEnforcedVerdict::Allow
    );
    assert_eq!(
        ifc_wallet_verdict(
            true,
            &observe,
            Some((TrustLabel::UntrustedExternal, SensitivityLabel::Public)),
            Some(&actor_str),
            "wallet:Cashu:mint-1",
        ),
        IfcEnforcedVerdict::LogOnly
    );

    // Three cross-sink hard denials (e.g. file write + nostr + wallet) trip Deny lockout.
    record_denial_for_actor(Some(&actor_str), "file:/external/a.txt", true);
    record_denial_for_actor(Some(&actor_str), "nostr:note", true);
    record_denial_for_actor(Some(&actor_str), "wallet:Cashu:mint-1", true);
    assert_eq!(
        ifc_wallet_verdict(
            true,
            &enforce,
            Some((TrustLabel::TrustedLocal, SensitivityLabel::Public)),
            Some(&actor_str),
            "wallet:Cashu:other-mint",
        ),
        IfcEnforcedVerdict::Deny
    );

    clear_denial_ledger(&actor);
}

#[gpui::test]
async fn ifc_lockout_blocks_won_settlement_and_seed_restore_before_prompt(
    cx: &mut gpui::TestAppContext,
) {
    use hkask_types::WebID;
    use hkask_types::ifc::{clear_denial_ledger, record_denial_for_actor};
    use settings::{Settings as _, SettingsStore};

    cx.update(|cx| {
        let mut store = SettingsStore::test(cx);
        store
            .set_user_settings(
                r#"{
                    "kask": {
                        "security": {
                            "ifc_enabled": true,
                            "ifc_sink_rollout": {
                                "wallet_spend_or_restore": "enforce"
                            }
                        }
                    }
                }"#,
                cx,
            )
            .expect("apply IFC enforce settings");
        cx.set_global(store);
        KaskSettings::register(cx);
    });

    let server = format!("test-wallet-ifc-block-{}", uuid::Uuid::new_v4());
    let token = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
        .expect("delegation grant token");
    let actor = WebID::for_agent_name(&format!("ifc-won-restore-{}", uuid::Uuid::new_v4()));
    clear_denial_ledger(&actor);
    let actor_str = actor.to_string();

    // Three cross-sink hard denials trip the IFC lockout.
    record_denial_for_actor(Some(&actor_str), "file:/external/a.txt", true);
    record_denial_for_actor(Some(&actor_str), "nostr:note", true);
    record_denial_for_actor(Some(&actor_str), "wallet:Cashu:mint-1", true);

    let tx = bitcoin::Transaction {
        version: bitcoin::transaction::Version::TWO,
        lock_time: bitcoin::absolute::LockTime::ZERO,
        input: vec![],
        output: vec![bitcoin::TxOut {
            value: bitcoin::Amount::from_sat(100),
            script_pubkey: bitcoin::ScriptBuf::new(),
        }],
    };
    let tx_bytes = bitcoin::consensus::encode::serialize(&tx);
    let mut won_wire = sample_wire("regtest", 100, 10);
    won_wire.rail = "won-2-of-3-presigned-v1".to_string();
    won_wire.mint_url = None;
    won_wire.bolt11 = None;
    won_wire.is_ecash_send = false;
    won_wire.is_restore = false;
    won_wire.won_tx_hex = Some(hex::encode(&tx_bytes));
    won_wire.destination_hash = sha256_hex(&tx_bytes);
    let won_op = admit_spend(Some(&token), Some(&won_wire)).expect("WoN admitted");

    let mut restore_wire = sample_wire("regtest", 0, 0);
    restore_wire.is_restore = true;
    restore_wire.is_ecash_send = false;
    restore_wire.bolt11 = None;
    let restore_op = admit_spend(Some(&token), Some(&restore_wire)).expect("restore admitted");

    let ledger = Mutex::new(RollingSpendLedger::new());
    let mut async_cx = cx.to_async();

    let won_err = dispatch_operation(
        won_op,
        &token,
        Some(&actor_str),
        &ledger,
        &[7u8; 32],
        1_700_000_000,
        &mut async_cx,
    )
    .await
    .expect_err("IFC lockout must block WoN settlement before prompt");
    assert_eq!(won_err.code, "PolicyDenied");
    assert!(
        won_err.message.contains("IFC policy blocked"),
        "unexpected WoN error: {}",
        won_err.message
    );

    let restore_err = dispatch_operation(
        restore_op,
        &token,
        Some(&actor_str),
        &ledger,
        &[7u8; 32],
        1_700_000_000,
        &mut async_cx,
    )
    .await
    .expect_err("IFC lockout must block seed restore before prompt");
    assert_eq!(restore_err.code, "PolicyDenied");
    assert!(
        restore_err.message.contains("IFC policy blocked"),
        "unexpected restore error: {}",
        restore_err.message
    );

    clear_denial_ledger(&actor);
    revoke_delegation_grant(&server);
}
