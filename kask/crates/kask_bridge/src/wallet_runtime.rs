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

/// Invalidate the editor-hosted wallet engine after a seed/passphrase change.
pub fn invalidate_wallet_runtime() {
    WALLET_GENERATION.fetch_add(1, Ordering::SeqCst);
}

pub(crate) struct WalletToolRequest {
    pub(crate) tool_name: String,
    pub(crate) arguments: Value,
    pub(crate) reply: oneshot::Sender<Result<Value, InferenceErrorPayload>>,
}

struct EditorApprovalPort {
    wallet_approval_tx: mpsc::Sender<WalletApprovalRequest>,
    grant: String,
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
            Ok(Ok(WalletApprovalResponse::SpendApproved(approval))) => Ok(approval),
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
        }
    }

    fn editor_approval(&self) -> Arc<dyn ApprovalPort> {
        Arc::new(EditorApprovalPort {
            wallet_approval_tx: self.wallet_approval_tx.clone(),
            grant: self.grant.clone(),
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
                let server = self.locked_server(error.message);
                self.server = Some(server.clone());
                return server;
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
                let server = self.locked_server(error.message);
                self.server = Some(server.clone());
                return server;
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
            Ok(value) => value,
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
        let config = WalletConfig {
            network: wallet_settings.wallet_network(),
            mainnet_enabled: wallet_settings.mainnet_enabled,
            per_tx_cap_sats: wallet_settings.per_tx_cap_sats,
            daily_cap_sats: wallet_settings.daily_cap_sats,
            max_fee_sats: wallet_settings.max_fee_sats,
            allowed_mints: wallet_settings.allowed_mints.clone(),
            default_mint: wallet_settings.default_mint.clone(),
            nwc_label: wallet_settings.nwc_label.clone(),
            db_path: default_db_path(),
        };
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
        let server = match opened {
            Ok(Ok(engine)) => Arc::new(WalletServer::new(
                WebID::new(),
                Some(Arc::new(engine.with_approval_key(
                    crate::wallet_approval::session_approval_hmac_key(),
                ))),
                None,
                approval,
                None,
            )),
            Ok(Err(error)) => {
                self.locked_server(format!("wallet engine failed to unlock: {error}"))
            }
            Err(error) => self.locked_server(format!("wallet engine task failed: {error}")),
        };
        self.server = Some(server.clone());
        server
    }

    pub(crate) async fn handle(&mut self, request: WalletToolRequest, cx: &mut AsyncApp) {
        let server = self.ensure_server(cx).await;
        let tool_name = request.tool_name.clone();
        let arguments = request.arguments;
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
        let detail = match required_wallet_authority(&tool_name) {
            Some(authority) => format!(
                "wallet tool `{tool_name}` requires the parent-granted {authority} authority"
            ),
            None => format!("unknown wallet tool `{tool_name}`"),
        };
        return InferenceOutcome::Error {
            error: approval_error("Auth", detail),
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
