//! MCP tool router for `hkask-mcp-wallet` (all 11 D110 tools).

use std::sync::Arc;

use bitcoin::{Amount, OutPoint, ScriptBuf, TxOut};
use hkask_mcp_server::server::{McpToolError, execute_tool};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use crate::approval::ApprovalPort;
use crate::engine::{WalletEngine, WalletError};
use crate::won_settlement::{WonChainSnapshot, parse_row, verify_won_settlement};

hkask_mcp_server::mcp_server!(
    pub struct WalletServer {
        pub engine: Option<Arc<WalletEngine>>,
        pub locked_reason: Option<String>,
        pub approval: Arc<dyn ApprovalPort>,
    } = crate::ontology::annotate
);

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletStatusParams {}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletBalanceParams {}

/// Closed-set payment rail parameter for `hkask-mcp-wallet` tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RailParam {
    Cashu,
    Nwc,
}

impl RailParam {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cashu => "cashu",
            Self::Nwc => "nwc",
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletTransactionsParams {
    /// Optional rail filter: `"cashu"` or `"nwc"`.
    #[serde(default)]
    pub rail: Option<RailParam>,
    /// Optional status filter (e.g. `"settled"`, `"pending"`, `"reconciling"`, `"declined"`).
    #[serde(default)]
    pub status: Option<String>,
    /// Optional Unix timestamp lower bound.
    #[serde(default)]
    pub since: Option<u64>,
    /// Maximum rows to return (default 50, capped at 500).
    #[serde(default)]
    pub limit: Option<usize>,
    /// Pagination offset (default 0).
    #[serde(default)]
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletDecodePaymentParams {
    /// BOLT11 invoice, Lightning Address (`user@domain`), or Cashu token (`cashuA`/`cashuB`).
    pub input: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletReconcileParams {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletCreateInvoiceParams {
    /// Receive rail: `"cashu"` or `"nwc"`.
    pub rail: RailParam,
    /// Exact receive amount in whole satoshis.
    pub amount_sats: u64,
    /// Optional allowlisted Cashu mint URL (defaults to `kask.wallet.default_mint`).
    #[serde(default)]
    pub mint_url: Option<String>,
    /// Optional invoice memo/description.
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletReceiveEcashParams {
    /// Encoded Cashu token (`cashuA...` or `cashuB...`). Mutually exclusive with `mint_url` + `proofs_json`.
    #[serde(default)]
    pub token: Option<String>,
    /// Allowlisted Cashu mint URL for inbound NIP-61 `kind: 9321` nutzap proofs.
    #[serde(default)]
    pub mint_url: Option<String>,
    /// Raw Cashu proof JSON strings from a NIP-61 `kind: 9321` event's `proof` tags.
    #[serde(default)]
    pub proofs_json: Option<Vec<String>>,
    /// Optional Nostr `kind: 9321` event ID for inbound nutzap ledger attribution.
    #[serde(default)]
    pub nostr_event_id: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletWonSettleParams {
    /// WoN Condition of Work content JSON (the content object, not the event).
    pub condition: String,
    /// WoN Commit content JSON (the content object, not the event).
    pub commit: String,
    /// Settlement row: `"satisfied"`, `"rejected"`, or `"timeout"`.
    pub row: String,
    /// Exact settlement transaction hex.
    pub tx_hex: String,
    /// Funding outpoint txid.
    pub funding_txid: String,
    /// Funding outpoint output index.
    pub funding_vout: u32,
    /// Funding output value in satoshis.
    pub funding_value_sats: u64,
    /// Funding output scriptPubKey hex.
    pub funding_script_pubkey_hex: String,
    /// Chain median time past (Unix seconds) for timelock verification.
    pub median_time_past: u32,
    /// Caller-supplied idempotency key.
    pub idempotency_key: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletPayInvoiceParams {
    /// Caller-supplied idempotency key preventing duplicate payments on retry (T8).
    pub idempotency_key: String,
    /// BOLT11 invoice to pay.
    pub bolt11: String,
    /// Payment rail: `"cashu"`. NWC payments are disabled because NIP-47
    /// cannot enforce the approved fee cap before settlement.
    pub rail: RailParam,
    /// Optional allowlisted Cashu mint URL when `rail == "cashu"`.
    #[serde(default)]
    pub mint_url: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletSendEcashParams {
    /// Caller-supplied idempotency key preventing duplicate sends on retry (T8).
    pub idempotency_key: String,
    /// Exact amount to send in whole satoshis.
    pub amount_sats: u64,
    /// Optional allowlisted Cashu mint URL (defaults to `kask.wallet.default_mint`).
    #[serde(default)]
    pub mint_url: Option<String>,
    /// Optional compressed secp256k1 hex public key for NUT-11 P2PK lock.
    #[serde(default)]
    pub p2pk_pubkey: Option<String>,
    /// Optional human-readable token memo.
    #[serde(default)]
    pub memo: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WalletRestoreFromSeedParams {
    /// Optional allowlisted mint URL to restore; omit to restore all allowlisted mints.
    #[serde(default)]
    pub mint_url: Option<String>,
}

fn map_wallet_err(err: WalletError) -> McpToolError {
    match err {
        WalletError::InvalidArgument(msg) => McpToolError::invalid_argument(msg),
        WalletError::PolicyDenied(msg) => McpToolError::permission_denied(msg),
        WalletError::Duplicate(msg) | WalletError::Locked(msg) => {
            McpToolError::failed_precondition(msg)
        }
        WalletError::Approval(crate::approval::ApprovalError::Declined(msg))
        | WalletError::Approval(crate::approval::ApprovalError::PolicyDenied(msg)) => {
            McpToolError::permission_denied(msg)
        }
        WalletError::Approval(crate::approval::ApprovalError::NotConfigured(msg)) => {
            McpToolError::failed_precondition(msg)
        }
        WalletError::Approval(_) => {
            McpToolError::new(hkask_types::McpErrorKind::Unavailable, err.to_string())
        }
        WalletError::Cashu(msg) => McpToolError::internal(msg),
        WalletError::Ledger(e) => McpToolError::internal(e.to_string()),
    }
}

fn map_approval_err(err: crate::approval::ApprovalError) -> McpToolError {
    use crate::approval::ApprovalError;
    match err {
        ApprovalError::Declined(msg) | ApprovalError::PolicyDenied(msg) => {
            McpToolError::permission_denied(msg)
        }
        ApprovalError::NotConfigured(msg) => McpToolError::failed_precondition(msg),
        ApprovalError::InvalidArgument(msg) => McpToolError::invalid_argument(msg),
        other => McpToolError::new(hkask_types::McpErrorKind::Unavailable, other.to_string()),
    }
}

impl WalletServer {
    fn require_engine(&self) -> Result<&Arc<WalletEngine>, McpToolError> {
        self.engine.as_ref().ok_or_else(|| {
            McpToolError::failed_precondition(self.locked_reason.clone().unwrap_or_else(|| {
                "wallet is locked; configure in Settings > Kask > Wallet".to_string()
            }))
        })
    }
}

#[tool_router(router = wallet_router, vis = "pub")]
impl WalletServer {
    #[tool(
        description = "Report wallet network, mainnet gate, configured mints/NWC label, spending caps, DB unlock state, and count of pending items needing reconciliation."
    )]
    pub async fn wallet_status(
        &self,
        Parameters(_params): Parameters<WalletStatusParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_status", async {
            let report = match &self.engine {
                Some(engine) => engine.status().map_err(map_wallet_err)?,
                None => {
                    let cfg = crate::config::WalletConfig::from_env();
                    crate::engine::StatusReport {
                        network: cfg.network.as_str().to_string(),
                        mainnet_enabled: cfg.mainnet_enabled,
                        db_unlocked: false,
                        per_tx_cap_sats: cfg.per_tx_cap_sats,
                        daily_cap_sats: cfg.daily_cap_sats,
                        max_fee_sats: cfg.max_fee_sats,
                        allowed_mints: cfg.allowed_mints,
                        default_mint: cfg.default_mint,
                        nwc_label: cfg.nwc_label,
                        pending_reconciliation_count: 0,
                        p2pk_pubkey: None,
                        p2pk_xonly_pubkey: None,
                    }
                }
            };
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Report per-mint Cashu balances (confirmed, pending, reserved) and NWC Lightning balance when configured."
    )]
    pub async fn wallet_balance(
        &self,
        Parameters(_params): Parameters<WalletBalanceParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_balance", async {
            let engine = self.require_engine()?;
            let report = engine.balance().await.map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "List paginated local wallet audit ledger entries filtered by rail, status, or timestamp. Never emits raw tokens or secrets."
    )]
    pub async fn wallet_transactions(
        &self,
        Parameters(params): Parameters<WalletTransactionsParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_transactions", async {
            let engine = self.require_engine()?;
            let rows = engine
                .transactions(
                    params.rail.map(RailParam::as_str),
                    params.status.as_deref(),
                    params.since,
                    params.limit,
                    params.offset,
                )
                .map_err(map_wallet_err)?;
            Ok(json!({ "transactions": rows, "count": rows.len() }))
        })
        .await
    }

    #[tool(
        description = "Decode a BOLT11 invoice, Lightning Address, or Cashu token locally without contacting any network service."
    )]
    pub async fn wallet_decode_payment(
        &self,
        Parameters(params): Parameters<WalletDecodePaymentParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_decode_payment", async {
            let report =
                crate::engine::decode_payment_input(&params.input).map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Run NUT-07 proof state checks, incomplete saga recovery, and paid mint-quote issuance across allowlisted mints."
    )]
    pub async fn wallet_reconcile(
        &self,
        Parameters(_params): Parameters<WalletReconcileParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_reconcile", async {
            let engine = self.require_engine()?;
            let report = engine.reconcile().await.map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Create a BOLT11 receive invoice via Cashu NUT-04 mint quote (allowlisted mint) or NWC make_invoice."
    )]
    pub async fn wallet_create_invoice(
        &self,
        Parameters(params): Parameters<WalletCreateInvoiceParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_create_invoice", async {
            let engine = self.require_engine()?;
            let report = engine
                .create_invoice(
                    params.rail.as_str(),
                    params.amount_sats,
                    params.mint_url.as_deref(),
                    params.description,
                )
                .await
                .map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Validate an encoded Cashu token (or inbound NIP-61 kind:9321 nutzap mint_url + proofs_json) against the mint allowlist, verify DLEQ (NUT-12), swap proofs (including NUT-11 P2PK redemption), and persist fresh proofs."
    )]
    pub async fn wallet_receive_ecash(
        &self,
        Parameters(params): Parameters<WalletReceiveEcashParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_receive_ecash", async {
            let engine = self.require_engine()?;
            let report = match (params.token, params.mint_url, params.proofs_json) {
                (Some(token), None, None) => {
                    engine.receive_ecash(&token).await.map_err(map_wallet_err)?
                }
                (None, Some(mint_url), Some(proofs_json)) => engine
                    .receive_nutzap_proofs(
                        &mint_url,
                        &proofs_json,
                        params.nostr_event_id.as_deref(),
                    )
                    .await
                    .map_err(map_wallet_err)?,
                _ => {
                    return Err(McpToolError::invalid_argument(
                        "provide either `token` OR both `mint_url` and `proofs_json` (mutually exclusive)",
                    ));
                }
            };
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Pay a BOLT11 invoice via Cashu NUT-05 melt (with NUT-08 fee change). NWC payments are disabled because NIP-47 cannot enforce the approved fee cap before settlement. Requires mandatory native editor approval and an idempotency_key."
    )]
    pub async fn wallet_pay_invoice(
        &self,
        Parameters(params): Parameters<WalletPayInvoiceParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_pay_invoice", async {
            let engine = self.require_engine()?;
            let report = engine
                .pay_invoice(
                    &params.idempotency_key,
                    &params.bolt11,
                    params.rail.as_str(),
                    params.mint_url.as_deref(),
                )
                .await
                .map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Create a Cashu ecash token (optionally P2PK-locked via NUT-11). Requires mandatory native editor approval and an idempotency_key."
    )]
    pub async fn wallet_send_ecash(
        &self,
        Parameters(params): Parameters<WalletSendEcashParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_send_ecash", async {
            let engine = self.require_engine()?;
            let report = engine
                .send_ecash(
                    &params.idempotency_key,
                    params.amount_sats,
                    params.mint_url.as_deref(),
                    params.p2pk_pubkey.as_deref(),
                    params.memo,
                )
                .await
                .map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Run NUT-09 / NUT-13 deterministic seed restore across allowlisted mints after explicit native operator confirmation."
    )]
    pub async fn wallet_restore_from_seed(
        &self,
        Parameters(params): Parameters<WalletRestoreFromSeedParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_restore_from_seed", async {
            let engine = self.require_engine()?;
            let report = engine
                .restore_from_seed(params.mint_url.as_deref())
                .await
                .map_err(map_wallet_err)?;
            serde_json::to_value(report).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }

    #[tool(
        description = "Verify a WoN settlement transaction against its Condition and Commit and request mandatory native editor approval. Does not sign or broadcast."
    )]
    pub async fn wallet_won_settle(
        &self,
        Parameters(params): Parameters<WalletWonSettleParams>,
    ) -> Result<String, McpToolError> {
        execute_tool(self, "wallet_won_settle", async {
            let condition: hkask_won::Condition = serde_json::from_str(&params.condition)
                .map_err(|error| McpToolError::invalid_argument(format!("condition: {error}")))?;
            let commit: hkask_won::Commit = serde_json::from_str(&params.commit)
                .map_err(|error| McpToolError::invalid_argument(format!("commit: {error}")))?;
            let row = parse_row(&params.row).ok_or_else(|| {
                McpToolError::invalid_argument("row must be satisfied, rejected, or timeout")
            })?;
            let tx_bytes = hex::decode(&params.tx_hex)
                .map_err(|error| McpToolError::invalid_argument(format!("tx_hex: {error}")))?;
            let tx = bitcoin::consensus::encode::deserialize(&tx_bytes)
                .map_err(|error| McpToolError::invalid_argument(format!("tx_hex: {error}")))?;
            let txid = params.funding_txid.parse().map_err(|error| {
                McpToolError::invalid_argument(format!("funding_txid: {error}"))
            })?;
            let script_bytes = hex::decode(&params.funding_script_pubkey_hex).map_err(|error| {
                McpToolError::invalid_argument(format!("funding_script_pubkey_hex: {error}"))
            })?;
            let chain = WonChainSnapshot {
                outpoint: OutPoint {
                    txid,
                    vout: params.funding_vout,
                },
                txout: TxOut {
                    value: Amount::from_sat(params.funding_value_sats),
                    script_pubkey: ScriptBuf::from_bytes(script_bytes),
                },
                median_time_past: params.median_time_past,
            };
            let proposal = verify_won_settlement(&condition, &commit, row, &tx, &chain)
                .map_err(|error| McpToolError::invalid_argument(error.to_string()))?;
            let approval = crate::won_settlement::approve_won_settlement(
                self.approval.as_ref(),
                &proposal,
                params.idempotency_key,
            )
            .await
            .map_err(map_approval_err)?;
            serde_json::to_value(approval).map_err(|e| McpToolError::internal(e.to_string()))
        })
        .await
    }
}

#[tool_handler(router = Self::wallet_router())]
impl rmcp::ServerHandler for WalletServer {
    fn get_info(&self) -> rmcp::model::ServerConfig {
        rmcp::model::ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "hkask-mcp-wallet",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(
            "All spending operations (wallet_pay_invoice, wallet_send_ecash, wallet_restore_from_seed, wallet_won_settle) require mandatory native operator confirmation in Zed. Use wallet_decode_payment first to inspect invoices or tokens before proposing any spend.",
        )
    }
}
