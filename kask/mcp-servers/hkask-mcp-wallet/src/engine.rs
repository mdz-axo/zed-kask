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

mod decode;
mod receive;
mod recovery;
mod spend;

pub use decode::decode_payment_input;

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
    allow_loopback: bool,
}

/// SA-02: validate Cashu mint WebSocket URLs (scheme, literal host, and
/// resolved DNS IPs) before delegating to CDK's `connect_websocket` (which
/// does not expose a custom connect-time DNS resolver hook).
async fn validate_mint_ws_url(
    url: &str,
    allow_loopback: bool,
    timeout: Duration,
) -> Result<(), WsError> {
    let parsed = url::Url::parse(url)
        .map_err(|e| WsError::Terminal(format!("invalid mint WebSocket URL: {e}")))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WsError::Terminal(
            "mint WebSocket URL must not contain embedded credentials".to_string(),
        ));
    }
    let host = parsed
        .host()
        .ok_or_else(|| WsError::Terminal("mint WebSocket URL is missing a host".to_string()))?;
    let is_loopback_host = match host {
        url::Host::Ipv4(ip) => hkask_types::net_guard::is_loopback_ip(std::net::IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => hkask_types::net_guard::is_loopback_ip(std::net::IpAddr::V6(ip)),
        url::Host::Domain(domain) => hkask_types::net_guard::is_loopback_hostname(domain),
    };
    let is_plaintext_ws = match parsed.scheme() {
        "wss" => false,
        "ws" if allow_loopback && is_loopback_host => true,
        scheme => {
            return Err(WsError::Terminal(format!(
                "mint WebSocket URL must use wss:// (got {scheme}://)"
            )));
        }
    };
    let host_allowed =
        (allow_loopback && is_loopback_host) || hkask_types::net_guard::is_public_host(host);
    if !host_allowed {
        return Err(WsError::Terminal(
            "mint WebSocket host is not a public routable address".to_string(),
        ));
    }
    let host_str = parsed
        .host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let default_port = if is_plaintext_ws { 80 } else { 443 };
    let port = parsed.port_or_known_default().unwrap_or(default_port);
    let addrs = tokio::time::timeout(timeout, tokio::net::lookup_host((host_str, port)))
        .await
        .map_err(|_| WsError::Transient("mint WebSocket DNS resolution timed out".to_string()))?
        .map_err(|e| WsError::Transient(format!("mint WebSocket DNS resolution failed: {e}")))?;
    let mut resolved = 0usize;
    for addr in addrs {
        resolved += 1;
        if is_plaintext_ws && !hkask_types::net_guard::is_loopback_ip(addr.ip()) {
            return Err(WsError::Terminal(
                "plaintext ws:// mint WebSocket must resolve only to loopback".to_string(),
            ));
        }
        hkask_wallet_core::validate_resolved_ip(addr.ip(), allow_loopback).map_err(|e| {
            WsError::Terminal(format!("mint WebSocket DNS resolved to blocked IP: {e}"))
        })?;
    }
    if resolved == 0 {
        return Err(WsError::Transient(
            "mint WebSocket DNS resolution returned no addresses".to_string(),
        ));
    }
    Ok(())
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
        validate_mint_ws_url(url, self.allow_loopback, self.timeout).await?;
        tokio::time::timeout(self.timeout, self.inner.connect_websocket(url, headers))
            .await
            .map_err(|_| {
                WsError::Transient(format!(
                    "mint WebSocket connect timed out after {}s",
                    self.timeout.as_secs()
                ))
            })?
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
        match tokio::time::timeout(self.timeout, self.inner.get_auth_wallet()).await {
            Ok(wallet) => wallet,
            Err(_) => {
                tracing::warn!(
                    target: "hkask.wallet",
                    timeout_secs = self.timeout.as_secs(),
                    "mint auth-wallet lookup timed out; treating auth wallet as unavailable"
                );
                None
            }
        }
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
            allow_loopback: self.allow_loopback,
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quote_errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileReport {
    pub mints: Vec<ReconcileMintReport>,
    pub nwc_reconciled_settled: usize,
    pub nwc_reconciled_failed: usize,
    pub pending_ledger_rows_remaining: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mint_errors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nwc_errors: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
enum NwcReconcileOutcome {
    Settled { fee_paid_sats: Option<u64> },
    Failed,
    Pending,
    Error(String),
}

fn classify_nwc_lookup_outcome(
    row_id: &str,
    payment_hash: &str,
    result: Result<WalletNwcResultWire, ApprovalError>,
) -> NwcReconcileOutcome {
    match result {
        Ok(WalletNwcResultWire::Lookup {
            state,
            preimage,
            fee_paid_sats,
            ..
        }) => {
            if state == "settled" {
                match preimage.as_deref() {
                    Some(pre) => match verify_preimage_matches_payment_hash(pre, payment_hash) {
                        Ok(()) => NwcReconcileOutcome::Settled { fee_paid_sats },
                        Err(error) => NwcReconcileOutcome::Error(format!(
                            "ledger {row_id} ({payment_hash}): preimage verification failed: {error}"
                        )),
                    },
                    None => NwcReconcileOutcome::Error(format!(
                        "ledger {row_id} ({payment_hash}): NWC reported settled without preimage"
                    )),
                }
            } else if state == "failed" || state == "expired" {
                NwcReconcileOutcome::Failed
            } else {
                NwcReconcileOutcome::Pending
            }
        }
        Ok(other) => {
            let variant = match other {
                WalletNwcResultWire::Balance { .. } => "balance",
                WalletNwcResultWire::Invoice { .. } => "invoice",
                WalletNwcResultWire::Lookup { .. } => "lookup",
            };
            NwcReconcileOutcome::Error(format!(
                "ledger {row_id} ({payment_hash}): unexpected NWC lookup response variant: {variant}"
            ))
        }
        Err(error) => NwcReconcileOutcome::Error(format!(
            "ledger {row_id} ({payment_hash}): lookup_invoice failed: {error}"
        )),
    }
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
        let mut mint_errors = Vec::new();
        for allowed in &self.config.allowed_mints {
            // One unreachable mint must not skip the remaining mints or the
            // NWC pass, and must not discard partial reconciliation reports.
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
                let mut quote_errors = Vec::new();
                for q in unissued {
                    match wallet.check_mint_quote_status(&q.id).await {
                        Ok(updated) => {
                            if updated.state == cdk::nuts::MintQuoteState::Paid {
                                match wallet.mint(&q.id, SplitTarget::default(), None).await {
                                    Ok(_) => minted_count += 1,
                                    Err(error) => {
                                        tracing::warn!(
                                            target: "hkask.wallet",
                                            mint = %allowed,
                                            quote_id = %q.id,
                                            %error,
                                            "NUT-04 paid quote mint failed during reconciliation"
                                        );
                                        quote_errors
                                            .push(format!("quote {} mint failed: {error}", q.id));
                                    }
                                }
                            }
                        }
                        Err(error) => {
                            tracing::warn!(
                                target: "hkask.wallet",
                                mint = %allowed,
                                quote_id = %q.id,
                                %error,
                                "NUT-04 mint quote status check failed during reconciliation"
                            );
                            quote_errors
                                .push(format!("quote {} status check failed: {error}", q.id));
                        }
                    }
                }

                Ok::<_, WalletError>(ReconcileMintReport {
                    mint_url: allowed.clone(),
                    recovered_sagas,
                    pending_proofs_checked_sats: u64::from(checked),
                    minted_paid_quotes: minted_count,
                    quote_errors,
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
                    mint_errors.push(format!("{allowed}: {error}"));
                }
            }
        }

        // Reconcile any pending/reconciling NWC payments via editor-side lookup_invoice
        let mut nwc_reconciled_settled = 0usize;
        let mut nwc_reconciled_failed = 0usize;
        let mut nwc_errors = Vec::new();
        for status_filter in ["pending", "reconciling", "awaiting_approval"] {
            let rows = self
                .ledger
                .list_all(Some("nwc"), Some(status_filter), None)?;
            for row in rows {
                let Some(payment_hash) = row.payment_hash.as_deref() else {
                    continue;
                };
                let lookup = self
                    .approval
                    .nwc_query(WalletNwcOperationWire::LookupInvoice {
                        payment_hash: payment_hash.to_string(),
                    })
                    .await;
                match classify_nwc_lookup_outcome(&row.id, payment_hash, lookup) {
                    NwcReconcileOutcome::Settled { fee_paid_sats } => {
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
                    NwcReconcileOutcome::Failed => {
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
                    NwcReconcileOutcome::Pending => {}
                    NwcReconcileOutcome::Error(detail) => {
                        tracing::warn!(
                            target: "hkask.wallet",
                            ledger_id = %row.id,
                            payment_hash,
                            %detail,
                            "NWC reconciliation check failed"
                        );
                        nwc_errors.push(detail);
                    }
                }
            }
        }

        let pending_remaining = self.ledger.count_pending()?;
        Ok(ReconcileReport {
            mints: mint_reports,
            nwc_reconciled_settled,
            nwc_reconciled_failed,
            pending_ledger_rows_remaining: pending_remaining,
            mint_errors,
            nwc_errors,
        })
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

    #[test]
    fn reconcile_nwc_surfaces_lookup_error_missing_preimage_and_preimage_mismatch() {
        let payment_hash = "00".repeat(32);

        let lookup_err = classify_nwc_lookup_outcome(
            "row-1",
            &payment_hash,
            Err(ApprovalError::Transport("relay timeout".into())),
        );
        assert!(
            matches!(lookup_err, NwcReconcileOutcome::Error(ref msg) if msg.contains("lookup_invoice failed") && msg.contains("relay timeout")),
            "expected lookup error, got {lookup_err:?}"
        );

        let missing_preimage = classify_nwc_lookup_outcome(
            "row-2",
            &payment_hash,
            Ok(WalletNwcResultWire::Lookup {
                payment_hash: payment_hash.clone(),
                state: "settled".into(),
                preimage: None,
                fee_paid_sats: Some(1),
            }),
        );
        assert!(
            matches!(missing_preimage, NwcReconcileOutcome::Error(ref msg) if msg.contains("without preimage")),
            "expected missing-preimage error, got {missing_preimage:?}"
        );

        let bad_preimage = classify_nwc_lookup_outcome(
            "row-3",
            &payment_hash,
            Ok(WalletNwcResultWire::Lookup {
                payment_hash: payment_hash.clone(),
                state: "settled".into(),
                preimage: Some("11".repeat(32)),
                fee_paid_sats: Some(1),
            }),
        );
        assert!(
            matches!(bad_preimage, NwcReconcileOutcome::Error(ref msg) if msg.contains("preimage verification failed")),
            "expected preimage-mismatch error, got {bad_preimage:?}"
        );

        let expired = classify_nwc_lookup_outcome(
            "row-4",
            &payment_hash,
            Ok(WalletNwcResultWire::Lookup {
                payment_hash: payment_hash.clone(),
                state: "expired".into(),
                preimage: None,
                fee_paid_sats: None,
            }),
        );
        assert_eq!(expired, NwcReconcileOutcome::Failed);

        let unexpected = classify_nwc_lookup_outcome(
            "row-5",
            &payment_hash,
            Ok(WalletNwcResultWire::Balance { balance_sats: 999 }),
        );
        assert!(
            matches!(unexpected, NwcReconcileOutcome::Error(ref msg) if msg.contains("variant: balance") && !msg.contains("999")),
            "expected variant-only error without leaking balance, got {unexpected:?}"
        );

        let valid_preimage = "22".repeat(32);
        let valid_hash = {
            use sha2::{Digest, Sha256};
            let raw = hex::decode(&valid_preimage).expect("hex preimage");
            hex::encode(Sha256::digest(&raw))
        };
        let settled = classify_nwc_lookup_outcome(
            "row-6",
            &valid_hash,
            Ok(WalletNwcResultWire::Lookup {
                payment_hash: valid_hash.clone(),
                state: "settled".into(),
                preimage: Some(valid_preimage),
                fee_paid_sats: Some(3),
            }),
        );
        assert_eq!(
            settled,
            NwcReconcileOutcome::Settled {
                fee_paid_sats: Some(3)
            }
        );
    }

    #[test]
    fn reconcile_report_omits_empty_error_lists_and_round_trips_legacy_json() {
        let clean = ReconcileReport {
            mints: vec![ReconcileMintReport {
                mint_url: "https://mint.example".into(),
                recovered_sagas: 0,
                pending_proofs_checked_sats: 0,
                minted_paid_quotes: 0,
                quote_errors: Vec::new(),
            }],
            nwc_reconciled_settled: 0,
            nwc_reconciled_failed: 0,
            pending_ledger_rows_remaining: 0,
            mint_errors: Vec::new(),
            nwc_errors: Vec::new(),
        };
        let encoded = serde_json::to_value(&clean).expect("serialize clean report");
        assert!(encoded.get("mint_errors").is_none());
        assert!(encoded.get("nwc_errors").is_none());
        assert!(encoded["mints"][0].get("quote_errors").is_none());

        let legacy: ReconcileReport = serde_json::from_value(encoded).expect("legacy deserialize");
        assert!(legacy.mint_errors.is_empty());
        assert!(legacy.nwc_errors.is_empty());
        assert!(legacy.mints[0].quote_errors.is_empty());
    }

    #[tokio::test]
    async fn mint_ws_validation_refuses_private_ip_and_plaintext_ws() {
        let timeout = Duration::from_secs(2);
        assert!(
            validate_mint_ws_url("ws://mint.example/v1/ws", false, timeout)
                .await
                .is_err(),
            "plaintext ws:// must be refused in production"
        );
        assert!(
            validate_mint_ws_url("wss://127.0.0.1:8443/v1/ws", false, timeout)
                .await
                .is_err(),
            "loopback must be refused when allow_loopback=false"
        );
        assert!(
            validate_mint_ws_url("wss://169.254.169.254/v1/ws", false, timeout)
                .await
                .is_err(),
            "link-local metadata IP must be refused"
        );
        assert!(
            validate_mint_ws_url("ws://mint.example/v1/ws", true, timeout)
                .await
                .is_err(),
            "plaintext ws:// to a non-loopback public host must be refused even when allow_loopback=true"
        );
        assert!(
            validate_mint_ws_url("ws://127.0.0.1:8443/v1/ws", true, timeout)
                .await
                .is_ok(),
            "loopback ws:// is permitted in explicit allow_loopback test mode"
        );
    }
}
