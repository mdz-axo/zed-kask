//! Phase 2 deterministic integration suite against a real in-process
//! `cdk::mint::Mint` backed by `cdk-fake-wallet` and encrypted SQLCipher
//! `wallet.db` storage.
//!
//! Covers all Phase 2 verification gates from `wallet-cashu-lightning-design.md` §7:
//! 1. Mint (NUT-04), receive, send (declined & approved), NUT-11 P2PK send/receive
//!    (unauthorized rejection + authorized redemption), NUT-05 melt + NUT-08 change,
//!    idempotent retry refusal (T8), and unallowlisted mint refusal (T4).
//! 2. Crash recovery: mid-send interruption persisted in encrypted SQLCipher
//!    `wallet.db` → reopen fresh engine → `wallet_reconcile` recovers 100% of value.
//! 3. Deterministic seed restore (NUT-09 / NUT-13): wipe `wallet.db` completely →
//!    reopen fresh engine with same seed → `wallet_restore_from_seed` recovers 100%
//!    of unspent balance.

use std::collections::{HashMap, HashSet};
use std::str::FromStr as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use cdk::Amount;
use cdk::mint::{Mint, MintBuilder, MintInput, MintMeltLimits};
use cdk::nuts::{
    BatchCheckMintQuoteRequest, BatchMintRequest, CheckStateRequest, CheckStateResponse,
    CurrencyUnit, Id, KeySet, KeysetResponse, MeltRequest, MintInfo, MintRequest, MintResponse,
    PaymentMethod, RestoreRequest, RestoreResponse, SecretKey, SwapRequest, SwapResponse,
};
use cdk::wallet::{
    AuthWallet, LnurlPayInvoiceResponse, LnurlPayResponse, MintConnector, SendOptions,
};
use cdk_common::common::FeeReserve;
use cdk_common::nut00::KnownMethod;
use cdk_common::quote_id::QuoteId;
use cdk_common::{
    MeltQuoteCreateResponse, MeltQuoteRequest, MeltQuoteResponse, MintQuoteRequest,
    MintQuoteResponse,
};
use cdk_fake_wallet::FakeWallet;
use cdk_sql_common::SQLMintDatabase;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::config::WalletConfig;
use hkask_mcp_wallet::engine::{ConnectorFactory, WalletEngine, WalletError};
use hkask_mcp_wallet::storage::{
    LedgerRow, SqlcipherConfig, SqlcipherConnectionManager, WalletLedger,
};
use hkask_wallet_core::WalletNetwork;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

const TEST_MINT_URL: &str = "http://127.0.0.1:3338";

/// In-process `MintConnector` delegating directly to a real `cdk::mint::Mint`
/// backed by `cdk-fake-wallet`. Exercises 100% of Cashu NUT-00..13/19 crypto
/// without binding any TCP port.
#[derive(Debug)]
struct DirectMintConnector {
    mint: Arc<Mint>,
}

#[async_trait]
impl MintConnector for DirectMintConnector {
    async fn fetch_lnurl_pay_request(&self, _url: &str) -> Result<LnurlPayResponse, cdk::Error> {
        Err(cdk::Error::Custom(
            "LNURL not used in direct mint test".into(),
        ))
    }

    async fn fetch_lnurl_invoice(&self, _url: &str) -> Result<LnurlPayInvoiceResponse, cdk::Error> {
        Err(cdk::Error::Custom(
            "LNURL not used in direct mint test".into(),
        ))
    }

    async fn get_mint_keys(&self) -> Result<Vec<KeySet>, cdk::Error> {
        Ok(self.mint.pubkeys().keysets)
    }

    async fn get_mint_keyset(&self, keyset_id: Id) -> Result<KeySet, cdk::Error> {
        self.mint
            .keyset_pubkeys(&keyset_id)
            .map(|r| r.keysets.into_iter().next())?
            .ok_or(cdk::Error::UnknownKeySet)
    }

    async fn get_mint_keysets(&self) -> Result<KeysetResponse, cdk::Error> {
        Ok(self.mint.keysets())
    }

    async fn post_mint_quote(
        &self,
        request: MintQuoteRequest,
    ) -> Result<MintQuoteResponse<String>, cdk::Error> {
        let resp = self.mint.get_mint_quote(request).await?;
        Ok(resp.into())
    }

    async fn post_mint(
        &self,
        _method: &PaymentMethod,
        request: MintRequest<String>,
    ) -> Result<MintResponse, cdk::Error> {
        let quote_id = QuoteId::from_str(&request.quote)
            .map_err(|e| cdk::Error::Custom(format!("bad quote id: {e}")))?;
        let typed_req = MintRequest {
            quote: quote_id,
            outputs: request.outputs,
            signature: request.signature,
        };
        self.mint
            .process_mint_request(MintInput::Single(typed_req))
            .await
    }

    async fn post_batch_check_mint_quote_status(
        &self,
        _method: &PaymentMethod,
        request: BatchCheckMintQuoteRequest<String>,
    ) -> Result<Vec<MintQuoteResponse<String>>, cdk::Error> {
        let mut out = Vec::new();
        for q in request.quotes {
            let quote_id = QuoteId::from_str(&q)
                .map_err(|e| cdk::Error::Custom(format!("bad quote id: {e}")))?;
            let resp = self.mint.check_mint_quote(&quote_id).await?;
            out.push(resp.into());
        }
        Ok(out)
    }

    async fn post_batch_mint(
        &self,
        _method: &PaymentMethod,
        _request: BatchMintRequest<String>,
    ) -> Result<MintResponse, cdk::Error> {
        Err(cdk::Error::Custom("batch mint unused in test".into()))
    }

    async fn post_melt_quote(
        &self,
        request: MeltQuoteRequest,
    ) -> Result<MeltQuoteCreateResponse<String>, cdk::Error> {
        let resp = self.mint.get_melt_quote(request).await?;
        Ok(resp.into())
    }

    async fn get_mint_quote_status(
        &self,
        _method: PaymentMethod,
        quote_id: &str,
    ) -> Result<MintQuoteResponse<String>, cdk::Error> {
        let qid = QuoteId::from_str(quote_id)
            .map_err(|e| cdk::Error::Custom(format!("bad quote id: {e}")))?;
        let resp = self.mint.check_mint_quote(&qid).await?;
        Ok(resp.into())
    }

    async fn get_melt_quote_status(
        &self,
        _method: PaymentMethod,
        quote_id: &str,
    ) -> Result<MeltQuoteResponse<String>, cdk::Error> {
        let qid = QuoteId::from_str(quote_id)
            .map_err(|e| cdk::Error::Custom(format!("bad quote id: {e}")))?;
        let resp = self.mint.check_melt_quote(&qid).await?;
        Ok(resp.into())
    }

    async fn post_melt(
        &self,
        _method: &PaymentMethod,
        request: MeltRequest<String>,
    ) -> Result<MeltQuoteResponse<String>, cdk::Error> {
        let qid = QuoteId::from_str(request.quote())
            .map_err(|e| cdk::Error::Custom(format!("bad quote id: {e}")))?;
        let typed = MeltRequest::new(qid, request.inputs().clone(), request.outputs().clone());
        let pending = self.mint.melt(&typed).await?;
        let resp = pending.await?;
        Ok(resp.into())
    }

    async fn post_swap(&self, request: SwapRequest) -> Result<SwapResponse, cdk::Error> {
        self.mint.process_swap_request(request).await
    }

    async fn get_mint_info(&self) -> Result<MintInfo, cdk::Error> {
        self.mint.mint_info().await
    }

    async fn post_check_state(
        &self,
        request: CheckStateRequest,
    ) -> Result<CheckStateResponse, cdk::Error> {
        self.mint.check_state(&request).await
    }

    async fn post_restore(&self, request: RestoreRequest) -> Result<RestoreResponse, cdk::Error> {
        self.mint.restore(request).await
    }

    async fn get_auth_wallet(&self) -> Option<AuthWallet> {
        None
    }

    async fn set_auth_wallet(&self, _wallet: Option<AuthWallet>) {}
}

struct DirectConnectorFactory {
    mint: Arc<Mint>,
}

#[async_trait]
impl ConnectorFactory for DirectConnectorFactory {
    fn build(&self, _mint_url: &str) -> Result<Arc<dyn MintConnector + Send + Sync>, WalletError> {
        Ok(Arc::new(DirectMintConnector {
            mint: Arc::clone(&self.mint),
        }))
    }
}

/// System-boundary test approval port recording every spend request.
struct TestApprovalPort {
    approve: AtomicBool,
    tamper_amount: AtomicBool,
    seen: Mutex<Vec<WalletSpendRequestWire>>,
}

impl TestApprovalPort {
    fn new(approve: bool) -> Self {
        Self {
            approve: AtomicBool::new(approve),
            tamper_amount: AtomicBool::new(false),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn set_approve(&self, approve: bool) {
        self.approve.store(approve, Ordering::SeqCst);
    }

    fn set_tamper_amount(&self, tamper: bool) {
        self.tamper_amount.store(tamper, Ordering::SeqCst);
    }
}

#[async_trait]
impl ApprovalPort for TestApprovalPort {
    async fn request_db_unlock(
        &self,
    ) -> Result<(Zeroizing<String>, Zeroizing<[u8; 64]>), ApprovalError> {
        Ok((Zeroizing::new("a".repeat(64)), Zeroizing::new([1u8; 64])))
    }

    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        self.seen.lock().await.push(request.clone());
        if !self.approve.load(Ordering::SeqCst) {
            return Err(ApprovalError::Declined(
                "operator declined in test".to_string(),
            ));
        }
        Ok(WalletSpendApprovalWire {
            approval_id: format!("appr-{}", uuid::Uuid::new_v4()),
            intent_id: request.intent_id,
            amount_sats: if self.tamper_amount.load(Ordering::SeqCst) {
                request.amount_sats.saturating_add(1)
            } else {
                request.amount_sats
            },
            max_fee_sats: request.max_fee_sats,
            destination_hash: request.destination_hash,
            network: request.network,
            rail: request.rail,
            expires_at: request.created_at + 120,
            mac_hex: "00".repeat(32),
            remaining_daily_cap_sats: 40_000,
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
        Err(ApprovalError::NotConfigured(
            "NWC unused in Cashu test".into(),
        ))
    }
}

struct BlockingApprovalPort {
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

impl BlockingApprovalPort {
    fn new() -> Self {
        Self {
            entered: Arc::new(tokio::sync::Notify::new()),
            release: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

#[async_trait]
impl ApprovalPort for BlockingApprovalPort {
    async fn request_db_unlock(
        &self,
    ) -> Result<(Zeroizing<String>, Zeroizing<[u8; 64]>), ApprovalError> {
        Ok((Zeroizing::new("a".repeat(64)), Zeroizing::new([1u8; 64])))
    }

    async fn request_spend_approval(
        &self,
        _request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        self.entered.notify_one();
        self.release.notified().await;
        Err(ApprovalError::Declined(
            "released by the concurrency test".to_string(),
        ))
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::NotConfigured(
            "NWC unused in Cashu test".into(),
        ))
    }
}

async fn start_fake_mint() -> Arc<Mint> {
    let mint_db = Arc::new(
        SQLMintDatabase::<SqlcipherConnectionManager>::new(SqlcipherConfig::in_memory())
            .await
            .expect("mint sqlite db"),
    );
    let fake_wallet = Arc::new(FakeWallet::new(
        FeeReserve {
            min_fee_reserve: Amount::from(2),
            percent_fee_reserve: 0.01,
        },
        HashMap::new(),
        HashSet::new(),
        0,
        CurrencyUnit::Sat,
    ));

    let mut builder = MintBuilder::new(mint_db.clone());
    builder
        .add_payment_processor(
            CurrencyUnit::Sat,
            PaymentMethod::Known(KnownMethod::Bolt11),
            MintMeltLimits::new(1, 100_000),
            fake_wallet,
        )
        .await
        .expect("add fake wallet processor");
    builder = builder.with_name("test-fake-mint".to_string());

    let mint_seed = [42u8; 32];
    let mint = builder
        .build_with_seed(mint_db, &mint_seed)
        .await
        .expect("build mint");
    mint.start().await.expect("start mint");
    Arc::new(mint)
}

fn test_config(db_path: std::path::PathBuf) -> WalletConfig {
    WalletConfig {
        network: WalletNetwork::Regtest,
        mainnet_enabled: false,
        per_tx_cap_sats: 10_000,
        daily_cap_sats: 50_000,
        max_fee_sats: 100,
        allowed_mints: vec![TEST_MINT_URL.to_string()],
        default_mint: TEST_MINT_URL.to_string(),
        nwc_label: String::new(),
        db_path,
    }
}

async fn wait_for_fake_mint_paid(engine: &WalletEngine, quote_id: &str) {
    let wallet = engine.wallet_for_mint(None).await.expect("wallet");
    for _ in 0..40 {
        let q = wallet
            .check_mint_quote_status(quote_id)
            .await
            .expect("check_mint_quote_status");
        if q.state == cdk::nuts::MintQuoteState::Paid {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("fake wallet did not mark mint quote {quote_id} as Paid within 1s");
}

#[tokio::test]
async fn mint_send_receive_p2pk_melt_and_idempotent_retry() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });

    let sender_dir = tempfile::tempdir().expect("sender tempdir");
    let sender_approval = Arc::new(TestApprovalPort::new(false));
    let sender = WalletEngine::open_encrypted(
        test_config(sender_dir.path().join("sender.db")),
        Zeroizing::new("1".repeat(64)),
        Zeroizing::new([1u8; 64]),
        sender_approval.clone(),
        Arc::clone(&factory),
    )
    .await
    .expect("open sender");

    // 1. Mint 1,000 sats via NUT-04
    let inv = sender
        .create_invoice("cashu", 1_000, None, Some("initial funding".into()))
        .await
        .expect("create_invoice");
    assert_eq!(inv.amount_sats, 1_000);
    wait_for_fake_mint_paid(&sender, &inv.quote_id).await;
    let minted = sender
        .mint_paid_quote(None, &inv.quote_id)
        .await
        .expect("mint_paid_quote");
    assert_eq!(minted, 1_000);
    assert_eq!(
        sender.balance().await.expect("bal").total_confirmed_sats,
        1_000
    );

    // 2. Declined approval on send_ecash moves 0 sats and releases reserved proofs
    let err = sender
        .send_ecash("send-declined-1", 200, None, None, None)
        .await
        .expect_err("declined must fail");
    assert!(matches!(
        err,
        WalletError::Approval(ApprovalError::Declined(_))
    ));
    let bal_after_decline = sender.balance().await.expect("bal");
    assert_eq!(bal_after_decline.total_confirmed_sats, 1_000);
    assert_eq!(bal_after_decline.total_reserved_sats, 0);

    // 2b. An approval for a different amount must cancel the prepared send
    // and leave a terminal ledger row, not a reserved `awaiting_approval` saga.
    sender_approval.set_approve(true);
    sender_approval.set_tamper_amount(true);
    let mismatch = sender
        .send_ecash("send-mismatch-1", 200, None, None, None)
        .await
        .expect_err("mismatched approval must fail");
    assert!(
        matches!(
            mismatch,
            WalletError::Approval(ApprovalError::InvalidResponse(_))
        ),
        "{mismatch:?}"
    );
    sender_approval.set_tamper_amount(false);
    let after_mismatch = sender.balance().await.expect("bal");
    assert_eq!(after_mismatch.total_confirmed_sats, 1_000);
    assert_eq!(after_mismatch.total_reserved_sats, 0);
    let rows = sender
        .transactions(Some("cashu"), None, None, Some(50), Some(0))
        .expect("transactions");
    let mismatch_row = rows
        .iter()
        .find(|row| row.idempotency_key == "send-mismatch-1")
        .expect("mismatch ledger row");
    assert_eq!(mismatch_row.status, "compensated", "{mismatch_row:?}");

    // 3. Approved bearer send + decode + receive by recipient
    let sent = sender
        .send_ecash("send-ok-1", 200, None, None, Some("coffee".into()))
        .await
        .expect("approved send");
    assert_eq!(sent.amount_sats, 200);
    assert!(!sent.p2pk_locked);

    let decoded = sender.decode_payment(&sent.token).expect("decode token");
    assert_eq!(decoded.kind, "cashu_token");
    assert_eq!(decoded.amount_sats, Some(200));
    assert_eq!(decoded.p2pk_locked, Some(false));

    let recv_key = SecretKey::generate();
    let recv_pubkey_hex = recv_key.public_key().to_hex();
    let recv_dir = tempfile::tempdir().expect("recv tempdir");
    let receiver = WalletEngine::open_encrypted(
        test_config(recv_dir.path().join("recv.db")),
        Zeroizing::new("2".repeat(64)),
        Zeroizing::new([2u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open receiver")
    .with_p2pk_key(recv_key);

    let received = receiver
        .receive_ecash(&sent.token)
        .await
        .expect("receive bearer ecash");
    assert_eq!(received.amount_sats, 200);
    assert_eq!(
        receiver
            .balance()
            .await
            .expect("recv bal")
            .total_confirmed_sats,
        200
    );

    // 4. NUT-11 P2PK send: unauthorized wallet fails, authorized recipient redeems
    let p2pk_sent = sender
        .send_ecash("send-p2pk-1", 150, None, Some(&recv_pubkey_hex), None)
        .await
        .expect("p2pk send");
    assert!(p2pk_sent.p2pk_locked);
    let decoded_p2pk = sender
        .decode_payment(&p2pk_sent.token)
        .expect("decode p2pk");
    assert_eq!(decoded_p2pk.p2pk_locked, Some(true));

    let intruder_dir = tempfile::tempdir().expect("intruder tempdir");
    let intruder = WalletEngine::open_encrypted(
        test_config(intruder_dir.path().join("intruder.db")),
        Zeroizing::new("3".repeat(64)),
        Zeroizing::new([3u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open intruder");
    assert!(
        intruder.receive_ecash(&p2pk_sent.token).await.is_err(),
        "unauthorized wallet without P2PK secret key must not redeem locked proofs"
    );

    let p2pk_received = receiver
        .receive_ecash(&p2pk_sent.token)
        .await
        .expect("authorized recipient redeems P2PK token");
    assert_eq!(p2pk_received.amount_sats, 150);
    assert_eq!(
        receiver
            .balance()
            .await
            .expect("recv bal")
            .total_confirmed_sats,
        350
    );

    // 5a. Threat T6: paying a mainnet (`lnbc`) BOLT11 on a `regtest` wallet fails closed
    let external_invoice =
        cdk_fake_wallet::create_fake_invoice(100_000, "external merchant".to_string()).to_string();
    let net_mismatch = sender
        .pay_invoice("melt-wrong-net", &external_invoice, "cashu", None)
        .await
        .expect_err("mainnet bolt11 on regtest wallet must fail closed (T6)");
    assert!(matches!(net_mismatch, WalletError::PolicyDenied(_)));

    // 5b. NUT-05 melt + NUT-08 change + T8 idempotent retry refusal on matching Mainnet wallet
    // (`cdk-fake-wallet` generates `lnbc` / mainnet-currency BOLT11 invoices).
    let melt_dir = tempfile::tempdir().expect("melt tempdir");
    let mut melt_cfg = test_config(melt_dir.path().join("melt.db"));
    melt_cfg.network = WalletNetwork::Mainnet;
    melt_cfg.mainnet_enabled = true;
    melt_cfg.allowed_mints = vec!["https://mint.example.com".to_string()];
    melt_cfg.default_mint = "https://mint.example.com".to_string();
    let melter = WalletEngine::open_encrypted(
        melt_cfg,
        Zeroizing::new("5".repeat(64)),
        Zeroizing::new([5u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open melter");
    let melt_funding = melter
        .create_invoice("cashu", 500, None, Some("melt funding".into()))
        .await
        .expect("melt funding invoice");
    wait_for_fake_mint_paid(&melter, &melt_funding.quote_id).await;
    melter
        .mint_paid_quote(None, &melt_funding.quote_id)
        .await
        .expect("mint melt funding");

    let paid = melter
        .pay_invoice("melt-1", &external_invoice, "cashu", None)
        .await
        .expect("melt bolt11");
    assert_eq!(paid.amount_sats, 100);
    assert_eq!(paid.status, "settled");
    assert!(
        paid.preimage.is_some(),
        "settled melt must record Lightning preimage"
    );
    // Remaining balance reflects 500 - 100 - fee_paid (NUT-08 change returned)
    let after_melt = melter.balance().await.expect("bal after melt");
    assert_eq!(
        after_melt.total_confirmed_sats,
        500 - 100 - paid.fee_paid_sats
    );

    // Duplicate idempotency_key is refused without double-spend (T8)
    let dup = melter
        .pay_invoice("melt-1", &external_invoice, "cashu", None)
        .await
        .expect_err("duplicate idempotency_key must fail");
    assert!(matches!(dup, WalletError::Duplicate(_)));

    // Duplicate payment_hash with a DIFFERENT idempotency_key is also refused (T8)
    let dup_hash = melter
        .pay_invoice("melt-2-same-invoice", &external_invoice, "cashu", None)
        .await
        .expect_err("duplicate payment_hash must fail");
    assert!(matches!(dup_hash, WalletError::Duplicate(_)));

    // 6. Unallowlisted mint is refused (T4)
    let strict_dir = tempfile::tempdir().expect("strict tempdir");
    let mut strict_cfg = test_config(strict_dir.path().join("strict.db"));
    strict_cfg.allowed_mints = vec!["https://other-mint.example.com".to_string()];
    strict_cfg.default_mint = "https://other-mint.example.com".to_string();
    let strict_wallet = WalletEngine::open_encrypted(
        strict_cfg,
        Zeroizing::new("4".repeat(64)),
        Zeroizing::new([4u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open strict wallet");
    let untrusted = strict_wallet
        .receive_ecash(&sent.token)
        .await
        .expect_err("unallowlisted mint token must fail");
    assert!(matches!(untrusted, WalletError::PolicyDenied(_)));
}

#[tokio::test]
async fn crash_recovery_mid_send_recovers_100_percent_after_restart_and_reconcile() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });
    let dir = tempfile::tempdir().expect("crash tempdir");
    let db_path = dir.path().join("wallet.db");
    let pass = Zeroizing::new("c".repeat(64));
    let seed = Zeroizing::new([7u8; 64]);

    // Session 1: mint 500 sats, prepare a send (reserving proofs + persisting saga),
    // then simulate SIGKILL by dropping without confirm() or cancel().
    {
        let engine = WalletEngine::open_encrypted(
            test_config(db_path.clone()),
            pass.clone(),
            seed.clone(),
            Arc::new(TestApprovalPort::new(true)),
            Arc::clone(&factory),
        )
        .await
        .expect("open session 1");

        let inv = engine
            .create_invoice("cashu", 500, None, None)
            .await
            .expect("create invoice");
        wait_for_fake_mint_paid(&engine, &inv.quote_id).await;
        engine
            .mint_paid_quote(None, &inv.quote_id)
            .await
            .expect("mint 500");

        let wallet = engine.wallet_for_mint(None).await.expect("wallet");
        let prepared = wallet
            .prepare_send(Amount::from(200), SendOptions::default())
            .await
            .expect("prepare_send");
        // Verify proofs are reserved before simulated crash
        assert!(
            engine.balance().await.expect("bal").total_reserved_sats > 0,
            "proofs should be reserved mid-saga"
        );
        // Simulate process death: drop prepared + engine without confirm/cancel
        drop(prepared);
    }

    // Session 2: reopen from the same encrypted SQLCipher DB and reconcile
    let recovered_engine = WalletEngine::open_encrypted(
        test_config(db_path),
        pass,
        seed,
        Arc::new(TestApprovalPort::new(true)),
        factory,
    )
    .await
    .expect("reopen session 2");

    let report = recovered_engine.reconcile().await.expect("reconcile");
    assert_eq!(report.mints.len(), 1);
    let bal = recovered_engine.balance().await.expect("recovered balance");
    assert_eq!(
        bal.total_confirmed_sats, 500,
        "100% of value must be recovered after mid-send crash + reconcile"
    );
    assert_eq!(bal.total_reserved_sats, 0);
}

#[tokio::test]
async fn wipe_db_and_restore_from_seed_recovers_100_percent_balance() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });
    let dir = tempfile::tempdir().expect("restore tempdir");
    let db_path = dir.path().join("wallet.db");
    let pass = Zeroizing::new("d".repeat(64));
    let seed = Zeroizing::new([9u8; 64]);

    // 1. Mint 750 sats into encrypted DB using deterministic NUT-13 seed
    {
        let engine = WalletEngine::open_encrypted(
            test_config(db_path.clone()),
            pass.clone(),
            seed.clone(),
            Arc::new(TestApprovalPort::new(true)),
            Arc::clone(&factory),
        )
        .await
        .expect("open original wallet");

        let inv = engine
            .create_invoice("cashu", 750, None, None)
            .await
            .expect("create invoice");
        wait_for_fake_mint_paid(&engine, &inv.quote_id).await;
        engine
            .mint_paid_quote(None, &inv.quote_id)
            .await
            .expect("mint 750");
        assert_eq!(
            engine.balance().await.expect("bal").total_confirmed_sats,
            750
        );
    }

    // 2. Wipe wallet.db completely (including WAL/SHM sidecars)
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(db_path.with_extension("db-wal"));
    let _ = std::fs::remove_file(db_path.with_extension("db-shm"));

    // 3. Reopen fresh empty wallet with the SAME deterministic seed & run NUT-09 restore
    let restored_engine = WalletEngine::open_encrypted(
        test_config(db_path),
        pass,
        seed,
        Arc::new(TestApprovalPort::new(true)),
        factory,
    )
    .await
    .expect("open fresh wallet for restore");

    assert_eq!(
        restored_engine
            .balance()
            .await
            .expect("empty bal")
            .total_confirmed_sats,
        0
    );

    let report = restored_engine
        .restore_from_seed(None)
        .await
        .expect("NUT-09/13 restore");
    assert_eq!(report.total_restored_unspent_sats, 750);
    assert_eq!(
        restored_engine
            .balance()
            .await
            .expect("restored bal")
            .total_confirmed_sats,
        750,
        "NUT-09/13 restore must recover 100% of unspent balance"
    );
}

#[tokio::test]
async fn concurrent_duplicate_idempotency_key_allows_at_most_one_spend() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });
    let dir = tempfile::tempdir().expect("race tempdir");
    let engine = Arc::new(
        WalletEngine::open_encrypted(
            test_config(dir.path().join("race.db")),
            Zeroizing::new("9".repeat(64)),
            Zeroizing::new([11u8; 64]),
            Arc::new(TestApprovalPort::new(true)),
            factory,
        )
        .await
        .expect("open race engine"),
    );

    let inv = engine
        .create_invoice("cashu", 1_000, None, None)
        .await
        .expect("create invoice");
    wait_for_fake_mint_paid(&engine, &inv.quote_id).await;
    engine
        .mint_paid_quote(None, &inv.quote_id)
        .await
        .expect("mint 1000");

    // Fire 6 concurrent sends with the SAME idempotency_key
    let (r1, r2, r3, r4, r5, r6) = tokio::join!(
        engine.send_ecash("race-idem-1", 100, None, None, None),
        engine.send_ecash("race-idem-1", 100, None, None, None),
        engine.send_ecash("race-idem-1", 100, None, None, None),
        engine.send_ecash("race-idem-1", 100, None, None, None),
        engine.send_ecash("race-idem-1", 100, None, None, None),
        engine.send_ecash("race-idem-1", 100, None, None, None),
    );
    let results = [r1, r2, r3, r4, r5, r6];
    let ok_count = results.iter().filter(|r| r.is_ok()).count();
    let err_count = results.iter().filter(|r| r.is_err()).count();
    assert_eq!(
        ok_count, 1,
        "at most one concurrent spend with identical idempotency_key may succeed"
    );
    assert_eq!(err_count, 5);

    let bal = engine.balance().await.expect("final bal");
    assert_eq!(
        bal.total_confirmed_sats, 900,
        "balance must reflect exactly one 100-sat spend with zero double-spend"
    );
    assert_eq!(bal.total_reserved_sats, 0);
}

#[tokio::test]
async fn phase_b1_nip61_inbound_p2pk_nutzap_redemption_round_trip() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });

    // 1. Open sender and recipient wallets (no manual with_p2pk_key — must derive from seed!)
    let sender = WalletEngine::open_in_memory(
        test_config(std::path::PathBuf::from(":memory:")),
        Zeroizing::new([11u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open sender");

    let recipient = WalletEngine::open_in_memory(
        test_config(std::path::PathBuf::from(":memory:")),
        Zeroizing::new([22u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open recipient");

    // 2. Recipient wallet_status exposes deterministic 02-prefixed P2PK pubkey + 64-char x-only hex
    let status = recipient.status().expect("recipient status");
    let p2pk_pubkey = status
        .p2pk_pubkey
        .clone()
        .expect("unlocked wallet exposes p2pk_pubkey");
    let xonly = status
        .p2pk_xonly_pubkey
        .clone()
        .expect("unlocked wallet exposes p2pk_xonly_pubkey");
    assert_eq!(p2pk_pubkey.len(), 66);
    assert!(p2pk_pubkey.starts_with("02"));
    assert_eq!(xonly.len(), 64);
    assert_eq!(p2pk_pubkey, format!("02{xonly}"));

    // 3. Fund sender, then send a P2PK-locked ecash nutzap to recipient's 02-prefixed pubkey
    let quote = sender
        .create_invoice("cashu", 500, None, None)
        .await
        .expect("sender mint quote");
    wait_for_fake_mint_paid(&sender, &quote.quote_id).await;
    sender
        .mint_paid_quote(Some(TEST_MINT_URL), &quote.quote_id)
        .await
        .expect("mint sender sats");

    let sent = sender
        .send_ecash(
            "nutzap-b1-1",
            125,
            None,
            Some(&p2pk_pubkey),
            Some("great post".into()),
        )
        .await
        .expect("send p2pk ecash");
    assert!(sent.p2pk_locked);
    assert!(
        !sent.proofs_json.is_empty(),
        "send_ecash must emit raw proofs_json for NIP-61 kind:9321 proof tags"
    );

    // 4. Unauthorized third party cannot redeem those raw NIP-61 proofs
    let intruder = WalletEngine::open_in_memory(
        test_config(std::path::PathBuf::from(":memory:")),
        Zeroizing::new([33u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        Arc::clone(&factory),
    )
    .await
    .expect("open intruder");
    assert!(
        intruder
            .receive_nutzap_proofs(TEST_MINT_URL, &sent.proofs_json, Some("ev-9321-b1"))
            .await
            .is_err(),
        "unauthorized wallet must fail NUT-11 P2PK redemption"
    );

    // 5. Recipient redeems raw NIP-61 kind:9321 proofs using its seed-derived P2PK key
    let redeemed = recipient
        .receive_nutzap_proofs(TEST_MINT_URL, &sent.proofs_json, Some("ev-9321-b1"))
        .await
        .expect("recipient redeems NIP-61 nutzap proofs");
    assert_eq!(redeemed.amount_sats, 125);
    assert_eq!(redeemed.status, "settled");

    let bal = recipient.balance().await.expect("recipient bal");
    assert_eq!(bal.total_confirmed_sats, 125);

    let txs = recipient
        .transactions(Some("cashu"), Some("settled"), None, Some(10), Some(0))
        .expect("recipient txs");
    assert!(
        txs.iter()
            .any(|tx| tx.nostr_event_id.as_deref() == Some("ev-9321-b1") && tx.amount_sats == 125),
        "inbound nutzap redemption must be attributed to nostr_event_id in ledger"
    );
}

fn test_mint_url() -> cdk_common::mint_url::MintUrl {
    TEST_MINT_URL.parse().expect("test mint url")
}

async fn open_reconcile_fixture(
    dir: &std::path::Path,
) -> (WalletEngine, WalletLedger, Arc<cdk::wallet::Wallet>) {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory { mint });
    let db_path = dir.join("wallet.db");
    let passphrase = Zeroizing::new("7".repeat(64));
    let engine = WalletEngine::open_encrypted(
        test_config(db_path.clone()),
        passphrase.clone(),
        Zeroizing::new([7u8; 64]),
        Arc::new(TestApprovalPort::new(true)),
        factory,
    )
    .await
    .expect("open reconcile engine");
    let ledger = WalletLedger::open_encrypted(&db_path, &passphrase).expect("open ledger");
    let wallet = engine.wallet_for_mint(None).await.expect("wallet");
    (engine, ledger, wallet)
}

/// A crash after `prepare_melt` but before `confirm` leaves a `ProofsReserved`
/// saga. Recovery compensates it (no payment occurred), and the ledger row
/// must leave `reconciling` so the active payment_hash no longer blocks a
/// retry.
#[tokio::test]
async fn reconcile_compensates_reconciling_melt_row_and_releases_payment_hash() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, ledger, wallet) = open_reconcile_fixture(dir.path()).await;
    let mint_url = test_mint_url();
    let saga_id = uuid::Uuid::new_v4();
    let quote_id = format!("melt-quote-{}", uuid::Uuid::new_v4());
    let payment_hash = "cd".repeat(32);

    wallet
        .localstore
        .add_melt_quote(cdk_common::wallet::MeltQuote {
            id: quote_id.clone(),
            mint_url: Some(mint_url.clone()),
            unit: CurrencyUnit::Sat,
            amount: Amount::from(100),
            request: "lnbcrt1-test".to_string(),
            fee_reserve: Amount::from(2),
            state: cdk_common::MeltQuoteState::Unpaid,
            expiry: 9_999_999_999,
            payment_proof: None,
            estimated_blocks: None,
            fee_index: None,
            payment_method: PaymentMethod::Known(KnownMethod::Bolt11),
            used_by_operation: Some(saga_id.to_string()),
            version: 0,
        })
        .await
        .expect("add melt quote");
    wallet
        .localstore
        .add_saga(cdk_common::wallet::WalletSaga::new(
            saga_id,
            cdk_common::wallet::WalletSagaState::Melt(
                cdk_common::wallet::MeltSagaState::ProofsReserved,
            ),
            Amount::from(100),
            mint_url,
            CurrencyUnit::Sat,
            cdk_common::wallet::OperationData::Melt(cdk_common::wallet::MeltOperationData {
                quote_id: quote_id.clone(),
                amount: Amount::from(100),
                fee_reserve: Amount::from(2),
                counter_start: None,
                counter_end: None,
                change_amount: None,
                metadata: HashMap::new(),
                final_proof_ys: None,
                change_blinded_messages: None,
            }),
        ))
        .await
        .expect("add melt saga");

    let row = LedgerRow {
        id: "ledger-reconcile-comp".to_string(),
        idempotency_key: "idem-reconcile-comp".to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "regtest".to_string(),
        mint_url: Some(TEST_MINT_URL.to_string()),
        payment_hash: Some(payment_hash.clone()),
        amount_sats: 100,
        fee_sats: 2,
        status: "reconciling".to_string(),
        target_summary: "reconcile compensation".to_string(),
        nostr_event_id: None,
        approval_id: None,
        created_at: 1,
        updated_at: 1,
        saga_id: Some(saga_id.to_string()),
        quote_id: Some(quote_id.clone()),
        preimage: None,
    };
    ledger.insert(&row).expect("insert reconciling row");
    let awaiting_quote = LedgerRow {
        id: "ledger-awaiting-melt-quote".to_string(),
        idempotency_key: "idem-awaiting-melt-quote".to_string(),
        payment_hash: Some("ef".repeat(32)),
        status: "awaiting_approval".to_string(),
        saga_id: None,
        ..row.clone()
    };
    ledger
        .insert(&awaiting_quote)
        .expect("insert awaiting_approval melt row");

    engine.reconcile().await.expect("reconcile");

    let recovered = ledger
        .get_by_idempotency_key("idem-reconcile-comp")
        .expect("read row")
        .expect("row exists");
    assert_eq!(recovered.status, "compensated");
    assert_eq!(recovered.fee_sats, 0);
    assert!(recovered.preimage.is_none());

    let recovered_awaiting = ledger
        .get_by_idempotency_key("idem-awaiting-melt-quote")
        .expect("read awaiting row")
        .expect("awaiting row exists");
    assert_eq!(recovered_awaiting.status, "compensated");
    assert_eq!(recovered_awaiting.fee_sats, 0);

    // The active payment_hash partial unique index no longer includes the
    // compensated row, so a retry with a new idempotency key is admitted.
    let mut retry = row;
    retry.id = "ledger-reconcile-retry".to_string();
    retry.idempotency_key = "idem-reconcile-retry".to_string();
    retry.status = "pending".to_string();
    ledger
        .insert(&retry)
        .expect("compensation must release the active payment_hash");
}

/// A quote-bearing row can know its saga only through the quote index. When
/// recovery could not resolve that saga, reconciliation must apply the same
/// still-incomplete guard to the quote-derived saga id; otherwise a stale
/// local Unpaid quote can release a payment hash while the melt may still
/// settle.
#[tokio::test]
async fn reconcile_leaves_quote_matched_to_still_incomplete_saga_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, ledger, wallet) = open_reconcile_fixture(dir.path()).await;
    let mint_url = test_mint_url();
    let saga_id = uuid::Uuid::new_v4();
    let quote_id = format!("melt-quote-{}", uuid::Uuid::new_v4());
    let payment_hash = "ab".repeat(32);

    // The mint does not know this quote. Recovery therefore fails its status
    // check and leaves the saga in `still_incomplete`; the local quote remains
    // stale Unpaid, which the old ordering mistook for a compensatable melt.
    wallet
        .localstore
        .add_melt_quote(cdk_common::wallet::MeltQuote {
            id: quote_id.clone(),
            mint_url: Some(mint_url.clone()),
            unit: CurrencyUnit::Sat,
            amount: Amount::from(100),
            request: "lnbcrt1-test".to_string(),
            fee_reserve: Amount::from(2),
            state: cdk_common::MeltQuoteState::Unpaid,
            expiry: 9_999_999_999,
            payment_proof: None,
            estimated_blocks: None,
            fee_index: None,
            payment_method: PaymentMethod::Known(KnownMethod::Bolt11),
            used_by_operation: Some(saga_id.to_string()),
            version: 0,
        })
        .await
        .expect("add local melt quote");
    wallet
        .localstore
        .add_saga(cdk_common::wallet::WalletSaga::new(
            saga_id,
            cdk_common::wallet::WalletSagaState::Melt(
                cdk_common::wallet::MeltSagaState::MeltRequested,
            ),
            Amount::from(100),
            mint_url,
            CurrencyUnit::Sat,
            cdk_common::wallet::OperationData::Melt(cdk_common::wallet::MeltOperationData {
                quote_id: quote_id.clone(),
                amount: Amount::from(100),
                fee_reserve: Amount::from(2),
                counter_start: None,
                counter_end: None,
                change_amount: None,
                metadata: HashMap::new(),
                final_proof_ys: None,
                change_blinded_messages: None,
            }),
        ))
        .await
        .expect("add incomplete melt saga");

    let row = LedgerRow {
        id: "ledger-reconcile-quote-only".to_string(),
        idempotency_key: "idem-reconcile-quote-only".to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "regtest".to_string(),
        mint_url: Some(TEST_MINT_URL.to_string()),
        payment_hash: Some(payment_hash),
        amount_sats: 100,
        fee_sats: 2,
        status: "reconciling".to_string(),
        target_summary: "quote-only incomplete saga".to_string(),
        nostr_event_id: None,
        approval_id: None,
        created_at: 1,
        updated_at: 1,
        saga_id: None,
        quote_id: Some(quote_id),
        preimage: None,
    };
    ledger.insert(&row).expect("insert quote-only row");

    engine.reconcile().await.expect("reconcile");

    let stored = ledger
        .get_by_idempotency_key("idem-reconcile-quote-only")
        .expect("read row")
        .expect("row exists");
    assert_eq!(
        stored.status, "reconciling",
        "a quote-derived incomplete saga must keep its payment hash reserved"
    );
    assert_eq!(stored.fee_sats, 2);
    assert!(stored.preimage.is_none());
}

/// A send row carries its CDK saga id (not a melt quote). Recovery
/// compensates a ProofsReserved send, and reconcile must map that saga's
/// Failed transaction back to the ledger row instead of leaving it
/// `reconciling` forever.
#[tokio::test]
async fn reconcile_compensates_send_row_from_its_saga_transaction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, ledger, wallet) = open_reconcile_fixture(dir.path()).await;
    let mint_url = test_mint_url();
    let saga_id = uuid::Uuid::new_v4();

    wallet
        .localstore
        .add_saga(cdk_common::wallet::WalletSaga::new(
            saga_id,
            cdk_common::wallet::WalletSagaState::Send(
                cdk_common::wallet::SendSagaState::ProofsReserved,
            ),
            Amount::from(100),
            mint_url.clone(),
            CurrencyUnit::Sat,
            cdk_common::wallet::OperationData::Send(cdk_common::wallet::SendOperationData {
                amount: Amount::from(100),
                memo: None,
                counter_start: None,
                counter_end: None,
                token: None,
                proofs: None,
            }),
        ))
        .await
        .expect("add send saga");
    wallet
        .localstore
        .add_transaction(cdk_common::wallet::Transaction {
            mint_url,
            direction: cdk_common::wallet::TransactionDirection::Outgoing,
            amount: Amount::from(100),
            fee: Amount::from(1),
            unit: CurrencyUnit::Sat,
            ys: Vec::new(),
            timestamp: 1,
            memo: None,
            metadata: HashMap::new(),
            quote_id: None,
            payment_request: None,
            payment_proof: None,
            payment_method: None,
            saga_id: Some(saga_id),
            status: cdk_common::wallet::TransactionStatus::Pending,
        })
        .await
        .expect("add send transaction");

    let row = LedgerRow {
        id: "ledger-send-reconcile".to_string(),
        idempotency_key: "idem-send-reconcile".to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "regtest".to_string(),
        mint_url: Some(TEST_MINT_URL.to_string()),
        payment_hash: None,
        amount_sats: 100,
        fee_sats: 1,
        status: "reconciling".to_string(),
        target_summary: "send reconcile compensation".to_string(),
        nostr_event_id: None,
        approval_id: None,
        created_at: 1,
        updated_at: 1,
        saga_id: Some(saga_id.to_string()),
        quote_id: None,
        preimage: None,
    };
    ledger.insert(&row).expect("insert send row");
    let awaiting = LedgerRow {
        id: "ledger-send-awaiting-approval".to_string(),
        idempotency_key: "idem-send-awaiting-approval".to_string(),
        status: "awaiting_approval".to_string(),
        ..row.clone()
    };
    ledger
        .insert(&awaiting)
        .expect("insert awaiting_approval send row");

    engine.reconcile().await.expect("reconcile");

    let recovered = ledger
        .get_by_idempotency_key("idem-send-reconcile")
        .expect("read row")
        .expect("row exists");
    assert_eq!(recovered.status, "compensated");
    assert_eq!(recovered.fee_sats, 0);
    assert!(recovered.preimage.is_none());

    let recovered_awaiting = ledger
        .get_by_idempotency_key("idem-send-awaiting-approval")
        .expect("read awaiting row")
        .expect("awaiting row exists");
    assert_eq!(recovered_awaiting.status, "compensated");
    assert_eq!(recovered_awaiting.fee_sats, 0);
}

/// A `pending` row with no saga reference may be an in-flight payment
/// between its status write and `prepare_melt`. Reconcile must leave it
/// alone rather than race the payment; only `reconciling` rows (or pending
/// rows that provably reached `prepare_melt`) are resolved.
#[tokio::test]
async fn reconcile_leaves_pending_row_without_saga_refs_untouched() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, ledger, wallet) = open_reconcile_fixture(dir.path()).await;
    let mint_url = test_mint_url();
    let quote_id = format!("melt-quote-{}", uuid::Uuid::new_v4());

    wallet
        .localstore
        .add_melt_quote(cdk_common::wallet::MeltQuote {
            id: quote_id.clone(),
            mint_url: Some(mint_url),
            unit: CurrencyUnit::Sat,
            amount: Amount::from(100),
            request: "lnbcrt1-test".to_string(),
            fee_reserve: Amount::from(2),
            state: cdk_common::MeltQuoteState::Unpaid,
            expiry: 9_999_999_999,
            payment_proof: None,
            estimated_blocks: None,
            fee_index: None,
            payment_method: PaymentMethod::Known(KnownMethod::Bolt11),
            used_by_operation: None,
            version: 0,
        })
        .await
        .expect("add melt quote");

    let row = LedgerRow {
        id: "ledger-pending-no-saga".to_string(),
        idempotency_key: "idem-pending-no-saga".to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "regtest".to_string(),
        mint_url: Some(TEST_MINT_URL.to_string()),
        payment_hash: Some("ab".repeat(32)),
        amount_sats: 100,
        fee_sats: 2,
        status: "pending".to_string(),
        target_summary: "in-flight payment".to_string(),
        nostr_event_id: None,
        approval_id: None,
        created_at: 1,
        updated_at: 1,
        saga_id: None,
        quote_id: Some(quote_id),
        preimage: None,
    };
    ledger.insert(&row).expect("insert pending row");

    engine.reconcile().await.expect("reconcile");

    let untouched = ledger
        .get_by_idempotency_key("idem-pending-no-saga")
        .expect("read row")
        .expect("row exists");
    assert_eq!(untouched.status, "pending");
}

/// A crash after the mint accepted the melt but before the ledger write
/// leaves a Paid quote (and its transaction) with no saga. Reconcile must
/// settle the row with the real fee and preimage.
#[tokio::test]
async fn reconcile_settles_reconciling_melt_row_from_paid_quote() {
    let dir = tempfile::tempdir().expect("tempdir");
    let (engine, ledger, wallet) = open_reconcile_fixture(dir.path()).await;
    let mint_url = test_mint_url();
    let saga_id = uuid::Uuid::new_v4();
    let quote_id = format!("melt-quote-{}", uuid::Uuid::new_v4());
    let preimage = "11".repeat(32);

    wallet
        .localstore
        .add_melt_quote(cdk_common::wallet::MeltQuote {
            id: quote_id.clone(),
            mint_url: Some(mint_url.clone()),
            unit: CurrencyUnit::Sat,
            amount: Amount::from(100),
            request: "lnbcrt1-test".to_string(),
            fee_reserve: Amount::from(2),
            state: cdk_common::MeltQuoteState::Paid,
            expiry: 9_999_999_999,
            payment_proof: Some(preimage.clone()),
            estimated_blocks: None,
            fee_index: None,
            payment_method: PaymentMethod::Known(KnownMethod::Bolt11),
            used_by_operation: None,
            version: 0,
        })
        .await
        .expect("add paid melt quote");
    wallet
        .localstore
        .add_transaction(cdk_common::wallet::Transaction {
            mint_url,
            direction: cdk_common::wallet::TransactionDirection::Outgoing,
            amount: Amount::from(100),
            fee: Amount::from(3),
            unit: CurrencyUnit::Sat,
            ys: Vec::new(),
            timestamp: 1,
            memo: None,
            metadata: HashMap::new(),
            quote_id: Some(quote_id.clone()),
            payment_request: None,
            payment_proof: Some(preimage.clone()),
            payment_method: Some(PaymentMethod::Known(KnownMethod::Bolt11)),
            saga_id: Some(saga_id),
            status: cdk_common::wallet::TransactionStatus::Completed,
        })
        .await
        .expect("add melt transaction");

    let row = LedgerRow {
        id: "ledger-reconcile-paid".to_string(),
        idempotency_key: "idem-reconcile-paid".to_string(),
        direction: "outbound".to_string(),
        rail: "cashu".to_string(),
        network: "regtest".to_string(),
        mint_url: Some(TEST_MINT_URL.to_string()),
        payment_hash: Some("ef".repeat(32)),
        amount_sats: 100,
        fee_sats: 2,
        status: "reconciling".to_string(),
        target_summary: "reconcile settled".to_string(),
        nostr_event_id: None,
        approval_id: None,
        created_at: 1,
        updated_at: 1,
        saga_id: Some(saga_id.to_string()),
        quote_id: Some(quote_id),
        preimage: None,
    };
    ledger.insert(&row).expect("insert reconciling row");

    engine.reconcile().await.expect("reconcile");

    let settled = ledger
        .get_by_idempotency_key("idem-reconcile-paid")
        .expect("read row")
        .expect("row exists");
    assert_eq!(settled.status, "settled");
    assert_eq!(settled.fee_sats, 3);
    assert_eq!(settled.preimage.as_deref(), Some(preimage.as_str()));
}

/// `wallet_reconcile` must not compensate a send whose operator approval is
/// still in flight. The engine serializes fund operations with recovery.
#[tokio::test]
async fn reconcile_waits_for_inflight_send_approval() {
    let mint = start_fake_mint().await;
    let factory: Arc<dyn ConnectorFactory> = Arc::new(DirectConnectorFactory {
        mint: Arc::clone(&mint),
    });
    let dir = tempfile::tempdir().expect("tempdir");
    let approval = Arc::new(BlockingApprovalPort::new());
    let engine = Arc::new(
        WalletEngine::open_encrypted(
            test_config(dir.path().join("lock.db")),
            Zeroizing::new("7".repeat(64)),
            Zeroizing::new([7u8; 64]),
            approval.clone(),
            factory,
        )
        .await
        .expect("open engine"),
    );
    let inv = engine
        .create_invoice("cashu", 1_000, None, None)
        .await
        .expect("create_invoice");
    wait_for_fake_mint_paid(&engine, &inv.quote_id).await;
    engine
        .mint_paid_quote(None, &inv.quote_id)
        .await
        .expect("mint_paid_quote");

    let send_engine = engine.clone();
    let send_task = tokio::spawn(async move {
        send_engine
            .send_ecash("send-lock-1", 200, None, None, None)
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(2),
        approval.entered.notified(),
    )
    .await
    .expect("send reaches approval");

    let reconcile_engine = engine.clone();
    let mut reconcile_task = tokio::spawn(async move { reconcile_engine.reconcile().await });
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(200), &mut reconcile_task)
            .await
            .is_err(),
        "reconcile must wait while the send approval is in flight"
    );

    approval.release.notify_one();
    let send_result = tokio::time::timeout(std::time::Duration::from_secs(5), send_task)
        .await
        .expect("send completes")
        .expect("send task joins");
    assert!(matches!(
        send_result,
        Err(WalletError::Approval(ApprovalError::Declined(_)))
    ));
    tokio::time::timeout(std::time::Duration::from_secs(5), reconcile_task)
        .await
        .expect("reconcile completes after the send")
        .expect("reconcile task joins")
        .expect("reconcile succeeds");
}
