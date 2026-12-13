use super::*;

#[tokio::test]
async fn wallet_tool_call_requires_the_parent_grant() {
    let outcome = dispatch_over_ipc(None, "wallet_status".to_string(), serde_json::json!({})).await;
    match outcome {
        InferenceOutcome::Error { error } => assert_eq!(error.code, "Auth"),
        other => panic!("expected Auth refusal, got {other:?}"),
    }
}

#[test]
fn spend_tools_require_spend_authority_not_db_unlock() {
    let suffix = uuid::Uuid::new_v4();
    let read_only = crate::delegation_grants::grant_for_server(
        &format!("wallet-read-only-{suffix}"),
        &[crate::delegation_grants::WALLET_DB_UNLOCK.to_string()],
    )
    .expect("read-only grant");
    for tool in [
        "wallet_status",
        "wallet_balance",
        "wallet_transactions",
        "wallet_decode_payment",
        "wallet_reconcile",
        "wallet_create_invoice",
        "wallet_receive_ecash",
    ] {
        assert!(
            wallet_tool_authorized(Some(&read_only), tool),
            "{tool} should be readable with the DB-unlock grant"
        );
    }
    for tool in [
        "wallet_pay_invoice",
        "wallet_send_ecash",
        "wallet_restore_from_seed",
        "wallet_won_settle",
    ] {
        assert!(
            !wallet_tool_authorized(Some(&read_only), tool),
            "{tool} must not be reachable with only the DB-unlock grant"
        );
    }
    assert!(!wallet_tool_authorized(
        Some(&read_only),
        "wallet_future_tool"
    ));

    let spender = crate::delegation_grants::grant_for_server(
        &format!("wallet-spender-{suffix}"),
        &[
            crate::delegation_grants::WALLET_DB_UNLOCK.to_string(),
            crate::delegation_grants::WALLET_SPEND_APPROVE.to_string(),
        ],
    )
    .expect("spender grant");
    assert!(wallet_tool_authorized(Some(&spender), "wallet_send_ecash"));
}

#[test]
fn editor_runtime_grant_does_not_replace_child_wallet_grant() {
    let child = crate::delegation_grants::grant_for_server(
        "wallet",
        &[crate::delegation_grants::WALLET_DB_UNLOCK.to_string()],
    )
    .expect("child grant");
    let runtime = editor_runtime_grant().expect("runtime grant");
    assert!(crate::delegation_grants::grant_holds(
        Some(&child),
        crate::delegation_grants::WALLET_DB_UNLOCK
    ));
    assert!(!crate::delegation_grants::grant_holds(
        Some(&child),
        crate::delegation_grants::WALLET_SPEND_APPROVE
    ));
    assert!(crate::delegation_grants::grant_holds(
        Some(&runtime),
        crate::delegation_grants::WALLET_SPEND_APPROVE
    ));
}

#[test]
fn locked_status_uses_saved_settings_not_process_env() {
    let settings = KaskWalletSettings {
        network: crate::settings::WalletNetworkContent::Signet,
        mainnet_enabled: true,
        per_tx_cap_sats: 111,
        daily_cap_sats: 222,
        max_fee_sats: 33,
        allowed_mints: vec!["https://mint.example".to_string()],
        default_mint: "https://mint.example".to_string(),
        nwc_label: "test-nwc".to_string(),
    };
    let report = locked_status_report(&settings);
    assert_eq!(report.network, "signet");
    assert!(report.mainnet_enabled);
    assert!(!report.db_unlocked);
    assert_eq!(report.per_tx_cap_sats, 111);
    assert_eq!(report.daily_cap_sats, 222);
    assert_eq!(report.max_fee_sats, 33);
    assert_eq!(
        report.allowed_mints,
        vec!["https://mint.example".to_string()]
    );
    assert_eq!(report.default_mint, "https://mint.example");
    assert_eq!(report.nwc_label, "test-nwc");
    // The count is unknown while the DB is locked, not zero.
    assert_eq!(report.pending_reconciliation_count, None);
}

#[test]
fn pre_settlement_failure_classification_is_conservative() {
    let definite = InferenceErrorPayload {
        code: "Internal".to_string(),
        message: "[Internal] prepare_melt failed: boom".to_string(),
        status: None,
    };
    assert!(is_definite_pre_settlement_failure(&definite));

    let reconciling = InferenceErrorPayload {
        code: "Internal".to_string(),
        message: "[Internal] melt did not settle cleanly (marked reconciling — run wallet_reconcile): boom"
            .to_string(),
        status: None,
    };
    assert!(!is_definite_pre_settlement_failure(&reconciling));

    let timeout = InferenceErrorPayload {
        code: "Unavailable".to_string(),
        message: "[Unavailable] wallet engine task timed out".to_string(),
        status: None,
    };
    assert!(!is_definite_pre_settlement_failure(&timeout));

    let pending_write = InferenceErrorPayload {
        code: "internal".to_string(),
        message: "[internal] send_ecash_pending_write_failed: disk full".to_string(),
        status: None,
    };
    assert!(is_definite_pre_settlement_failure(&pending_write));

    let declined = InferenceErrorPayload {
        code: "permission_denied".to_string(),
        message: "[permission_denied] operator declined".to_string(),
        status: None,
    };
    assert!(is_definite_pre_settlement_failure(&declined));
}

#[test]
fn closed_reply_is_detected_before_dispatch() {
    let (reply, response) = oneshot::channel::<Result<Value, InferenceErrorPayload>>();
    drop(response);
    assert!(reply.is_closed());
}

#[test]
fn wallet_tool_ipc_params_carry_no_key_material_fields() {
    let params = hkask_ipc_wire::inference_ipc::InferenceParams {
        wallet_tool_name: Some("wallet_status".to_string()),
        wallet_tool_args: Some(serde_json::json!({})),
        ..Default::default()
    };
    let encoded = serde_json::to_string(&params).expect("serialize");
    assert!(!encoded.contains("passphrase"));
    assert!(!encoded.contains("wallet_nut13_seed_hex"));
    assert!(!encoded.contains("wallet_db_passphrase"));
    assert!(!encoded.contains("mnemonic"));
    assert!(encoded.contains("wallet_status"));
}
