//! Editor-hosted wallet custody.
//!
//! The wallet MCP child is a thin proxy: it never receives the SQLCipher
//! passphrase or the spend-capable NUT-13 seed. This module owns the wallet
//! engine, proof store, and key material in the editor process and executes
//! one typed wallet tool per request.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;
use gpui::AsyncApp;
use hkask_ipc_wire::inference_ipc::{InferenceErrorPayload, InferenceOutcome};
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_mcp_wallet::approval::{ApprovalError, ApprovalPort};
use hkask_mcp_wallet::config::{WalletConfig, default_db_path};
use hkask_mcp_wallet::engine::{HttpConnectorFactory, WalletEngine};
use hkask_mcp_wallet::server::{WalletServer, dispatch_wallet_tool};
use hkask_types::WebID;
use serde_json::Value;
use settings::Settings as _;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use crate::settings::{KaskSettings, KaskWalletSettings};
use crate::wallet_approval::{self, WalletApprovalRequest, WalletApprovalResponse};
use crate::{WALLET_DB_PASSPHRASE_CREDENTIAL_URL, WALLET_SEED_MNEMONIC_CREDENTIAL_URL};

static WALLET_GENERATION: AtomicU64 = AtomicU64::new(0);
static WALLET_TOOL_TX: std::sync::Mutex<Option<mpsc::Sender<WalletToolRequest>>> =
    std::sync::Mutex::new(None);

/// Editor-only grant key. Keeping it distinct from the child's `wallet` grant
/// prevents the runtime from replacing the child's delegated authority.
const EDITOR_WALLET_RUNTIME_GRANT: &str = "editor-wallet-runtime";

fn editor_runtime_grant() -> Option<String> {
    crate::delegation_grants::grant_for_server(
        EDITOR_WALLET_RUNTIME_GRANT,
        &[
            crate::delegation_grants::WALLET_DB_UNLOCK.to_string(),
            crate::delegation_grants::WALLET_SPEND_APPROVE.to_string(),
        ],
    )
}

fn required_wallet_authority(tool_name: &str) -> Option<&'static str> {
    match tool_name {
        "wallet_status"
        | "wallet_balance"
        | "wallet_transactions"
        | "wallet_decode_payment"
        | "wallet_reconcile"
        | "wallet_create_invoice"
        | "wallet_receive_ecash" => Some(crate::delegation_grants::WALLET_DB_UNLOCK),
        "wallet_pay_invoice"
        | "wallet_send_ecash"
        | "wallet_restore_from_seed"
        | "wallet_won_settle" => Some(crate::delegation_grants::WALLET_SPEND_APPROVE),
        _ => None,
    }
}

fn wallet_tool_authorized(tool_grant: Option<&str>, tool_name: &str) -> bool {
    required_wallet_authority(tool_name)
        .is_some_and(|authority| crate::delegation_grants::grant_holds(tool_grant, authority))
}

fn wallet_auth_refusal(tool_name: &str) -> InferenceErrorPayload {
    let detail = match required_wallet_authority(tool_name) {
        Some(authority) => {
            format!("wallet tool `{tool_name}` requires the parent-granted {authority} authority")
        }
        None => format!("unknown wallet tool `{tool_name}`"),
    };
    approval_error("Auth", detail)
}

/// Whether an engine failure proves that no payment was submitted, so the
/// editor's rolling-spend reservation can be released safely.
///
/// Only explicit pre-settlement markers qualify. Ambiguous outcomes
/// (timeouts, transport failures, `reconciling` rows) keep the reservation
/// so the 24h budget never under-counts a possibly-settled spend.
fn is_definite_pre_settlement_failure(error: &InferenceErrorPayload) -> bool {
    // These kinds are decided before any payment is submitted (validation,
    // policy, declined approval, duplicate/locked preconditions). If no
    // reservation exists the release is a no-op.
    if matches!(
        error.code.as_str(),
        "invalid_argument" | "permission_denied" | "failed_precondition" | "Auth"
    ) {
        return true;
    }
    // Explicit engine markers for failures that happen after approval but
    // before the mint/network submission. Ambiguous outcomes (timeouts,
    // transport failures, `reconciling` rows) match none of these.
    error.message.contains("prepare_melt failed")
        || error.message.contains("prepare_send failed")
        || error.message.contains("pay_cashu_pending_write_failed")
        || error.message.contains("pay_cashu_recovery_ref_failed")
        || error.message.contains("send_ecash_pending_write_failed")
}

fn wallet_config_from_settings(settings: &KaskWalletSettings) -> WalletConfig {
    WalletConfig {
        network: settings.wallet_network(),
        mainnet_enabled: settings.mainnet_enabled,
        per_tx_cap_sats: settings.per_tx_cap_sats,
        daily_cap_sats: settings.daily_cap_sats,
        max_fee_sats: settings.max_fee_sats,
        allowed_mints: settings.allowed_mints.clone(),
        default_mint: settings.default_mint.clone(),
        nwc_label: settings.nwc_label.clone(),
        db_path: default_db_path(),
    }
}

/// Locked status must report the saved editor settings, not the editor
/// process environment (the HKASK_WALLET_* vars are injected only into the
/// wallet child).
fn locked_status_report(settings: &KaskWalletSettings) -> hkask_mcp_wallet::engine::StatusReport {
    let config = wallet_config_from_settings(settings);
    hkask_mcp_wallet::engine::StatusReport {
        network: config.network.as_str().to_string(),
        mainnet_enabled: config.mainnet_enabled,
        db_unlocked: false,
        per_tx_cap_sats: config.per_tx_cap_sats,
        daily_cap_sats: config.daily_cap_sats,
        max_fee_sats: config.max_fee_sats,
        allowed_mints: config.allowed_mints,
        default_mint: config.default_mint,
        nwc_label: config.nwc_label,
        pending_reconciliation_count: None,
        p2pk_pubkey: None,
        p2pk_xonly_pubkey: None,
    }
}

/// Invalidate the editor-hosted wallet engine after a seed/passphrase change.
pub fn invalidate_wallet_runtime() {
    WALLET_GENERATION.fetch_add(1, Ordering::SeqCst);
}

pub(crate) struct WalletToolRequest {
    pub(crate) tool_name: String,
    pub(crate) arguments: Value,
    pub(crate) tool_grant: Option<String>,
    pub(crate) reply: oneshot::Sender<Result<Value, InferenceErrorPayload>>,
}

struct EditorApprovalPort {
    wallet_approval_tx: mpsc::Sender<WalletApprovalRequest>,
    grant: String,
    /// Intent id of the most recent successful approval, used to release the
    /// editor's rolling-spend reservation when the engine proves the payment
    /// never reached settlement.
    approved_intent: Arc<std::sync::Mutex<Option<String>>>,
}

fn approval_error(code: &str, message: impl Into<String>) -> InferenceErrorPayload {
    InferenceErrorPayload {
        code: code.to_string(),
        message: message.into(),
        status: None,
    }
}

fn map_approval_error(error: InferenceErrorPayload) -> ApprovalError {
    match error.code.as_str() {
        "Auth" => ApprovalError::Auth(error.message),
        "InvalidArgument" => ApprovalError::InvalidArgument(error.message),
        "Conflict" => ApprovalError::Conflict(error.message),
        "Cancelled" | "Declined" => ApprovalError::Declined(error.message),
        "PolicyDenied" => ApprovalError::PolicyDenied(error.message),
        "NotConfigured" => ApprovalError::NotConfigured(error.message),
        "Timeout" => ApprovalError::Timeout(error.message),
        "InvalidResponse" => ApprovalError::InvalidResponse(error.message),
        "PaymentFailed" => ApprovalError::PaymentFailed(error.message),
        "FeeCapExceeded" => ApprovalError::FeeCapExceeded(error.message),
        _ => ApprovalError::Transport(error.message),
    }
}

#[async_trait]
impl ApprovalPort for EditorApprovalPort {
    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        let operation = wallet_approval::admit_spend(Some(&self.grant), Some(&request))
            .map_err(map_approval_error)?;
        let (reply, response) = oneshot::channel();
        self.wallet_approval_tx
            .send(WalletApprovalRequest {
                operation,
                grant: self.grant.clone(),
                reply,
            })
            .await
            .map_err(|error| ApprovalError::Transport(error.to_string()))?;
        match response.await {
            Ok(Ok(WalletApprovalResponse::SpendApproved(approval))) => {
                if let Ok(mut slot) = self.approved_intent.lock() {
                    *slot = Some(approval.intent_id.clone());
                }
                Ok(approval)
            }
            Ok(Ok(WalletApprovalResponse::NwcResult(_))) => Err(ApprovalError::InvalidResponse(
                "unexpected NWC result for a spend approval".to_string(),
            )),
            Ok(Err(error)) => Err(map_approval_error(error)),
            Err(error) => Err(ApprovalError::Transport(error.to_string())),
        }
    }

    async fn nwc_query(
        &self,
        operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        let operation = wallet_approval::admit_nwc_query(Some(&self.grant), Some(&operation))
            .map_err(map_approval_error)?;
        let (reply, response) = oneshot::channel();
        self.wallet_approval_tx
            .send(WalletApprovalRequest {
                operation,
                grant: self.grant.clone(),
                reply,
            })
            .await
            .map_err(|error| ApprovalError::Transport(error.to_string()))?;
        match response.await {
            Ok(Ok(WalletApprovalResponse::NwcResult(result))) => Ok(result),
            Ok(Ok(_)) => Err(ApprovalError::InvalidResponse(
                "unexpected response for an NWC query".to_string(),
            )),
            Ok(Err(error)) => Err(map_approval_error(error)),
            Err(error) => Err(ApprovalError::Transport(error.to_string())),
        }
    }
}

pub(crate) struct WalletRuntime {
    server: Option<Arc<WalletServer>>,
    config: KaskWalletSettings,
    generation: u64,
    wallet_approval_tx: mpsc::Sender<WalletApprovalRequest>,
    grant: String,
    approved_intent: Arc<std::sync::Mutex<Option<String>>>,
}

impl WalletRuntime {
    pub(crate) fn new(wallet_approval_tx: mpsc::Sender<WalletApprovalRequest>) -> Self {
        let grant = editor_runtime_grant().unwrap_or_default();
        Self {
            server: None,
            config: KaskWalletSettings::default(),
            generation: WALLET_GENERATION.load(Ordering::SeqCst),
            wallet_approval_tx,
            grant,
            approved_intent: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    fn editor_approval(&self) -> Arc<dyn ApprovalPort> {
        Arc::new(EditorApprovalPort {
            wallet_approval_tx: self.wallet_approval_tx.clone(),
            grant: self.grant.clone(),
            approved_intent: self.approved_intent.clone(),
        })
    }

    fn locked_server(&self, reason: String) -> Arc<WalletServer> {
        Arc::new(WalletServer::new(
            WebID::new(),
            None,
            Some(reason),
            self.editor_approval(),
            None,
        ))
    }

    async fn ensure_server(&mut self, cx: &mut AsyncApp) -> Arc<WalletServer> {
        let generation = WALLET_GENERATION.load(Ordering::SeqCst);
        let wallet_settings = cx.update(|cx| KaskSettings::get_global(cx).wallet.clone());
        // Refresh the editor-side approval grant in case settings changed
        // since this runtime was constructed. This is the runtime's own
        // authority, not the child's delegated grant.
        let grant = editor_runtime_grant().unwrap_or_default();
        if grant != self.grant {
            self.grant = grant;
            self.server = None;
        }
        if let Some(server) = &self.server
            && self.generation == generation
            && self.config == wallet_settings
        {
            return server.clone();
        }

        self.generation = generation;
        self.config = wallet_settings.clone();

        let passphrase = match wallet_approval::read_keychain_slot(
            WALLET_DB_PASSPHRASE_CREDENTIAL_URL,
            "wallet database passphrase is not initialized; configure the wallet in Settings > Kask > Wallet",
            cx,
        )
        .await
        {
            Ok(value) => value,
            Err(error) => {
                // A keychain read can fail transiently (locked portal,
                // timeout). Do not cache the locked server: the next call
                // must retry instead of staying locked until restart.
                return self.locked_server(error.message);
            }
        };
        let mnemonic = match wallet_approval::read_keychain_slot(
            WALLET_SEED_MNEMONIC_CREDENTIAL_URL,
            "wallet BIP-39 seed mnemonic is not initialized; configure the wallet in Settings > Kask > Wallet",
            cx,
        )
        .await
        {
            Ok(value) => value,
            Err(error) => {
                return self.locked_server(error.message);
            }
        };
        let seed_hex = match hkask_wallet_core::derive_nut13_seed_hex_from_mnemonic(&mnemonic) {
            Ok(value) => value,
            Err(error) => {
                let server = self.locked_server(format!("wallet seed is invalid: {error}"));
                self.server = Some(server.clone());
                return server;
            }
        };
        let seed_bytes = match hex::decode(seed_hex.as_str()) {
            Ok(value) => Zeroizing::new(value),
            Err(error) => {
                let server =
                    self.locked_server(format!("wallet seed encoding is invalid: {error}"));
                self.server = Some(server.clone());
                return server;
            }
        };
        let Ok(seed) = <[u8; 64]>::try_from(seed_bytes.as_slice()) else {
            let server = self.locked_server("wallet seed has the wrong length".to_string());
            self.server = Some(server.clone());
            return server;
        };
        let config = wallet_config_from_settings(&wallet_settings);
        let approval = self.editor_approval();
        let connectors = Arc::new(HttpConnectorFactory::new(
            config.network.allows_loopback_urls(),
        ));
        let approval_for_open = approval.clone();
        let opened = gpui_tokio::Tokio::spawn(&*cx, async move {
            WalletEngine::open_encrypted(
                config,
                passphrase,
                Zeroizing::new(seed),
                approval_for_open,
                connectors,
            )
            .await
        })
        .await;
        match opened {
            Ok(Ok(engine)) => {
                let server = Arc::new(WalletServer::new(
                    WebID::new(),
                    Some(Arc::new(engine.with_approval_key(
                        crate::wallet_approval::session_approval_hmac_key(),
                    ))),
                    None,
                    approval,
                    None,
                ));
                self.server = Some(server.clone());
                server
            }
            // Never cache a locked server: unlock failures can be transient
            // (keychain portal, DB lock) and must be retried on the next call.
            Ok(Err(error)) => {
                self.locked_server(format!("wallet engine failed to unlock: {error}"))
            }
            Err(error) => self.locked_server(format!("wallet engine task failed: {error}")),
        }
    }

    pub(crate) async fn handle(&mut self, request: WalletToolRequest, cx: &mut AsyncApp) {
        // The request may have waited in the queue behind other work. Drop it
        // if the caller went away, and re-check the child grant because it may
        // have been revoked after admission.
        if request.reply.is_closed() {
            return;
        }
        if !wallet_tool_authorized(request.tool_grant.as_deref(), &request.tool_name) {
            let _ = request
                .reply
                .send(Err(wallet_auth_refusal(&request.tool_name)));
            return;
        }
        if let Ok(mut slot) = self.approved_intent.lock() {
            *slot = None;
        }

        let server = self.ensure_server(cx).await;
        let tool_name = request.tool_name.clone();
        let arguments = request.arguments;

        // A locked server has no engine, so WalletServer::wallet_status would
        // fall back to WalletConfig::from_env() in the editor process. Report
        // the saved settings instead.
        if tool_name == "wallet_status" && server.engine.is_none() {
            let result = serde_json::to_value(locked_status_report(&self.config))
                .map_err(|error| approval_error("Internal", error.to_string()));
            let _ = request.reply.send(result);
            return;
        }

        let dispatched = gpui_tokio::Tokio::spawn(&*cx, async move {
            dispatch_wallet_tool(&server, &tool_name, arguments).await
        })
        .await;
        let result = match dispatched {
            Ok(result) => result.map_err(|error| InferenceErrorPayload {
                code: error.kind.to_string(),
                message: error.message,
                status: None,
            }),
            Err(error) => Err(approval_error(
                "Unavailable",
                format!("wallet engine task failed: {error}"),
            )),
        };

        // A definite pre-settlement failure must not consume the rolling 24h
        // allowance. Ambiguous outcomes keep the reservation for reconcile.
        if let Err(error) = &result
            && is_definite_pre_settlement_failure(error)
        {
            let intent_id = self
                .approved_intent
                .lock()
                .ok()
                .and_then(|mut slot| slot.take());
            if let Some(intent_id) = intent_id {
                wallet_approval::release_spend_reservation(&intent_id);
            }
        }

        let _ = request.reply.send(result);
    }
}

/// Build the editor-side wallet tool task channel. The returned sender is
/// held by the IPC dispatch loop; the receiver is drained by the GPUI task
/// that owns the engine.
pub(crate) fn wallet_tool_channel() -> (
    mpsc::Sender<WalletToolRequest>,
    mpsc::Receiver<WalletToolRequest>,
) {
    mpsc::channel(8)
}

/// Install the process-wide sender used by IPC dispatch to reach the
/// editor-hosted wallet engine.
pub(crate) fn set_wallet_tool_sender(sender: mpsc::Sender<WalletToolRequest>) {
    if let Ok(mut slot) = WALLET_TOOL_TX.lock() {
        *slot = Some(sender);
    }
}

/// Proxy one wallet tool call from the MCP child into the editor-hosted
/// runtime. The caller's grant is checked here; the child never receives the
/// seed or DB passphrase.
pub(crate) async fn dispatch_over_ipc(
    tool_grant: Option<String>,
    tool_name: String,
    arguments: Value,
) -> InferenceOutcome {
    if !wallet_tool_authorized(tool_grant.as_deref(), &tool_name) {
        return InferenceOutcome::Error {
            error: wallet_auth_refusal(&tool_name),
        };
    }
    let sender = WALLET_TOOL_TX.lock().ok().and_then(|slot| slot.clone());
    let Some(sender) = sender else {
        return InferenceOutcome::Error {
            error: approval_error("Unavailable", "the editor wallet runtime is not running"),
        };
    };
    let (reply, response) = oneshot::channel();
    let request = WalletToolRequest {
        tool_name,
        arguments,
        tool_grant,
        reply,
    };
    if let Err(error) = sender.send(request).await {
        return InferenceOutcome::Error {
            error: approval_error("Unavailable", error.to_string()),
        };
    }
    match response.await {
        Ok(Ok(result)) => InferenceOutcome::WalletToolResult { result },
        Ok(Err(error)) => InferenceOutcome::Error { error },
        Err(error) => InferenceOutcome::Error {
            error: approval_error("Unavailable", error.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wallet_tool_call_requires_the_parent_grant() {
        let outcome =
            dispatch_over_ipc(None, "wallet_status".to_string(), serde_json::json!({})).await;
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
}

// Test helpers removed: the editor runtime is exercised through dispatch_wallet_tool.
