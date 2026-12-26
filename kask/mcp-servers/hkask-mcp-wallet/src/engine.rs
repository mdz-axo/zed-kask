//! Cashu Wallet Engine backed by CDK (`cdk@=0.18.3`) + SQLCipher +
//! append-only `wallet_ledger` (D110 Phase 2).
//!
//! Security invariants enforced here:
//! - Every spend (`pay_invoice`, `send_ecash`) and recovery (`restore_from_seed`)
//!   requires explicit editor approval via [`ApprovalPort`] before moving funds.
//! - Every mint URL is checked against `config.allowed_mints` and the D110 SSRF
//!   perimeter (`validate_public_https_url`) before constructing a CDK wallet.
//! - Every spend enforces `idempotency_key` + unique active `payment_hash` in
//!   `wallet_ledger` (Threat T8).
//! - BOLT11 invoices are decoded and strictly validated (network, non-zero exact
//!   amount, expiry) via `hkask_wallet_core::bolt11` before quoting or approval.
//! - Zero secrets or raw spendable tokens appear in error messages or logs.

use std::collections::HashMap;
use std::future::Future;
use std::str::FromStr as _;
use std::sync::Arc;
use std::time::Duration;

use cdk::amount::SplitTarget;
use cdk::mint_url::MintUrl;
use cdk::nuts::{
    BatchCheckMintQuoteRequest, BatchMintRequest, CheckStateRequest, CheckStateResponse,
    CurrencyUnit, Id, KeySet, KeysetResponse, MeltRequest, MintInfo, MintRequest, MintResponse,
    PaymentMethod, Proof, PublicKey, RestoreRequest, RestoreResponse, SecretKey,
    SpendingConditions, SwapRequest, SwapResponse, Token,
};
use cdk::wallet::{
    AuthMintConnector, AuthWallet, LnurlPayInvoiceResponse, LnurlPayResponse, MintConnector,
    ReceiveOptions, SendMemo, SendOptions, Wallet, WalletBuilder,
};
use cdk::{Amount, Error as CdkError, OidcClient};
use cdk_common::database::WalletDatabase;
use cdk_common::melt::{MeltQuoteCreateResponse, MeltQuoteRequest, MeltQuoteResponse};
use cdk_common::nut00::KnownMethod;
use cdk_common::nuts::nut22::AuthToken;
use cdk_common::ws_client::{WsError, WsReceiver, WsSender};
use cdk_common::{MintQuoteRequest, MintQuoteResponse};
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_wallet_core::{
    PaymentRail, Satoshis, WalletNetwork, decode_bolt11, sha256_hex, validate_bolt11_for_payment,
    verify_approval_receipt, verify_preimage_matches_payment_hash,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::{Mutex, RwLock};
use zeroize::Zeroizing;

use crate::approval::{ApprovalError, ApprovalPort};
use crate::config::WalletConfig;
use crate::storage::{LedgerError, LedgerRow, SqlcipherConfig, WalletLedger, WalletSqlcipherDb};

mod recovery;

/// Factory for `MintConnector`s so production uses SSRF-validated HTTP while
/// tests inject an in-process `cdk::mint::Mint` backed by `cdk-fake-wallet`.
#[async_trait::async_trait]
pub trait ConnectorFactory: Send + Sync {
    /// Pre-connect DNS-rebinding check for live HTTP mints (default no-op for
    /// offline in-process test connectors).
    async fn verify_dns(&self, _mint_url: &str) -> Result<(), WalletError> {
        Ok(())
    }

    fn build(&self, mint_url: &str) -> Result<Arc<dyn MintConnector + Send + Sync>, WalletError>;
}

const DEFAULT_MINT_REQUEST_TIMEOUT_SECS: u64 = 30;

pub(crate) fn mint_request_timeout() -> Duration {
    match std::env::var("HKASK_WALLET_MINT_TIMEOUT_SECS") {
        Ok(raw) if !raw.is_empty() => match raw.parse::<u64>() {
            Ok(0) => {
                tracing::warn!(
                    target: "hkask.wallet",
                    raw = %raw,
                    "HKASK_WALLET_MINT_TIMEOUT_SECS is 0 — using default {DEFAULT_MINT_REQUEST_TIMEOUT_SECS}s"
                );
                Duration::from_secs(DEFAULT_MINT_REQUEST_TIMEOUT_SECS)
            }
            Ok(secs) => Duration::from_secs(secs),
            Err(_) => {
                tracing::warn!(
                    target: "hkask.wallet",
                    raw = %raw,
                    "HKASK_WALLET_MINT_TIMEOUT_SECS is not a valid u64 — using default {DEFAULT_MINT_REQUEST_TIMEOUT_SECS}s"
                );
                Duration::from_secs(DEFAULT_MINT_REQUEST_TIMEOUT_SECS)
            }
        },
        _ => Duration::from_secs(DEFAULT_MINT_REQUEST_TIMEOUT_SECS),
    }
}

/// CDK's default `bitreq` transport has no request deadline unless the
/// process-wide `BITREQ_TIMEOUT` env var is set. Wrapping the public
/// `MintConnector` keeps the bound explicit, per-client, and testable: every
/// mint call gets the same wall-clock ceiling, including non-NUT-19 calls that
/// CDK does not wrap.
#[derive(Debug)]
struct TimeoutMintConnector {
    inner: Arc<dyn MintConnector + Send + Sync>,
    timeout: Duration,
}

async fn bounded_mint_call<F, T>(timeout: Duration, future: F) -> Result<T, CdkError>
where
    F: Future<Output = Result<T, CdkError>> + Send,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => Err(CdkError::Timeout),
    }
}

/// Bound a unit-returning connector call so a timeout is observable to the
/// caller instead of being swallowed by a `let _ =`.
async fn bounded_unit<F>(timeout: Duration, future: F) -> Result<(), tokio::time::error::Elapsed>
where
    F: Future<Output = ()> + Send,
{
    tokio::time::timeout(timeout, future).await
}

impl TimeoutMintConnector {
    async fn bounded<F, T>(&self, future: F) -> Result<T, CdkError>
    where
        F: Future<Output = Result<T, CdkError>> + Send,
    {
        bounded_mint_call(self.timeout, future).await
    }
}

#[async_trait::async_trait]
impl MintConnector for TimeoutMintConnector {
    fn auth_connector(
        &self,
        mint_url: MintUrl,
        cat: Option<AuthToken>,
    ) -> Arc<dyn AuthMintConnector + Send + Sync> {
        self.inner.auth_connector(mint_url, cat)
    }

    fn oidc_client(&self, openid_discovery: String, client_id: Option<String>) -> OidcClient {
        self.inner.oidc_client(openid_discovery, client_id)
    }

    async fn connect_websocket(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<(WsSender, WsReceiver), WsError> {
        self.inner.connect_websocket(url, headers).await
    }

    async fn fetch_lnurl_pay_request(&self, url: &str) -> Result<LnurlPayResponse, CdkError> {
        self.bounded(self.inner.fetch_lnurl_pay_request(url)).await
    }

    async fn fetch_lnurl_invoice(&self, url: &str) -> Result<LnurlPayInvoiceResponse, CdkError> {
        self.bounded(self.inner.fetch_lnurl_invoice(url)).await
    }

    async fn get_mint_keys(&self) -> Result<Vec<KeySet>, CdkError> {
        self.bounded(self.inner.get_mint_keys()).await
    }

    async fn get_mint_keyset(&self, keyset_id: Id) -> Result<KeySet, CdkError> {
        self.bounded(self.inner.get_mint_keyset(keyset_id)).await
    }

    async fn get_mint_keysets(&self) -> Result<KeysetResponse, CdkError> {
        self.bounded(self.inner.get_mint_keysets()).await
    }

    async fn post_mint_quote(
        &self,
        request: MintQuoteRequest,
    ) -> Result<MintQuoteResponse<String>, CdkError> {
        self.bounded(self.inner.post_mint_quote(request)).await
    }

    async fn post_mint(
        &self,
        method: &PaymentMethod,
        request: MintRequest<String>,
    ) -> Result<MintResponse, CdkError> {
        self.bounded(self.inner.post_mint(method, request)).await
    }

    async fn post_batch_check_mint_quote_status(
        &self,
        method: &PaymentMethod,
        request: BatchCheckMintQuoteRequest<String>,
    ) -> Result<Vec<MintQuoteResponse<String>>, CdkError> {
        self.bounded(
            self.inner
                .post_batch_check_mint_quote_status(method, request),
        )
        .await
    }

    async fn post_batch_mint(
        &self,
        method: &PaymentMethod,
        request: BatchMintRequest<String>,
    ) -> Result<MintResponse, CdkError> {
        self.bounded(self.inner.post_batch_mint(method, request))
            .await
    }

    async fn post_melt_quote(
        &self,
        request: MeltQuoteRequest,
    ) -> Result<MeltQuoteCreateResponse<String>, CdkError> {
        self.bounded(self.inner.post_melt_quote(request)).await
    }

    async fn get_mint_quote_status(
        &self,
        method: PaymentMethod,
        quote_id: &str,
    ) -> Result<MintQuoteResponse<String>, CdkError> {
        self.bounded(self.inner.get_mint_quote_status(method, quote_id))
            .await
    }

    async fn get_melt_quote_status(
        &self,
        method: PaymentMethod,
        quote_id: &str,
    ) -> Result<MeltQuoteResponse<String>, CdkError> {
        self.bounded(self.inner.get_melt_quote_status(method, quote_id))
            .await
    }

    async fn post_melt(
        &self,
        method: &PaymentMethod,
        request: MeltRequest<String>,
    ) -> Result<MeltQuoteResponse<String>, CdkError> {
        self.bounded(self.inner.post_melt(method, request)).await
    }

    async fn post_swap(&self, request: SwapRequest) -> Result<SwapResponse, CdkError> {
        self.bounded(self.inner.post_swap(request)).await
    }

    async fn get_mint_info(&self) -> Result<MintInfo, CdkError> {
        self.bounded(self.inner.get_mint_info()).await
    }

    async fn post_check_state(
        &self,
        request: CheckStateRequest,
    ) -> Result<CheckStateResponse, CdkError> {
        self.bounded(self.inner.post_check_state(request)).await
    }

    async fn post_restore(&self, request: RestoreRequest) -> Result<RestoreResponse, CdkError> {
        self.bounded(self.inner.post_restore(request)).await
    }

    async fn get_auth_wallet(&self) -> Option<AuthWallet> {
        tokio::time::timeout(self.timeout, self.inner.get_auth_wallet())
            .await
            .ok()
            .flatten()
    }

    async fn set_auth_wallet(&self, wallet: Option<AuthWallet>) {
        if bounded_unit(self.timeout, self.inner.set_auth_wallet(wallet))
            .await
            .is_err()
        {
            tracing::warn!(
                target: "hkask.wallet",
                timeout_secs = self.timeout.as_secs(),
                "mint auth-wallet install timed out; subsequent authenticated mint calls may fail"
            );
        }
    }
}

/// Production HTTP connector factory enforcing the D110 SSRF perimeter
/// (Threat T5). `verify_dns` fails fast before wallet construction; `build`
/// binds the same perimeter to the socket through [`crate::transport::ValidatingTransport`],
/// so the address validated at connect time is the address dialed.
pub struct HttpConnectorFactory {
    allow_loopback: bool,
}

impl HttpConnectorFactory {
    pub fn new(allow_loopback: bool) -> Self {
        Self { allow_loopback }
    }
}

#[async_trait::async_trait]
impl ConnectorFactory for HttpConnectorFactory {
    async fn verify_dns(&self, mint_url: &str) -> Result<(), WalletError> {
        let validated = hkask_wallet_core::validate_public_https_url(mint_url, self.allow_loopback)
            .map_err(|e| WalletError::PolicyDenied(format!("mint URL rejected: {e}")))?;
        let addrs = tokio::time::timeout(
            mint_request_timeout(),
            tokio::net::lookup_host((validated.host(), validated.port())),
        )
        .await
        .map_err(|_| WalletError::Cashu("mint DNS resolution timed out".to_string()))?
        .map_err(|e| WalletError::Cashu(format!("mint DNS resolution failed: {e}")))?;
        let mut count = 0usize;
        for addr in addrs {
            count += 1;
            hkask_wallet_core::validate_resolved_ip(addr.ip(), self.allow_loopback).map_err(
                |e| WalletError::PolicyDenied(format!("mint DNS resolved to blocked IP: {e}")),
            )?;
        }
        if count == 0 {
            return Err(WalletError::Cashu(
                "mint DNS resolution returned no addresses".to_string(),
            ));
        }
        Ok(())
    }

    fn build(&self, mint_url: &str) -> Result<Arc<dyn MintConnector + Send + Sync>, WalletError> {
        let validated = hkask_wallet_core::validate_public_https_url(mint_url, self.allow_loopback)
            .map_err(|e| WalletError::PolicyDenied(format!("mint URL rejected: {e}")))?;
        let parsed = validated
            .as_str()
            .parse()
            .map_err(|_| WalletError::InvalidArgument("invalid mint URL".to_string()))?;
        let transport =
            crate::transport::ValidatingTransport::new(self.allow_loopback).map_err(|error| {
                WalletError::Cashu(format!(
                    "failed to build SSRF-validating mint transport: {error}"
                ))
            })?;
        let inner = Arc::new(cdk::wallet::BaseHttpClient::with_transport(
            parsed, transport, None,
        ));
        Ok(Arc::new(TimeoutMintConnector {
            inner,
            timeout: mint_request_timeout(),
        }))
    }
}

#[derive(Debug, Error)]
pub enum WalletError {
    #[error("wallet database is locked or uninitialized: {0}")]
    Locked(String),
    #[error("invalid argument: {0}")]
    InvalidArgument(String),
    #[error("policy denied: {0}")]
    PolicyDenied(String),
    #[error("approval refused: {0}")]
    Approval(#[from] ApprovalError),
    #[error("duplicate spend request: {0}")]
    Duplicate(String),
    #[error("ledger error: {0}")]
    Ledger(#[from] LedgerError),
    #[error("cashu protocol error: {0}")]
    Cashu(String),
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Bind an editor approval to the exact spend this engine requested.
///
/// The editor is the authority, but the engine must not be
/// able to substitute a different approval (for example the zero-value
/// restore confirmation) for a real send. Every field the operator approved
/// is checked against the request the engine made. When an editor-held HMAC
/// key is configured, the receipt MAC, expiry, and one-time use are also
/// enforced.
fn ensure_approval_matches(
    approval: &WalletSpendApprovalWire,
    intent_id: &str,
    amount_sats: u64,
    max_fee_sats: u64,
    network: WalletNetwork,
    rail: &str,
    destination_hash: &str,
) -> Result<(), WalletError> {
    let mismatch = approval.intent_id != intent_id
        || approval.amount_sats != amount_sats
        || approval.max_fee_sats != max_fee_sats
        || approval.network != network.as_str()
        || approval.rail != rail
        || !approval
            .destination_hash
            .eq_ignore_ascii_case(destination_hash)
        || approval.approval_id.trim().is_empty();
    if mismatch {
        return Err(WalletError::Approval(ApprovalError::InvalidResponse(
            "editor approval does not match the requested spend".to_string(),
        )));
    }
    Ok(())
}

impl WalletEngine {
    fn verify_approval_keyed(
        &self,
        approval: &WalletSpendApprovalWire,
        intent_id: &str,
        amount_sats: u64,
        max_fee_sats: u64,
        network: WalletNetwork,
        rail: &str,
        destination_hash: &str,
    ) -> Result<(), WalletError> {
        let Some(key) = self.approval_hmac_key else {
            return Ok(());
        };
        let mut consumed = self
            .consumed_approvals
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Expire old receipt IDs so a long-running wallet does not retain
        // every approval it has ever consumed.
        let now = now_unix_secs();
        consumed.retain(|_, expires_at| *expires_at > now);
        if consumed.contains_key(&approval.approval_id) {
            return Err(WalletError::Approval(ApprovalError::InvalidResponse(
                "editor approval receipt was already used".to_string(),
            )));
        }
        let rail = match rail {
            "cashu" => PaymentRail::Cashu,
            "nwc" => PaymentRail::Nwc,
            "won-2-of-3-presigned-v1" => PaymentRail::Won,
            _ => {
                return Err(WalletError::Approval(ApprovalError::InvalidResponse(
                    "editor approval has an unknown rail".to_string(),
                )));
            }
        };
        let receipt = hkask_wallet_core::ApprovalReceipt {
            approval_id: approval.approval_id.clone(),
            intent_id: intent_id.to_string(),
            amount_sats,
            max_fee_sats,
            destination_hash: destination_hash.to_ascii_lowercase(),
            network,
            rail,
            expires_at: approval.expires_at,
            mac_hex: approval.mac_hex.clone(),
        };
        let intent = hkask_wallet_core::SpendIntent {
            intent_id: intent_id.to_string(),
            idempotency_key: String::new(),
            rail,
            network,
            amount: Satoshis::new(amount_sats),
            max_fee: Satoshis::new(max_fee_sats),
            mint_url: None,
            destination_summary: String::new(),
            destination_hash: destination_hash.to_string(),
            bolt11: None,
            created_at: 0,
        };
        verify_approval_receipt(&key, &receipt, &intent, now_unix_secs()).map_err(|error| {
            WalletError::Approval(ApprovalError::InvalidResponse(error.to_string()))
        })?;
        consumed.insert(approval.approval_id.clone(), approval.expires_at);
        Ok(())
    }
    /// Record the outcome of cancelling a prepared Cashu send.
    ///
    /// Cancellation releases the reserved proofs; if it fails, the row stays
    /// `reconciling` so `wallet_reconcile` can finish the saga instead of
    /// leaving a spendable-looking `awaiting_approval` row behind.
    fn record_cancelled_send<E: std::fmt::Display>(
        &self,
        operation: &'static str,
        intent_id: &str,
        terminal_status: &str,
        cancel_result: Result<(), E>,
    ) {
        let (status, fee_sats) = match &cancel_result {
            Ok(()) => (terminal_status, Some(0)),
            Err(error) => {
                tracing::warn!(
                    intent_id,
                    operation,
                    %error,
                    "prepared send cancellation failed; leaving row reconcilable"
                );
                ("reconciling", None)
            }
        };
        warn_ledger_err(
            operation,
            intent_id,
            self.ledger
                .update_status(intent_id, status, fee_sats, None, now_unix_secs()),
        );
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MintBalanceSummary {
    pub mint_url: String,
    pub confirmed_sats: u64,
    pub pending_sats: u64,
    pub reserved_sats: u64,
    /// Present when this mint could not be read; its zero balances are not
    /// included in the report totals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BalanceReport {
    pub network: String,
    pub total_confirmed_sats: u64,
    pub total_pending_sats: u64,
    pub total_reserved_sats: u64,
    pub mints: Vec<MintBalanceSummary>,
    pub nwc_configured: bool,
    pub nwc_balance_sats: Option<u64>,
    /// Present when NWC is configured but the balance query failed, so
    /// "not configured" and "relay unreachable" stay distinguishable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nwc_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusReport {
    pub network: String,
    pub mainnet_enabled: bool,
    pub db_unlocked: bool,
    pub per_tx_cap_sats: u64,
    pub daily_cap_sats: u64,
    pub max_fee_sats: u64,
    pub allowed_mints: Vec<String>,
    pub default_mint: String,
    pub nwc_label: String,
    /// Pending ledger rows needing reconciliation. `None` while the wallet
    /// DB is locked or unreadable: unknown is not zero.
    #[serde(default)]
    pub pending_reconciliation_count: Option<u64>,
    /// Compressed `02`-prefixed 66-char secp256k1 P2PK pubkey derived from the
    /// wallet seed for NIP-61 inbound nutzaps (`None` while locked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p2pk_pubkey: Option<String>,
    /// 64-char x-only hex P2PK pubkey for NIP-61 `kind: 10019` `pubkey` tags
    /// (`None` while locked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p2pk_xonly_pubkey: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecodedPaymentReport {
    pub kind: String,
    pub network: Option<String>,
    pub amount_sats: Option<u64>,
    pub amount_msat: Option<u64>,
    pub mint_url: Option<String>,
    pub payment_hash: Option<String>,
    pub description: Option<String>,
    pub description_hash: Option<String>,
    pub expires_at: Option<u64>,
    pub expired: Option<bool>,
    pub proof_count: Option<usize>,
    pub p2pk_locked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInvoiceReport {
    pub rail: String,
    pub mint_url: Option<String>,
    pub quote_id: String,
    pub bolt11: String,
    pub amount_sats: u64,
    pub expiry: u64,
    pub state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiveEcashReport {
    pub ledger_id: String,
    pub mint_url: String,
    pub amount_sats: u64,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendEcashReport {
    pub ledger_id: String,
    pub approval_id: String,
    pub mint_url: String,
    pub amount_sats: u64,
    pub fee_sats: u64,
    pub p2pk_locked: bool,
    pub token: String,
    /// Individual serialized Cashu proof JSON strings (for NIP-61 `kind: 9321`
    /// `["proof", ...]` tags).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proofs_json: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PayInvoiceReport {
    pub ledger_id: String,
    pub approval_id: String,
    pub rail: String,
    pub mint_url: Option<String>,
    pub payment_hash: String,
    pub amount_sats: u64,
    pub fee_paid_sats: u64,
    pub preimage: Option<String>,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileMintReport {
    pub mint_url: String,
    pub recovered_sagas: usize,
    pub pending_proofs_checked_sats: u64,
    pub minted_paid_quotes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileReport {
    pub mints: Vec<ReconcileMintReport>,
    pub nwc_reconciled_settled: usize,
    pub nwc_reconciled_failed: usize,
    pub pending_ledger_rows_remaining: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreMintReport {
    pub mint_url: String,
    pub unspent_sats: u64,
    pub spent_sats: u64,
    pub pending_sats: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RestoreReport {
    pub approval_id: String,
    pub mints: Vec<RestoreMintReport>,
    pub total_restored_unspent_sats: u64,
}

/// Core Cashu wallet runtime shared by all 10 MCP tool handlers.
pub struct WalletEngine {
    pub config: WalletConfig,
    approval: Arc<dyn ApprovalPort>,
    connector_factory: Arc<dyn ConnectorFactory>,
    localstore: Arc<dyn WalletDatabase<cdk_common::database::Error> + Send + Sync>,
    ledger: Arc<WalletLedger>,
    /// 64-byte BIP-39 derived seed for NUT-13 deterministic secrets.
    /// Zeroized on drop.
    seed: Zeroizing<[u8; 64]>,
    /// Optional P2PK receiving secret key (for NUT-11 / NIP-61 redemption).
    p2pk_signing_keys: Vec<SecretKey>,
    wallets: RwLock<HashMap<String, Arc<Wallet>>>,
    db_unlocked: bool,
    /// Editor-only HMAC key for approval receipts. `None` in tests that do
    /// not exercise the editor-hosted custody path.
    approval_hmac_key: Option<[u8; 32]>,
    /// Receipt IDs already consumed by a completed approval check, with their
    /// expiry. Expired entries are pruned on the next check.
    consumed_approvals: std::sync::Mutex<std::collections::HashMap<String, u64>>,
    /// Serializes fund-moving operations with `wallet_reconcile`. Recovery
    /// must never compensate a saga while its approval is still in flight.
    operation_lock: Arc<Mutex<()>>,
}

fn warn_ledger_err(op: &'static str, row_id: &str, res: Result<(), LedgerError>) {
    if let Err(err) = res {
        tracing::warn!(
            target: "hkask.wallet",
            op,
            row_id,
            %err,
            "wallet audit ledger write failed"
        );
    }
}

fn warn_cancel_err<E: std::fmt::Display>(op: &'static str, intent_id: &str, res: Result<(), E>) {
    if let Err(error) = res {
        tracing::warn!(
            target: "hkask.wallet",
            op,
            intent_id,
            %error,
            "prepared wallet operation cancellation failed; reconciliation may be required"
        );
    }
}

/// Derive a deterministic secp256k1 P2PK receiving `SecretKey` from the 64-byte
/// wallet seed whose compressed public key is guaranteed to carry the NIP-61
/// `02` even-Y prefix.
pub fn derive_nip61_p2pk_key(seed: &[u8; 64]) -> SecretKey {
    const PREFIX: &[u8] = b"hkask-wallet-nip61-p2pk-v1:";
    let mut preimage = Zeroizing::new(Vec::with_capacity(PREFIX.len() + seed.len() + 4));
    for counter in 0u32.. {
        preimage.clear();
        preimage.extend_from_slice(PREFIX);
        preimage.extend_from_slice(seed);
        if counter <= u32::from(u8::MAX) {
            preimage.push(counter as u8);
        } else {
            preimage.extend_from_slice(&counter.to_le_bytes());
        }
        let hex_digest = Zeroizing::new(sha256_hex(&preimage));
        if let Ok(sk) = SecretKey::from_hex(&hex_digest) {
            if sk.public_key().to_hex().starts_with("02") {
                return sk;
            }
        }
    }
    unreachable!("unbounded counter loop always finds a valid even-Y secp256k1 scalar")
}

impl WalletEngine {
    /// Open an encrypted SQLCipher-backed `WalletEngine` with an explicit seed
    /// and passphrase (used in production after IPC unlock and in encrypted tests).
    pub async fn open_encrypted(
        config: WalletConfig,
        passphrase: Zeroizing<String>,
        seed: Zeroizing<[u8; 64]>,
        approval: Arc<dyn ApprovalPort>,
        connector_factory: Arc<dyn ConnectorFactory>,
    ) -> Result<Self, WalletError> {
        let db = WalletSqlcipherDb::new(SqlcipherConfig::encrypted_file(
            config.db_path.clone(),
            passphrase.clone(),
        ))
        .await
        .map_err(|e| WalletError::Locked(format!("failed to open SQLCipher wallet DB: {e}")))?;

        let ledger = WalletLedger::open_encrypted(&config.db_path, &passphrase)?;
        Ok(Self::from_parts(
            config,
            db,
            ledger,
            seed,
            approval,
            connector_factory,
        ))
    }

    /// Construct an in-memory `WalletEngine` for deterministic tests.
    pub async fn open_in_memory(
        config: WalletConfig,
        seed: Zeroizing<[u8; 64]>,
        approval: Arc<dyn ApprovalPort>,
        connector_factory: Arc<dyn ConnectorFactory>,
    ) -> Result<Self, WalletError> {
        let db = WalletSqlcipherDb::new(SqlcipherConfig::in_memory())
            .await
            .map_err(|e| WalletError::Locked(format!("failed to open in-memory DB: {e}")))?;
        let ledger = WalletLedger::open_in_memory()?;
        Ok(Self::from_parts(
            config,
            db,
            ledger,
            seed,
            approval,
            connector_factory,
        ))
    }

    fn from_parts(
        config: WalletConfig,
        db: WalletSqlcipherDb,
        ledger: WalletLedger,
        seed: Zeroizing<[u8; 64]>,
        approval: Arc<dyn ApprovalPort>,
        connector_factory: Arc<dyn ConnectorFactory>,
    ) -> Self {
        let default_p2pk = derive_nip61_p2pk_key(&seed);
        Self {
            config,
            approval,
            connector_factory,
            localstore: Arc::new(db),
            ledger: Arc::new(ledger),
            seed,
            p2pk_signing_keys: vec![default_p2pk],
            wallets: RwLock::new(HashMap::new()),
            db_unlocked: true,
            approval_hmac_key: None,
            consumed_approvals: std::sync::Mutex::new(std::collections::HashMap::new()),
            operation_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Enable editor-held receipt verification for this engine. The key is
    /// generated in the editor process and never enters the MCP child.
    pub fn with_approval_key(mut self, key: [u8; 32]) -> Self {
        self.approval_hmac_key = Some(key);
        self
    }

    /// Test-only ledger insertion for legacy NWC rows. Production NWC payments
    /// are disabled, but reconciliation must still resolve rows written by
    /// earlier versions.
    pub(crate) fn insert_ledger_row_for_test(&self, row: &LedgerRow) -> Result<(), WalletError> {
        self.ledger.insert(row).map_err(WalletError::Ledger)
    }

    /// Register a P2PK signing key so `receive_ecash` can redeem NUT-11 locked tokens.
    pub fn with_p2pk_key(mut self, key: SecretKey) -> Self {
        self.p2pk_signing_keys.push(key);
        self
    }

    /// Get or lazily construct the CDK `Wallet` for an allowlisted mint URL.
    pub async fn wallet_for_mint(
        &self,
        requested_mint: Option<&str>,
    ) -> Result<Arc<Wallet>, WalletError> {
        let mint_url_str = self
            .config
            .resolve_allowed_mint(requested_mint)
            .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;

        if let Some(existing) = self.wallets.read().await.get(&mint_url_str) {
            return Ok(Arc::clone(existing));
        }

        self.connector_factory.verify_dns(&mint_url_str).await?;
        let connector = self.connector_factory.build(&mint_url_str)?;
        let mint_url = mint_url_str
            .parse()
            .map_err(|_| WalletError::InvalidArgument("invalid mint URL".to_string()))?;

        let wallet = WalletBuilder::new()
            .mint_url(mint_url)
            .unit(CurrencyUnit::Sat)
            .localstore(Arc::clone(&self.localstore))
            .seed(*self.seed)
            .shared_client(connector)
            .build()
            .map_err(|e| WalletError::Cashu(format!("failed to build CDK wallet: {e}")))?;

        let wallet = Arc::new(wallet);
        self.wallets
            .write()
            .await
            .insert(mint_url_str, Arc::clone(&wallet));
        Ok(wallet)
    }

    /// 1. `wallet_status`
    pub fn status(&self) -> Result<StatusReport, WalletError> {
        let pending = self.ledger.count_pending()?;
        let p2pk_pubkey = self
            .p2pk_signing_keys
            .first()
            .map(|sk| sk.public_key().to_hex().to_ascii_lowercase());
        let p2pk_xonly_pubkey = p2pk_pubkey
            .as_deref()
            .and_then(|pk| pk.strip_prefix("02").or_else(|| pk.strip_prefix("03")))
            .map(str::to_string);
        Ok(StatusReport {
            network: self.config.network.as_str().to_string(),
            mainnet_enabled: self.config.mainnet_enabled,
            db_unlocked: self.db_unlocked,
            per_tx_cap_sats: self.config.per_tx_cap_sats,
            daily_cap_sats: self.config.daily_cap_sats,
            max_fee_sats: self.config.max_fee_sats,
            allowed_mints: self.config.allowed_mints.clone(),
            default_mint: self.config.default_mint.clone(),
            nwc_label: self.config.nwc_label.clone(),
            pending_reconciliation_count: Some(pending),
            p2pk_pubkey,
            p2pk_xonly_pubkey,
        })
    }

    /// 2. `wallet_balance`
    pub async fn balance(&self) -> Result<BalanceReport, WalletError> {
        let mut mints = Vec::new();
        let mut total_confirmed = Satoshis::ZERO;
        let mut total_pending = Satoshis::ZERO;
        let mut total_reserved = Satoshis::ZERO;

        for allowed in &self.config.allowed_mints {
            let summary = match self.wallet_for_mint(Some(allowed)).await {
                Ok(wallet) => {
                    let balances = async {
                        let confirmed = u64::from(
                            wallet
                                .total_balance()
                                .await
                                .map_err(|e| WalletError::Cashu(e.to_string()))?,
                        );
                        let pending = u64::from(
                            wallet
                                .total_pending_balance()
                                .await
                                .map_err(|e| WalletError::Cashu(e.to_string()))?,
                        );
                        let reserved = u64::from(
                            wallet
                                .total_reserved_balance()
                                .await
                                .map_err(|e| WalletError::Cashu(e.to_string()))?,
                        );
                        Ok::<_, WalletError>((confirmed, pending, reserved))
                    }
                    .await;
                    match balances {
                        Ok((confirmed, pending, reserved)) => {
                            total_confirmed = total_confirmed
                                .checked_add(Satoshis::new(confirmed))
                                .map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
                            total_pending = total_pending
                                .checked_add(Satoshis::new(pending))
                                .map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
                            total_reserved = total_reserved
                                .checked_add(Satoshis::new(reserved))
                                .map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
                            MintBalanceSummary {
                                mint_url: allowed.clone(),
                                confirmed_sats: confirmed,
                                pending_sats: pending,
                                reserved_sats: reserved,
                                error: None,
                            }
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "hkask.wallet",
                                mint = %allowed,
                                %error,
                                "mint balance unavailable"
                            );
                            MintBalanceSummary {
                                mint_url: allowed.clone(),
                                confirmed_sats: 0,
                                pending_sats: 0,
                                reserved_sats: 0,
                                error: Some(error.to_string()),
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.wallet",
                        mint = %allowed,
                        %error,
                        "mint balance unavailable"
                    );
                    MintBalanceSummary {
                        mint_url: allowed.clone(),
                        confirmed_sats: 0,
                        pending_sats: 0,
                        reserved_sats: 0,
                        error: Some(error.to_string()),
                    }
                }
            };
            mints.push(summary);
        }

        let nwc_configured = !self.config.nwc_label.is_empty();
        let (nwc_balance_sats, nwc_error) = if nwc_configured {
            match self
                .approval
                .nwc_query(WalletNwcOperationWire::GetBalance)
                .await
            {
                Ok(WalletNwcResultWire::Balance { balance_sats }) => (Some(balance_sats), None),
                Ok(_) => (None, Some("unexpected NWC balance response".to_string())),
                Err(error) => (None, Some(error.to_string())),
            }
        } else {
            (None, None)
        };

        Ok(BalanceReport {
            network: self.config.network.as_str().to_string(),
            total_confirmed_sats: total_confirmed.as_u64(),
            total_pending_sats: total_pending.as_u64(),
            total_reserved_sats: total_reserved.as_u64(),
            mints,
            nwc_configured,
            nwc_balance_sats,
            nwc_error,
        })
    }

    /// 3. `wallet_transactions`
    pub fn transactions(
        &self,
        rail: Option<&str>,
        status: Option<&str>,
        since: Option<u64>,
        limit: Option<usize>,
        offset: Option<usize>,
    ) -> Result<Vec<LedgerRow>, WalletError> {
        let limit = limit.unwrap_or(50).clamp(1, 500);
        let offset = offset.unwrap_or(0);
        Ok(self.ledger.list(rail, status, since, limit, offset)?)
    }

    /// 4. `wallet_decode_payment` (pure local — contacts nothing)
    pub fn decode_payment(&self, input: &str) -> Result<DecodedPaymentReport, WalletError> {
        decode_payment_input(input)
    }

    /// 5. `wallet_reconcile` (NUT-07 proof state checks + incomplete saga recovery + paid mint quotes)
    pub async fn reconcile(&self) -> Result<ReconcileReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let mut mint_reports = Vec::new();
        let mut first_mint_error: Option<WalletError> = None;
        for allowed in &self.config.allowed_mints {
            // One unreachable mint must not skip the remaining mints or the
            // NWC pass. Collect the first error and surface it after every
            // mint has had its chance to reconcile.
            let result = async {
                let wallet = self.wallet_for_mint(Some(allowed)).await?;

                // 1. Recover incomplete send/melt/swap sagas and reconcile their
                // wallet_ledger rows (the mapping lives in `recovery`).
                let recovered_sagas =
                    recovery::reconcile_cashu_sagas(wallet.as_ref(), &self.ledger, allowed).await?;

                // 2. Check all pending proofs via NUT-07 and reclaim unspent
                let checked = wallet
                    .check_all_pending_proofs()
                    .await
                    .map_err(|e| WalletError::Cashu(format!("NUT-07 pending check failed: {e}")))?;

                // 3. Mint any paid-but-unissued NUT-04 mint quotes
                let unissued = wallet.get_unissued_mint_quotes().await.map_err(|e| {
                    WalletError::Cashu(format!("unissued quotes query failed: {e}"))
                })?;
                let mut minted_count = 0usize;
                for q in unissued {
                    if let Ok(updated) = wallet.check_mint_quote_status(&q.id).await {
                        if updated.state == cdk::nuts::MintQuoteState::Paid {
                            if wallet
                                .mint(&q.id, SplitTarget::default(), None)
                                .await
                                .is_ok()
                            {
                                minted_count += 1;
                            }
                        }
                    }
                }

                Ok::<_, WalletError>(ReconcileMintReport {
                    mint_url: allowed.clone(),
                    recovered_sagas,
                    pending_proofs_checked_sats: u64::from(checked),
                    minted_paid_quotes: minted_count,
                })
            }
            .await;
            match result {
                Ok(report) => mint_reports.push(report),
                Err(error) => {
                    tracing::warn!(
                        target: "hkask.wallet",
                        mint = %allowed,
                        %error,
                        "mint reconciliation failed; continuing with remaining mints"
                    );
                    if first_mint_error.is_none() {
                        first_mint_error = Some(error);
                    }
                }
            }
        }

        // Reconcile any pending/reconciling NWC payments via editor-side lookup_invoice
        let mut nwc_reconciled_settled = 0usize;
        let mut nwc_reconciled_failed = 0usize;
        for status_filter in ["pending", "reconciling", "awaiting_approval"] {
            let rows = self
                .ledger
                .list_all(Some("nwc"), Some(status_filter), None)?;
            for row in rows {
                let Some(payment_hash) = row.payment_hash.as_deref() else {
                    continue;
                };
                if let Ok(WalletNwcResultWire::Lookup {
                    state,
                    preimage,
                    fee_paid_sats,
                    ..
                }) = self
                    .approval
                    .nwc_query(WalletNwcOperationWire::LookupInvoice {
                        payment_hash: payment_hash.to_string(),
                    })
                    .await
                {
                    if state == "settled" {
                        if let Some(pre) = preimage.as_deref() {
                            if verify_preimage_matches_payment_hash(pre, payment_hash).is_ok() {
                                warn_ledger_err(
                                    "reconcile_nwc_settled",
                                    &row.id,
                                    self.ledger.update_status(
                                        &row.id,
                                        "settled",
                                        fee_paid_sats,
                                        None,
                                        now_unix_secs(),
                                    ),
                                );
                                nwc_reconciled_settled += 1;
                            }
                        }
                    } else if state == "failed" || state == "expired" {
                        warn_ledger_err(
                            "reconcile_nwc_failed",
                            &row.id,
                            self.ledger.update_status(
                                &row.id,
                                "failed",
                                None,
                                None,
                                now_unix_secs(),
                            ),
                        );
                        nwc_reconciled_failed += 1;
                    }
                }
            }
        }

        if let Some(error) = first_mint_error {
            return Err(error);
        }

        let pending_remaining = self.ledger.count_pending()?;
        Ok(ReconcileReport {
            mints: mint_reports,
            nwc_reconciled_settled,
            nwc_reconciled_failed,
            pending_ledger_rows_remaining: pending_remaining,
        })
    }

    /// 6. `wallet_create_invoice` (Cashu NUT-04 mint quote or NWC make_invoice).
    pub async fn create_invoice(
        &self,
        rail: &str,
        amount_sats: u64,
        mint_url: Option<&str>,
        description: Option<String>,
    ) -> Result<CreateInvoiceReport, WalletError> {
        if amount_sats == 0 {
            return Err(WalletError::InvalidArgument(
                "amount_sats must be greater than zero".to_string(),
            ));
        }
        match rail.trim().to_ascii_lowercase().as_str() {
            "cashu" => {
                let resolved_mint = self
                    .config
                    .resolve_allowed_mint(mint_url)
                    .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;
                let wallet = self.wallet_for_mint(Some(&resolved_mint)).await?;
                let quote = wallet
                    .mint_quote(
                        PaymentMethod::Known(KnownMethod::Bolt11),
                        Some(Amount::from(amount_sats)),
                        description,
                        None,
                    )
                    .await
                    .map_err(|e| WalletError::Cashu(format!("mint_quote failed: {e}")))?;
                Ok(CreateInvoiceReport {
                    rail: "cashu".to_string(),
                    mint_url: Some(resolved_mint),
                    quote_id: quote.id,
                    bolt11: quote.request,
                    amount_sats,
                    expiry: quote.expiry,
                    state: quote.state.to_string(),
                })
            }
            "nwc" => {
                let resp = self
                    .approval
                    .nwc_query(WalletNwcOperationWire::MakeInvoice {
                        amount_sats,
                        description,
                    })
                    .await?;
                match resp {
                    WalletNwcResultWire::Invoice {
                        bolt11,
                        payment_hash,
                        amount_sats,
                        expiry,
                    } => Ok(CreateInvoiceReport {
                        rail: "nwc".to_string(),
                        mint_url: None,
                        quote_id: payment_hash,
                        bolt11,
                        amount_sats,
                        expiry,
                        state: "UNPAID".to_string(),
                    }),
                    _ => Err(WalletError::Approval(ApprovalError::InvalidResponse(
                        "unexpected NWC response variant for make_invoice".to_string(),
                    ))),
                }
            }
            _ => Err(WalletError::InvalidArgument(
                "unsupported rail (expected cashu or nwc)".to_string(),
            )),
        }
    }

    /// Complete a paid NUT-04 mint quote (used by `wallet_reconcile` and tests).
    pub async fn mint_paid_quote(
        &self,
        mint_url: Option<&str>,
        quote_id: &str,
    ) -> Result<u64, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let wallet = self.wallet_for_mint(mint_url).await?;
        let _ = wallet
            .check_mint_quote_status(quote_id)
            .await
            .map_err(|e| WalletError::Cashu(format!("check_mint_quote_status failed: {e}")))?;
        let proofs = wallet
            .mint(quote_id, SplitTarget::default(), None)
            .await
            .map_err(|e| WalletError::Cashu(format!("mint failed: {e}")))?;
        let total: u64 = proofs.iter().map(|p| u64::from(p.amount)).sum();
        Ok(total)
    }

    /// 7. `wallet_receive_ecash` (allowlist check + NUT-12 DLEQ + NUT-11 P2PK swap)
    pub async fn receive_ecash(
        &self,
        encoded_token: &str,
    ) -> Result<ReceiveEcashReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let trimmed = encoded_token.trim();
        let token = Token::from_str(trimmed)
            .map_err(|_| WalletError::InvalidArgument("invalid Cashu token".to_string()))?;
        let raw_mint = token
            .mint_url()
            .map_err(|_| WalletError::InvalidArgument("token missing mint URL".to_string()))?
            .to_string();
        let resolved_mint = self
            .config
            .resolve_allowed_mint(Some(&raw_mint))
            .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;

        let wallet = self.wallet_for_mint(Some(&resolved_mint)).await?;
        let opts = ReceiveOptions {
            p2pk_signing_keys: self.p2pk_signing_keys.clone(),
            ..Default::default()
        };
        let amount = wallet
            .receive(trimmed, opts)
            .await
            .map_err(|e| WalletError::Cashu(format!("receive failed: {e}")))?;
        let amount_sats = u64::from(amount);

        let now = now_unix_secs();
        let ledger_id = uuid::Uuid::new_v4().to_string();
        let row = LedgerRow {
            id: ledger_id.clone(),
            idempotency_key: format!("recv-{}", sha256_hex(trimmed.as_bytes())),
            direction: "inbound".to_string(),
            rail: "cashu".to_string(),
            network: self.config.network.as_str().to_string(),
            mint_url: Some(resolved_mint.clone()),
            payment_hash: None,
            amount_sats,
            fee_sats: 0,
            status: "settled".to_string(),
            target_summary: format!("received ecash from {resolved_mint}"),
            nostr_event_id: None,
            approval_id: None,
            created_at: now,
            updated_at: now,
            saga_id: None,
            quote_id: None,
            preimage: None,
        };
        warn_ledger_err("receive_ecash_insert", &ledger_id, self.ledger.insert(&row));

        Ok(ReceiveEcashReport {
            ledger_id,
            mint_url: resolved_mint,
            amount_sats,
            status: "settled".to_string(),
        })
    }

    /// Redeem inbound NIP-61 `kind: 9321` P2PK-locked Cashu proofs directly
    /// from `(mint_url, proofs_json, nostr_event_id)`. Validates the mint
    /// against `allowed_mints`, verifies DLEQ (NUT-12), signs NUT-11 P2PK
    /// witnesses with the wallet's registered P2PK keys, swaps at the mint,
    /// and records the inbound settlement with `nostr_event_id`.
    pub async fn receive_nutzap_proofs(
        &self,
        mint_url: &str,
        proofs_json: &[String],
        nostr_event_id: Option<&str>,
    ) -> Result<ReceiveEcashReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        if proofs_json.is_empty() {
            return Err(WalletError::InvalidArgument(
                "proofs_json must contain at least one Cashu proof".to_string(),
            ));
        }
        let resolved_mint = self
            .config
            .resolve_allowed_mint(Some(mint_url.trim()))
            .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;

        let mut proofs = Vec::with_capacity(proofs_json.len());
        for raw in proofs_json {
            let proof: Proof = serde_json::from_str(raw).map_err(|e| {
                WalletError::InvalidArgument(format!("invalid NIP-61 Cashu proof JSON: {e}"))
            })?;
            proofs.push(proof);
        }

        let parsed_mint = resolved_mint
            .parse()
            .map_err(|_| WalletError::InvalidArgument("invalid mint URL".to_string()))?;
        let token = Token::new(parsed_mint, proofs, None, CurrencyUnit::Sat);
        let encoded = token.to_string();

        let wallet = self.wallet_for_mint(Some(&resolved_mint)).await?;
        let opts = ReceiveOptions {
            p2pk_signing_keys: self.p2pk_signing_keys.clone(),
            ..Default::default()
        };
        let amount = wallet
            .receive(&encoded, opts)
            .await
            .map_err(|e| WalletError::Cashu(format!("NIP-61 nutzap redemption failed: {e}")))?;
        let amount_sats = u64::from(amount);

        let now = now_unix_secs();
        let ledger_id = uuid::Uuid::new_v4().to_string();
        let idempotency_key = match nostr_event_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(ev_id) => format!("nutzap-{ev_id}"),
            None => format!("nutzap-{}", sha256_hex(encoded.as_bytes())),
        };
        let row = LedgerRow {
            id: ledger_id.clone(),
            idempotency_key,
            direction: "inbound".to_string(),
            rail: "cashu".to_string(),
            network: self.config.network.as_str().to_string(),
            mint_url: Some(resolved_mint.clone()),
            payment_hash: None,
            amount_sats,
            fee_sats: 0,
            status: "settled".to_string(),
            target_summary: format!("redeemed NIP-61 nutzap from {resolved_mint}"),
            nostr_event_id: nostr_event_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            approval_id: None,
            created_at: now,
            updated_at: now,
            saga_id: None,
            quote_id: None,
            preimage: None,
        };
        warn_ledger_err(
            "receive_nutzap_insert",
            &ledger_id,
            self.ledger.insert(&row),
        );

        Ok(ReceiveEcashReport {
            ledger_id,
            mint_url: resolved_mint,
            amount_sats,
            status: "settled".to_string(),
        })
    }

    /// 8. `wallet_pay_invoice` (approval-gated BOLT11 payment via Cashu NUT-05 melt or NWC)
    pub async fn pay_invoice(
        &self,
        idempotency_key: &str,
        bolt11: &str,
        rail: &str,
        mint_url: Option<&str>,
    ) -> Result<PayInvoiceReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let idem = idempotency_key.trim();
        if idem.is_empty() {
            return Err(WalletError::InvalidArgument(
                "idempotency_key is required".to_string(),
            ));
        }

        // T8: check idempotency_key before touching mints or editor approval
        if let Some(existing) = self.ledger.get_by_idempotency_key(idem)? {
            return Err(WalletError::Duplicate(format!(
                "idempotency_key '{idem}' already exists with status '{}' (use wallet_reconcile or wallet_transactions)",
                existing.status
            )));
        }

        // T6: decode and strictly validate BOLT11 before quoting or approval
        let decoded =
            decode_bolt11(bolt11).map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
        let now = now_unix_secs();
        let amount_sats =
            validate_bolt11_for_payment(&decoded, self.config.network, None, None, now)
                .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;

        let policy = self.config.to_spend_cap_policy();
        if policy.network.is_mainnet() && !policy.mainnet_enabled {
            return Err(WalletError::PolicyDenied(
                "mainnet spending is disabled (kask.wallet.mainnet_enabled is false)".to_string(),
            ));
        }
        if amount_sats > policy.per_tx_cap_sats {
            return Err(WalletError::PolicyDenied(format!(
                "spend amount ({amount_sats}) exceeds per-transaction cap ({})",
                policy.per_tx_cap_sats
            )));
        }

        match rail.trim().to_ascii_lowercase().as_str() {
            "cashu" => {
                let resolved_mint = self
                    .config
                    .resolve_allowed_mint(mint_url)
                    .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;
                let wallet = self.wallet_for_mint(Some(&resolved_mint)).await?;

                // Quote melt fee from mint (NUT-05)
                let quote = wallet
                    .melt_quote(
                        PaymentMethod::Known(KnownMethod::Bolt11),
                        bolt11.trim(),
                        None,
                        None,
                    )
                    .await
                    .map_err(|e| WalletError::Cashu(format!("melt_quote failed: {e}")))?;
                let max_fee_sats = u64::from(quote.fee_reserve);
                if Satoshis::new(max_fee_sats) > policy.max_fee_sats {
                    return Err(WalletError::PolicyDenied(format!(
                        "melt quote fee reserve ({max_fee_sats} sats) exceeds configured max_fee_sats ({})",
                        policy.max_fee_sats
                    )));
                }

                // Draft ledger row (enforces unique active outbound payment_hash — T8)
                let intent_id = uuid::Uuid::new_v4().to_string();
                let ledger_row = LedgerRow {
                    id: intent_id.clone(),
                    idempotency_key: idem.to_string(),
                    direction: "outbound".to_string(),
                    rail: "cashu".to_string(),
                    network: self.config.network.as_str().to_string(),
                    mint_url: Some(resolved_mint.clone()),
                    payment_hash: Some(decoded.payment_hash.clone()),
                    amount_sats: amount_sats.as_u64(),
                    fee_sats: max_fee_sats,
                    status: "awaiting_approval".to_string(),
                    target_summary: decoded
                        .description
                        .clone()
                        .unwrap_or_else(|| format!("BOLT11 {}", &decoded.payment_hash[..16])),
                    nostr_event_id: None,
                    approval_id: None,
                    created_at: now,
                    updated_at: now,
                    saga_id: None,
                    quote_id: Some(quote.id.clone()),
                    preimage: None,
                };
                self.ledger.insert(&ledger_row).map_err(|e| match e {
                    LedgerError::Duplicate(k) => WalletError::Duplicate(format!(
                        "duplicate payment_hash or idempotency_key ({k}); inspect wallet_transactions or run wallet_reconcile"
                    )),
                    other => WalletError::Ledger(other),
                })?;

                // Mandatory native editor approval (T1)
                let approval_req = WalletSpendRequestWire {
                    intent_id: intent_id.clone(),
                    idempotency_key: idem.to_string(),
                    rail: "cashu".to_string(),
                    network: self.config.network.as_str().to_string(),
                    amount_sats: amount_sats.as_u64(),
                    max_fee_sats,
                    mint_url: Some(resolved_mint.clone()),
                    destination_summary: ledger_row.target_summary.clone(),
                    destination_hash: sha256_hex(bolt11.trim().as_bytes()),
                    bolt11: Some(bolt11.trim().to_string()),
                    created_at: now,
                    is_restore: false,
                    is_ecash_send: false,
                    p2pk_pubkey: None,
                    won_tx_hex: None,
                    won_psbt: None,
                    won_condition_id: None,
                    won_commit_id: None,
                };
                let approval = match self.approval.request_spend_approval(approval_req).await {
                    Ok(appr) => {
                        if let Err(error) = ensure_approval_matches(
                            &appr,
                            &intent_id,
                            amount_sats.as_u64(),
                            max_fee_sats,
                            self.config.network,
                            "cashu",
                            &sha256_hex(bolt11.trim().as_bytes()),
                        )
                        .and_then(|()| {
                            self.verify_approval_keyed(
                                &appr,
                                &intent_id,
                                amount_sats.as_u64(),
                                max_fee_sats,
                                self.config.network,
                                "cashu",
                                &sha256_hex(bolt11.trim().as_bytes()),
                            )
                        }) {
                            // The quote may have been paid outside this engine;
                            // keep it reconcilable rather than releasing the
                            // payment hash and inviting a second attempt.
                            warn_ledger_err(
                                "pay_cashu_approval_mismatch",
                                &intent_id,
                                self.ledger.update_status(
                                    &intent_id,
                                    "reconciling",
                                    None,
                                    None,
                                    now_unix_secs(),
                                ),
                            );
                            return Err(error);
                        }
                        appr
                    }
                    Err(err) => {
                        warn_ledger_err(
                            "pay_cashu_declined",
                            &intent_id,
                            self.ledger.update_status(
                                &intent_id,
                                "declined",
                                None,
                                None,
                                now_unix_secs(),
                            ),
                        );
                        return Err(WalletError::Approval(err));
                    }
                };

                self.ledger
                    .update_status(
                        &intent_id,
                        "pending",
                        None,
                        Some(&approval.approval_id),
                        now_unix_secs(),
                    )
                    .map_err(|error| {
                        WalletError::Cashu(format!("pay_cashu_pending_write_failed: {error}"))
                    })?;

                // Execute NUT-05 melt (CDK automatically includes NUT-08 change outputs)
                let prepared = match wallet.prepare_melt(&quote.id, HashMap::new()).await {
                    Ok(p) => p,
                    Err(err) => {
                        warn_ledger_err(
                            "pay_cashu_prepare_failed",
                            &intent_id,
                            self.ledger.update_status(
                                &intent_id,
                                "failed",
                                None,
                                Some(&approval.approval_id),
                                now_unix_secs(),
                            ),
                        );
                        return Err(WalletError::Cashu(format!("prepare_melt failed: {err}")));
                    }
                };

                // Persist the CDK operation id before confirming: a crash
                // during confirm leaves a `reconciling` row that
                // `wallet_reconcile` can map back to this saga.
                let saga_id = prepared.operation_id().to_string();
                if let Err(error) = self.ledger.set_recovery_refs(
                    &intent_id,
                    Some(&saga_id),
                    Some(&quote.id),
                    now_unix_secs(),
                ) {
                    // Never confirm a payment whose recovery mapping could
                    // not be made durable.
                    let cancel_result = prepared.cancel().await;
                    self.record_cancelled_send(
                        "pay_cashu_recovery_ref_failed",
                        &intent_id,
                        "failed",
                        cancel_result,
                    );
                    return Err(WalletError::Cashu(format!(
                        "pay_cashu_recovery_ref_failed: {error}"
                    )));
                }

                match prepared.confirm().await {
                    Ok(finalized) => {
                        let fee_paid = u64::from(finalized.fee_paid());
                        let preimage = finalized.payment_proof().map(str::to_string);
                        self.ledger.update_status(
                            &intent_id,
                            "settled",
                            Some(fee_paid),
                            Some(&approval.approval_id),
                            now_unix_secs(),
                        )?;
                        warn_ledger_err(
                            "pay_cashu_preimage",
                            &intent_id,
                            self.ledger.update_recovery(
                                &intent_id,
                                "settled",
                                Some(fee_paid),
                                preimage.as_deref(),
                                now_unix_secs(),
                            ),
                        );
                        Ok(PayInvoiceReport {
                            ledger_id: intent_id,
                            approval_id: approval.approval_id,
                            rail: "cashu".to_string(),
                            mint_url: Some(resolved_mint),
                            payment_hash: decoded.payment_hash,
                            amount_sats: amount_sats.as_u64(),
                            fee_paid_sats: fee_paid,
                            preimage,
                            status: "settled".to_string(),
                        })
                    }
                    Err(err) => {
                        warn_ledger_err(
                            "pay_cashu_reconciling",
                            &intent_id,
                            self.ledger.update_status(
                                &intent_id,
                                "reconciling",
                                None,
                                Some(&approval.approval_id),
                                now_unix_secs(),
                            ),
                        );
                        Err(WalletError::Cashu(format!(
                            "melt did not settle cleanly (marked reconciling — run wallet_reconcile): {err}"
                        )))
                    }
                }
            }
            "nwc" => {
                // NIP-47 has no pre-settlement fee-cap field, and every spend
                // intent carries a hard max fee. NWC therefore cannot satisfy
                // the hard-cap requirement; refuse before writing a ledger row
                // or requesting approval. NWC remains available for receive
                // and query operations.
                Err(WalletError::PolicyDenied(
                    "NWC payments are disabled: NIP-47 cannot enforce the approved fee cap before settlement; use Cashu"
                        .to_string(),
                ))
            }
            _ => Err(WalletError::InvalidArgument(
                "unsupported rail (expected cashu or nwc)".to_string(),
            )),
        }
    }

    /// 9. `wallet_send_ecash` (approval-gated Cashu send, optional NUT-11 P2PK lock)
    pub async fn send_ecash(
        &self,
        idempotency_key: &str,
        amount_sats: u64,
        mint_url: Option<&str>,
        p2pk_pubkey: Option<&str>,
        memo: Option<String>,
    ) -> Result<SendEcashReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let idem = idempotency_key.trim();
        if idem.is_empty() {
            return Err(WalletError::InvalidArgument(
                "idempotency_key is required".to_string(),
            ));
        }
        if amount_sats == 0 {
            return Err(WalletError::InvalidArgument(
                "amount_sats must be greater than zero".to_string(),
            ));
        }
        if let Some(existing) = self.ledger.get_by_idempotency_key(idem)? {
            return Err(WalletError::Duplicate(format!(
                "idempotency_key '{idem}' already exists with status '{}'",
                existing.status
            )));
        }
        let policy = self.config.to_spend_cap_policy();
        if policy.network.is_mainnet() && !policy.mainnet_enabled {
            return Err(WalletError::PolicyDenied(
                "mainnet spending is disabled (kask.wallet.mainnet_enabled is false)".to_string(),
            ));
        }
        if Satoshis::new(amount_sats) > policy.per_tx_cap_sats {
            return Err(WalletError::PolicyDenied(format!(
                "spend amount ({amount_sats} sats) exceeds per-transaction cap ({})",
                policy.per_tx_cap_sats
            )));
        }

        let resolved_mint = self
            .config
            .resolve_allowed_mint(mint_url)
            .map_err(|e| WalletError::PolicyDenied(e.to_string()))?;
        let wallet = self.wallet_for_mint(Some(&resolved_mint)).await?;

        let conditions = match p2pk_pubkey.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pk_hex) => {
                let pk = PublicKey::from_hex(pk_hex).map_err(|_| {
                    WalletError::InvalidArgument(
                        "p2pk_pubkey must be a valid compressed secp256k1 hex public key"
                            .to_string(),
                    )
                })?;
                Some(SpendingConditions::new_p2pk(pk, None))
            }
            None => None,
        };
        let p2pk_locked = conditions.is_some();

        let opts = SendOptions {
            conditions,
            ..Default::default()
        };
        let prepared = wallet
            .prepare_send(Amount::from(amount_sats), opts)
            .await
            .map_err(|e| WalletError::Cashu(format!("prepare_send failed: {e}")))?;
        let fee_sats = u64::from(prepared.fee());
        if Satoshis::new(fee_sats) > policy.max_fee_sats {
            let cancel_result = prepared.cancel().await;
            warn_cancel_err("send_ecash_fee_cap_exceeded", idem, cancel_result);
            return Err(WalletError::PolicyDenied(format!(
                "send fee ({fee_sats} sats) exceeds configured max_fee_sats ({})",
                policy.max_fee_sats
            )));
        }

        let now = now_unix_secs();
        let intent_id = uuid::Uuid::new_v4().to_string();
        let p2pk_pubkey = p2pk_pubkey.map(str::trim).filter(|s| !s.is_empty());
        let target_summary = match p2pk_pubkey {
            Some(pk) => format!("Cashu P2PK send to {}…", &pk[..pk.len().min(16)]),
            None => format!("Cashu bearer ecash send ({resolved_mint})"),
        };

        let ledger_row = LedgerRow {
            id: intent_id.clone(),
            idempotency_key: idem.to_string(),
            direction: "outbound".to_string(),
            rail: "cashu".to_string(),
            network: self.config.network.as_str().to_string(),
            mint_url: Some(resolved_mint.clone()),
            payment_hash: None,
            amount_sats,
            fee_sats,
            status: "awaiting_approval".to_string(),
            target_summary: target_summary.clone(),
            nostr_event_id: None,
            approval_id: None,
            created_at: now,
            updated_at: now,
            // Persist the CDK send-saga id so reconcile can map recovery's
            // Completed/Failed transaction state back to this row.
            saga_id: Some(prepared.operation_id().to_string()),
            quote_id: None,
            preimage: None,
        };
        if let Err(error) = self.ledger.insert(&ledger_row) {
            let cancel_result = prepared.cancel().await;
            warn_cancel_err("send_ecash_ledger_insert_failed", &intent_id, cancel_result);
            return Err(match error {
                LedgerError::Duplicate(k) => WalletError::Duplicate(format!(
                    "duplicate send idempotency_key or active payment_hash ({k}); inspect wallet_transactions or run wallet_reconcile"
                )),
                other => WalletError::Ledger(other),
            });
        }

        let dest_hash = sha256_hex(
            format!(
                "{resolved_mint}|{}|{amount_sats}",
                p2pk_pubkey.unwrap_or("bearer")
            )
            .as_bytes(),
        );
        let approval_req = WalletSpendRequestWire {
            intent_id: intent_id.clone(),
            idempotency_key: idem.to_string(),
            rail: "cashu".to_string(),
            network: self.config.network.as_str().to_string(),
            amount_sats,
            max_fee_sats: fee_sats,
            mint_url: Some(resolved_mint.clone()),
            destination_summary: target_summary,
            destination_hash: dest_hash.clone(),
            bolt11: None,
            created_at: now,
            is_restore: false,
            is_ecash_send: true,
            p2pk_pubkey: p2pk_pubkey.map(str::to_string),
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        };

        let approval = match self.approval.request_spend_approval(approval_req).await {
            Ok(appr) => {
                if let Err(error) = ensure_approval_matches(
                    &appr,
                    &intent_id,
                    amount_sats,
                    fee_sats,
                    self.config.network,
                    "cashu",
                    &dest_hash,
                )
                .and_then(|()| {
                    self.verify_approval_keyed(
                        &appr,
                        &intent_id,
                        amount_sats,
                        fee_sats,
                        self.config.network,
                        "cashu",
                        &dest_hash,
                    )
                }) {
                    let cancel_result = prepared.cancel().await;
                    self.record_cancelled_send(
                        "send_ecash_approval_mismatch",
                        &intent_id,
                        "compensated",
                        cancel_result,
                    );
                    return Err(error);
                }
                appr
            }
            Err(err) => {
                // Cancel prepared send to release reserved proofs immediately!
                let cancel_result = prepared.cancel().await;
                self.record_cancelled_send(
                    "send_ecash_declined",
                    &intent_id,
                    "declined",
                    cancel_result,
                );
                return Err(WalletError::Approval(err));
            }
        };

        if let Err(error) = self.ledger.update_status(
            &intent_id,
            "pending",
            None,
            Some(&approval.approval_id),
            now_unix_secs(),
        ) {
            let cancel_result = prepared.cancel().await;
            self.record_cancelled_send(
                "send_ecash_pending_write_failed",
                &intent_id,
                "failed",
                cancel_result,
            );
            return Err(WalletError::Cashu(format!(
                "send_ecash_pending_write_failed: {error}"
            )));
        }

        let send_memo = memo.map(|m| SendMemo::for_token(&m));
        match prepared.confirm(send_memo).await {
            Ok(token) => {
                let proofs_json: Vec<String> = match &token {
                    Token::TokenV3(v3) => v3
                        .token
                        .iter()
                        .flat_map(|t| t.proofs.iter())
                        .filter_map(|p| serde_json::to_string(p).ok())
                        .collect(),
                    Token::TokenV4(v4) => {
                        let keysets = match wallet
                            .localstore
                            .get_mint_keysets(wallet.mint_url.clone())
                            .await
                        {
                            Ok(Some(ks)) => ks,
                            Ok(None) => {
                                tracing::warn!(
                                    target: "hkask.wallet",
                                    intent_id = %intent_id,
                                    "no local mint keysets cached while extracting TokenV4 proofs_json"
                                );
                                Vec::new()
                            }
                            Err(err) => {
                                tracing::warn!(
                                    target: "hkask.wallet",
                                    intent_id = %intent_id,
                                    %err,
                                    "failed to load local mint keysets while extracting TokenV4 proofs_json"
                                );
                                Vec::new()
                            }
                        };
                        match v4.proofs(&keysets) {
                            Ok(proofs) => proofs
                                .iter()
                                .filter_map(|p| serde_json::to_string(p).ok())
                                .collect(),
                            Err(err) => {
                                tracing::warn!(
                                    target: "hkask.wallet",
                                    intent_id = %intent_id,
                                    %err,
                                    "failed to decode TokenV4 proofs into proofs_json; bearer token string is still returned"
                                );
                                Vec::new()
                            }
                        }
                    }
                };
                if let Err(error) = self.ledger.update_status(
                    &intent_id,
                    "settled",
                    Some(fee_sats),
                    Some(&approval.approval_id),
                    now_unix_secs(),
                ) {
                    // The token is already confirmed and is the caller's
                    // funds. Never drop it because the ledger write failed;
                    // surface the storage problem and still return the token.
                    tracing::error!(
                        target: "hkask.wallet",
                        intent_id = %intent_id,
                        %error,
                        "send settled but ledger status update failed; returning token"
                    );
                }
                Ok(SendEcashReport {
                    ledger_id: intent_id,
                    approval_id: approval.approval_id,
                    mint_url: resolved_mint,
                    amount_sats,
                    fee_sats,
                    p2pk_locked,
                    token: token.to_string(),
                    proofs_json,
                })
            }
            Err(err) => {
                warn_ledger_err(
                    "send_ecash_reconciling",
                    &intent_id,
                    self.ledger.update_status(
                        &intent_id,
                        "reconciling",
                        None,
                        Some(&approval.approval_id),
                        now_unix_secs(),
                    ),
                );
                Err(WalletError::Cashu(format!(
                    "send confirm failed (marked reconciling — run wallet_reconcile): {err}"
                )))
            }
        }
    }

    /// 10. `wallet_restore_from_seed` (approval-gated NUT-09 / NUT-13 deterministic restore)
    pub async fn restore_from_seed(
        &self,
        mint_url: Option<&str>,
    ) -> Result<RestoreReport, WalletError> {
        let _operation = self.operation_lock.lock().await;
        let targets: Vec<String> = match mint_url.map(str::trim).filter(|s| !s.is_empty()) {
            Some(m) => vec![
                self.config
                    .resolve_allowed_mint(Some(m))
                    .map_err(|e| WalletError::PolicyDenied(e.to_string()))?,
            ],
            None => self.config.allowed_mints.clone(),
        };
        if targets.is_empty() {
            return Err(WalletError::InvalidArgument(
                "no allowlisted mints configured for restore".to_string(),
            ));
        }

        // Recovery requires explicit operator confirmation via the approval seam
        let now = now_unix_secs();
        let intent_id = uuid::Uuid::new_v4().to_string();
        let req = WalletSpendRequestWire {
            intent_id: intent_id.clone(),
            idempotency_key: format!("restore-{intent_id}"),
            rail: "cashu".to_string(),
            network: self.config.network.as_str().to_string(),
            amount_sats: 0,
            max_fee_sats: 0,
            mint_url: Some(targets[0].clone()),
            destination_summary: format!(
                "NUT-09/NUT-13 seed restore across {} allowlisted mint(s)",
                targets.len()
            ),
            destination_hash: sha256_hex(targets.join(",").as_bytes()),
            bolt11: None,
            created_at: now,
            is_restore: true,
            is_ecash_send: false,
            p2pk_pubkey: None,
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        };
        let approval = self.approval.request_spend_approval(req).await?;
        ensure_approval_matches(
            &approval,
            &intent_id,
            0,
            0,
            self.config.network,
            "cashu",
            &sha256_hex(targets.join(",").as_bytes()),
        )?;
        if approval.mac_hex != "00".repeat(32) {
            return Err(WalletError::Approval(ApprovalError::InvalidResponse(
                "seed restore confirmation carries a spend receipt MAC".to_string(),
            )));
        }

        let mut restored_mints = Vec::new();
        let mut total_unspent = Satoshis::ZERO;
        for target in &targets {
            let wallet = self.wallet_for_mint(Some(target)).await?;
            let restored = wallet
                .restore()
                .await
                .map_err(|e| WalletError::Cashu(format!("restore failed on {target}: {e}")))?;
            let unspent_sats = u64::from(restored.unspent);
            let spent_sats = u64::from(restored.spent);
            let pending_sats = u64::from(restored.pending);
            total_unspent = total_unspent
                .checked_add(Satoshis::new(unspent_sats))
                .map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
            restored_mints.push(RestoreMintReport {
                mint_url: target.clone(),
                unspent_sats,
                spent_sats,
                pending_sats,
            });
        }

        Ok(RestoreReport {
            approval_id: approval.approval_id,
            mints: restored_mints,
            total_restored_unspent_sats: total_unspent.as_u64(),
        })
    }
}

/// Pure-local decoder for BOLT11 invoices, Lightning Addresses (`user@domain`),
/// and Cashu tokens (`cashuA`/`cashuB`). Contacts nothing and works even when
/// the wallet SQLCipher database is locked.
pub fn decode_payment_input(input: &str) -> Result<DecodedPaymentReport, WalletError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(WalletError::InvalidArgument("input is empty".to_string()));
    }

    // Cashu token (`cashuA...` / `cashuB...`)
    if trimmed.starts_with("cashuA") || trimmed.starts_with("cashuB") {
        let token = Token::from_str(trimmed)
            .map_err(|_| WalletError::InvalidArgument("invalid Cashu token".to_string()))?;
        let mint_url = token.mint_url().ok().map(|u| u.to_string());
        let amount_sats = token.value().ok().map(u64::from);
        let (proof_count, p2pk_locked) = match &token {
            Token::TokenV3(v3) => {
                let proofs: Vec<_> = v3.token.iter().flat_map(|t| t.proofs.iter()).collect();
                let p2pk = proofs
                    .iter()
                    .any(|p| p.secret.to_string().contains("\"P2PK\""));
                (Some(proofs.len()), Some(p2pk))
            }
            Token::TokenV4(v4) => {
                let count: usize = v4.token.iter().map(|t| t.proofs.len()).sum();
                let p2pk = v4
                    .token
                    .iter()
                    .flat_map(|t| t.proofs.iter())
                    .any(|p| p.secret.to_string().contains("\"P2PK\""));
                (Some(count), Some(p2pk))
            }
        };
        return Ok(DecodedPaymentReport {
            kind: "cashu_token".to_string(),
            network: None,
            amount_sats,
            amount_msat: amount_sats.and_then(|s| s.checked_mul(1_000)),
            mint_url,
            payment_hash: None,
            description: token.memo().clone(),
            description_hash: None,
            expires_at: None,
            expired: None,
            proof_count,
            p2pk_locked,
        });
    }

    // Lightning Address (`user@domain`)
    if let Some((user, domain)) = trimmed.split_once('@') {
        if !user.is_empty() && domain.contains('.') && !trimmed.contains(' ') {
            return Ok(DecodedPaymentReport {
                kind: "lightning_address".to_string(),
                network: None,
                amount_sats: None,
                amount_msat: None,
                mint_url: None,
                payment_hash: None,
                description: Some(format!("{user}@{domain}")),
                description_hash: None,
                expires_at: None,
                expired: None,
                proof_count: None,
                p2pk_locked: None,
            });
        }
    }

    // BOLT11 invoice
    let decoded =
        decode_bolt11(trimmed).map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
    let now = now_unix_secs();
    Ok(DecodedPaymentReport {
        kind: "bolt11".to_string(),
        network: Some(decoded.network.as_str().to_string()),
        amount_sats: decoded.amount_sats_exact.map(Satoshis::as_u64),
        amount_msat: decoded.amount_msat.map(|m| m.as_u64()),
        mint_url: None,
        payment_hash: Some(decoded.payment_hash.clone()),
        description: decoded.description.clone(),
        description_hash: decoded.description_hash.clone(),
        expires_at: Some(decoded.expires_at_secs),
        expired: Some(decoded.is_expired(now)),
        proof_count: None,
        p2pk_locked: None,
    })
}

#[cfg(test)]
mod custody_tests {
    use super::*;

    #[tokio::test]
    async fn mint_transport_bounds_a_stalled_call() {
        let result: Result<(), CdkError> = bounded_mint_call(Duration::from_millis(50), async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        })
        .await;
        assert!(
            matches!(result, Err(CdkError::Timeout)),
            "a stalled mint call must hit the transport deadline: {result:?}"
        );

        let quick: Result<&str, CdkError> =
            bounded_mint_call(Duration::from_millis(50), async { Ok("ok") }).await;
        assert_eq!(quick.expect("fast call passes"), "ok");
    }

    #[tokio::test]
    async fn bounded_unit_reports_an_elapsed_auth_wallet_write() {
        assert!(
            bounded_unit(Duration::from_millis(50), async {})
                .await
                .is_ok(),
            "a prompt unit call completes"
        );
        let slow = async {
            tokio::time::sleep(Duration::from_secs(5)).await;
        };
        assert!(
            bounded_unit(Duration::from_millis(10), slow).await.is_err(),
            "a stalled unit call reports elapsed instead of being swallowed"
        );
    }
    use crate::test_support::ApprovePort;

    fn test_config() -> WalletConfig {
        WalletConfig {
            network: WalletNetwork::Regtest,
            mainnet_enabled: false,
            per_tx_cap_sats: 10_000,
            daily_cap_sats: 50_000,
            max_fee_sats: 100,
            allowed_mints: vec![],
            default_mint: String::new(),
            nwc_label: String::new(),
            db_path: std::env::temp_dir().join(format!(
                "hkask-wallet-custody-test-{}.db",
                uuid::Uuid::new_v4()
            )),
        }
    }

    #[tokio::test]
    async fn keyed_approval_requires_mac_expiry_and_single_use() {
        let key = [7u8; 32];
        let approval_port = Arc::new(ApprovePort::new("approval-1", false));
        let engine = WalletEngine::open_in_memory(
            test_config(),
            Zeroizing::new([1u8; 64]),
            approval_port,
            Arc::new(HttpConnectorFactory::new(true)),
        )
        .await
        .expect("engine")
        .with_approval_key(key);

        let intent = hkask_wallet_core::SpendIntent {
            intent_id: "intent-1".to_string(),
            idempotency_key: "idem-1".to_string(),
            rail: PaymentRail::Cashu,
            network: WalletNetwork::Regtest,
            amount: Satoshis::new(500),
            max_fee: Satoshis::new(2),
            mint_url: Some("http://127.0.0.1:3338".to_string()),
            destination_summary: "test".to_string(),
            destination_hash: "ab".repeat(32),
            bolt11: None,
            created_at: 1,
        };
        let receipt = hkask_wallet_core::mint_approval_receipt(
            &key,
            "approval-1".to_string(),
            &intent,
            now_unix_secs() + 60,
        )
        .expect("receipt");
        let wire = WalletSpendApprovalWire {
            approval_id: receipt.approval_id,
            intent_id: receipt.intent_id,
            amount_sats: receipt.amount_sats,
            max_fee_sats: receipt.max_fee_sats,
            destination_hash: receipt.destination_hash,
            network: receipt.network.as_str().to_string(),
            rail: receipt.rail.as_str().to_string(),
            expires_at: receipt.expires_at,
            mac_hex: receipt.mac_hex,
            remaining_daily_cap_sats: 0,
            nwc_preimage: None,
            nwc_fee_paid_sats: None,
            nwc_payment_hash: None,
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        };
        engine
            .verify_approval_keyed(
                &wire,
                "intent-1",
                500,
                2,
                WalletNetwork::Regtest,
                "cashu",
                &"ab".repeat(32),
            )
            .expect("first use verifies");
        let replay = engine
            .verify_approval_keyed(
                &wire,
                "intent-1",
                500,
                2,
                WalletNetwork::Regtest,
                "cashu",
                &"ab".repeat(32),
            )
            .expect_err("replay must fail");
        assert!(replay.to_string().contains("already used"));

        let mut tampered = wire;
        tampered.approval_id = "approval-2".to_string();
        tampered.mac_hex = "00".repeat(32);
        let error = engine
            .verify_approval_keyed(
                &tampered,
                "intent-1",
                500,
                2,
                WalletNetwork::Regtest,
                "cashu",
                &"ab".repeat(32),
            )
            .expect_err("tampered mac must fail");
        assert!(matches!(
            error,
            WalletError::Approval(ApprovalError::InvalidResponse(_))
        ));
    }
}
