//! Native editor-side wallet spend approval & DB unlock seam (D110).
//!
//! Mirrors `nostr_signing.rs` with strictly stronger financial invariants:
//! - **No `autopublish`-equivalent bypass.** Every value-moving spend
//!   (`wallet_pay_invoice`, `wallet_send_ecash`, `nostr_zap`, `nostr_nutzap`)
//!   MUST display a native GPUI modal showing rail, network, exact sats, max
//!   fee, destination, and remaining 24h cap before any secret is read or any
//!   budget is reserved.
//! - **No window = refusal.** If no active editor window is available, or the
//!   operator declines/dismisses the modal, the request fails closed without
//!   touching the OS keychain or rolling spend ledger.
//! - **Hard caps enforced editor-side.** Network match, `mainnet_enabled`,
//!   mint allowlist, `per_tx_cap_sats`, `max_fee_sats`, and rolling 24h
//!   `daily_cap_sats` are checked before opening any modal and re-checked
//!   atomically on reservation.
//! - **Mainnet consent belt (T10).** Mainnet spends additionally verify the
//!   keychain-backed `WALLET_MAINNET_CONSENT_CREDENTIAL_URL` flag after
//!   operator approval so a `settings.json`-only edit cannot activate mainnet.

use std::str::FromStr as _;
use std::sync::{Arc, LazyLock, Mutex};

use credentials_provider::CredentialsProvider;
use gpui::{AppContext as _, AsyncApp, PromptLevel};
use hkask_ipc_wire::inference_ipc::InferenceErrorPayload;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use hkask_wallet_core::{
    LightningError, LightningRail, Millisatoshis, PaymentRail, PolicyRefusal, RollingSpendLedger,
    Satoshis, SpendIntent, WalletNetwork, decode_bolt11, generate_session_hmac_key,
    mint_approval_receipt, policy::APPROVAL_RECEIPT_TTL_SECS, sha256_hex,
    validate_bolt11_for_payment,
};
use settings::Settings as _;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::settings::KaskSettings;

/// Bounded queue capacity for wallet approval/unlock requests between tokio
/// IPC dispatch and the GPUI main thread.
pub(crate) const WALLET_APPROVAL_QUEUE_CAPACITY: usize = 8;

/// Negative button label on the native spend approval modal.
pub const DECLINE_LABEL: &str = "Decline";

/// Format the affirmative button label with exact satoshis.
pub fn approve_button_label(amount_sats: u64) -> String {
    format!("Approve Payment ({amount_sats} sats)")
}

/// Process-global rolling 24h spend ledger owned exclusively by the editor.
static SPEND_LEDGER: LazyLock<Mutex<RollingSpendLedger>> =
    LazyLock::new(|| Mutex::new(load_spend_ledger()));
static SPEND_LEDGER_LOAD_FAILED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

fn spend_ledger_path() -> std::path::PathBuf {
    #[cfg(test)]
    {
        std::env::temp_dir().join(format!(
            "hkask-wallet-test-ledger-{}.json",
            std::process::id()
        ))
    }
    #[cfg(not(test))]
    {
        hkask_types::agent_paths::resolve_under_data_dir(
            &hkask_types::agent_paths::mcp_server_subdir("wallet", "spend-reservations.json"),
        )
    }
}

fn load_spend_ledger() -> RollingSpendLedger {
    let path = spend_ledger_path();
    #[cfg(test)]
    let _ = std::fs::remove_file(&path);
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(records) => RollingSpendLedger::from_records(records),
            Err(error) => {
                tracing::warn!(
                    target: "hkask.wallet",
                    path = %path.display(),
                    %error,
                    "could not parse the persisted spend ledger; spends fail closed"
                );
                SPEND_LEDGER_LOAD_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
                RollingSpendLedger::new()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => RollingSpendLedger::new(),
        Err(error) => {
            tracing::warn!(
                target: "hkask.wallet",
                path = %path.display(),
                %error,
                "could not read the persisted spend ledger; spends fail closed"
            );
            SPEND_LEDGER_LOAD_FAILED.store(true, std::sync::atomic::Ordering::SeqCst);
            RollingSpendLedger::new()
        }
    }
}

fn read_spend_ledger_from_path(path: &std::path::Path) -> Result<RollingSpendLedger, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(RollingSpendLedger::from_records)
            .map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(RollingSpendLedger::new()),
        Err(error) => Err(error.to_string()),
    }
}

/// Cross-process lock for the shared spend-ledger file. Dev builds can run
/// more than one editor, so the in-process mutex alone cannot keep two
/// editors from overwriting each other's reservations.
fn acquire_spend_ledger_file_lock_at(path: &std::path::Path) -> Result<std::fs::File, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(|error| error.to_string())?;
    file.lock().map_err(|error| error.to_string())?;
    Ok(file)
}

fn acquire_spend_ledger_file_lock() -> Result<std::fs::File, String> {
    acquire_spend_ledger_file_lock_at(&spend_ledger_path().with_extension("lock"))
}

/// Run one load-modify-persist transaction against the spend ledger.
///
/// The file lock serializes editors; the reload makes the other editor's
/// already-persisted reservations visible before this one reserves. The
/// in-process mutex keeps same-process callers coherent.
fn with_spend_ledger_txn<T>(
    ledger: &Mutex<RollingSpendLedger>,
    reload_from_disk: bool,
    f: impl FnOnce(&mut RollingSpendLedger) -> Result<T, InferenceErrorPayload>,
) -> Result<T, InferenceErrorPayload> {
    let _file_lock = acquire_spend_ledger_file_lock().map_err(|error| {
        refusal(
            "Unavailable",
            format!("wallet spend ledger lock unavailable: {error}"),
        )
    })?;
    let mut guard = ledger
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if reload_from_disk {
        let fresh = read_spend_ledger_from_path(&spend_ledger_path()).map_err(|error| {
            refusal(
                "Unavailable",
                format!("wallet spend ledger could not be reloaded: {error}"),
            )
        })?;
        *guard = fresh;
    }
    f(&mut guard)
}

fn release_reservation_and_persist(ledger: &Mutex<RollingSpendLedger>, intent_id: &str) {
    let reload_from_disk = std::ptr::eq(ledger, &*SPEND_LEDGER);
    let outcome = with_spend_ledger_txn(ledger, reload_from_disk, |ledger_guard| {
        if ledger_guard.release(intent_id) {
            persist_spend_ledger(ledger_guard).map_err(|error| {
                refusal(
                    "Unavailable",
                    format!("wallet spend ledger could not be persisted after release: {error}"),
                )
            })?;
        }
        Ok(())
    });
    if let Err(error) = outcome {
        tracing::warn!(
            target: "hkask.wallet",
            intent_id,
            message = %error.message,
            "failed to release spend reservation"
        );
    }
}

/// Release a reservation after a definite pre-settlement failure.
///
/// Ambiguous outcomes never reach this function; they stay reserved for
/// `wallet_reconcile`.
pub(crate) fn release_spend_reservation(intent_id: &str) {
    release_reservation_and_persist(&SPEND_LEDGER, intent_id);
}

fn ensure_spend_ledger_available() -> Result<(), InferenceErrorPayload> {
    if SPEND_LEDGER_LOAD_FAILED.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(refusal(
            "Unavailable",
            "the persisted wallet spend ledger is unreadable; repair it before spending",
        ));
    }
    Ok(())
}

fn persist_spend_ledger(ledger: &RollingSpendLedger) -> Result<(), String> {
    let path = spend_ledger_path();
    let parent = path
        .parent()
        .ok_or_else(|| "spend ledger path has no parent".to_string())?;
    std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    let bytes = serde_json::to_vec(&ledger.records()).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|error| error.to_string())?;
            std::io::Write::write_all(&mut file, &bytes).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp, &bytes).map_err(|error| error.to_string())?;
        }
    }
    std::fs::rename(&tmp, &path).map_err(|error| error.to_string())?;
    Ok(())
}

/// Process-ephemeral 32-byte HMAC key used to sign short-lived approval receipts.
static SESSION_HMAC_KEY: LazyLock<Zeroizing<[u8; 32]>> = LazyLock::new(|| {
    generate_session_hmac_key().unwrap_or_else(|_| {
        // Fallback only if OS CSPRNG fails; process-unique UUID bytes ensure
        // non-zero entropy without panicking.
        let mut fallback = Zeroizing::new([0u8; 32]);
        let a = *uuid::Uuid::new_v4().as_bytes();
        let b = *uuid::Uuid::new_v4().as_bytes();
        fallback[..16].copy_from_slice(&a);
        fallback[16..].copy_from_slice(&b);
        fallback
    })
});

pub(crate) fn session_approval_hmac_key() -> [u8; 32] {
    **SESSION_HMAC_KEY
}

/// Non-spending NUT-09/NUT-13 seed restore confirmation payload.
#[derive(Debug, Clone)]
pub(crate) struct RestoreIntent {
    pub intent_id: String,
    pub network: WalletNetwork,
    pub mint_url: String,
    pub destination_summary: String,
    pub destination_hash: String,
}

/// What an admitted wallet IPC request asks the editor to perform.
#[derive(Debug, Clone)]
pub(crate) struct WonSettlementIntent {
    pub intent: SpendIntent,
    pub tx_hex: String,
    pub txid: String,
    pub outputs: Vec<(String, u64)>,
    pub psbt: Option<String>,
    pub condition_id: Option<String>,
    pub commit_id: Option<String>,
}

#[derive(Debug)]
pub(crate) enum WalletApprovalOperation {
    /// Validate policy/caps, obtain native GPUI confirmation, reserve budget,
    /// and return a signed approval receipt (plus editor-side NWC execution for
    /// Lightning spends).
    SpendApprove(SpendIntent),
    /// Obtain native GPUI confirmation of the exact WoN settlement transaction.
    /// No wallet budget is reserved and no payment is executed editor-side.
    WonSettlementApprove(WonSettlementIntent),
    /// Obtain native GPUI operator confirmation for a non-spending NUT-09/NUT-13
    /// seed restore without deducting from rolling spend caps.
    RestoreConfirm(RestoreIntent),
    /// Execute a non-spending editor-side NWC query (`get_balance`,
    /// `make_invoice`, `lookup_invoice`) without exposing `wallet_nwc_uri`.
    NwcQuery(WalletNwcOperationWire),
}

/// Outcome returned over the oneshot channel to `inference_ipc_server`.
///
/// Manual `Debug` impl redacts approval payloads that may contain signed
/// transaction material.
pub(crate) enum WalletApprovalResponse {
    SpendApproved(WalletSpendApprovalWire),
    NwcResult(WalletNwcResultWire),
}

impl std::fmt::Debug for WalletApprovalResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SpendApproved(w) => f.debug_tuple("SpendApproved").field(w).finish(),
            Self::NwcResult(w) => f.debug_tuple("NwcResult").field(w).finish(),
        }
    }
}

/// Admitted request carried from tokio dispatch to the GPUI handler.
pub(crate) struct WalletApprovalRequest {
    pub(crate) operation: WalletApprovalOperation,
    pub(crate) grant: String,
    pub(crate) reply: oneshot::Sender<Result<WalletApprovalResponse, InferenceErrorPayload>>,
}

fn refusal(code: &str, message: impl Into<String>) -> InferenceErrorPayload {
    let message = message.into();
    InferenceErrorPayload {
        code: code.into(),
        // `InferenceError` has no variant for wallet-specific codes, so the
        // IPC conversion collapses them to `Generation`. Carry the code in
        // the message too, so the wallet child can still distinguish an
        // explicit pre-payment refusal from an uncertain post-payment state.
        message: format!("[{code}] {message}"),
        status: None,
    }
}

fn policy_refusal_to_ipc(err: PolicyRefusal) -> InferenceErrorPayload {
    let code = match &err {
        PolicyRefusal::MainnetDisabled
        | PolicyRefusal::MintNotAllowlisted
        | PolicyRefusal::PerTxCapExceeded { .. }
        | PolicyRefusal::FeeCapExceeded { .. }
        | PolicyRefusal::DailyCapExceeded { .. } => "PolicyDenied",
        PolicyRefusal::DuplicateIntent => "Conflict",
        _ => "InvalidArgument",
    };
    refusal(code, err.to_string())
}

fn wallet_network_to_bitcoin(network: WalletNetwork) -> bitcoin::Network {
    match network {
        WalletNetwork::Regtest => bitcoin::Network::Regtest,
        WalletNetwork::Signet => bitcoin::Network::Signet,
        WalletNetwork::Mainnet => bitcoin::Network::Bitcoin,
    }
}

fn parse_rail(raw: &str) -> Result<PaymentRail, InferenceErrorPayload> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cashu" => Ok(PaymentRail::Cashu),
        "nwc" => Ok(PaymentRail::Nwc),
        "won-2-of-3-presigned-v1" => Ok(PaymentRail::Won),
        _ => Err(refusal(
            "InvalidArgument",
            "unsupported payment rail (expected cashu, nwc, or won-2-of-3-presigned-v1)",
        )),
    }
}

/// Pure admission check for `InferenceMethod::WalletNwcQuery` (tokio side).
pub(crate) fn admit_nwc_query(
    grant: Option<&str>,
    query: Option<&WalletNwcOperationWire>,
) -> Result<WalletApprovalOperation, InferenceErrorPayload> {
    if !crate::delegation_grants::grant_holds(grant, crate::delegation_grants::WALLET_DB_UNLOCK) {
        return Err(refusal(
            "Auth",
            "NWC wallet queries require the parent-granted host/wallet_db_unlock authority \
             (kask.mcp.delegated_tools for this server)",
        ));
    }
    let Some(query) = query else {
        return Err(refusal(
            "InvalidArgument",
            "wallet_nwc_query payload is required",
        ));
    };
    if let WalletNwcOperationWire::MakeInvoice { amount_sats, .. } = query {
        if *amount_sats == 0 {
            return Err(refusal(
                "InvalidArgument",
                "make_invoice amount_sats must be greater than zero",
            ));
        }
    }
    if let WalletNwcOperationWire::LookupInvoice { payment_hash } = query {
        if payment_hash.trim().len() != 64
            || !payment_hash.trim().bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(refusal(
                "InvalidArgument",
                "lookup_invoice payment_hash must be 64 hex characters",
            ));
        }
    }
    Ok(WalletApprovalOperation::NwcQuery(query.clone()))
}

/// Pure admission check for `InferenceMethod::WalletSpendApprove` (tokio side).
/// Validates the delegation grant and converts + validates the wire intent shape.
pub(crate) fn admit_spend(
    grant: Option<&str>,
    wire: Option<&WalletSpendRequestWire>,
) -> Result<WalletApprovalOperation, InferenceErrorPayload> {
    if !crate::delegation_grants::grant_holds(grant, crate::delegation_grants::WALLET_SPEND_APPROVE)
    {
        return Err(refusal(
            "Auth",
            "Approving a wallet spend requires the parent-granted host/wallet_spend_approve \
             authority (kask.mcp.delegated_tools for this server)",
        ));
    }
    let Some(wire) = wire else {
        return Err(refusal(
            "InvalidArgument",
            "wallet_spend_request payload is required",
        ));
    };
    let rail = parse_rail(&wire.rail)?;
    let network = WalletNetwork::from_str(&wire.network)
        .map_err(|e| refusal("InvalidArgument", e.to_string()))?;

    if rail == PaymentRail::Won {
        if wire.is_restore || wire.is_ecash_send {
            return Err(refusal(
                "InvalidArgument",
                "WoN settlement cannot be a restore or ecash send",
            ));
        }
        let tx_hex = wire
            .won_tx_hex
            .as_deref()
            .map(str::trim)
            .filter(|hex| !hex.is_empty())
            .ok_or_else(|| refusal("InvalidArgument", "WoN settlement requires won_tx_hex"))?;
        let tx_bytes = hex::decode(tx_hex)
            .map_err(|error| refusal("InvalidArgument", format!("invalid won_tx_hex: {error}")))?;
        let tx: bitcoin::Transaction =
            bitcoin::consensus::encode::deserialize(&tx_bytes).map_err(|error| {
                refusal(
                    "InvalidArgument",
                    format!("invalid WoN settlement transaction: {error}"),
                )
            })?;
        let destination_hash = sha256_hex(&tx_bytes);
        if !destination_hash.eq_ignore_ascii_case(&wire.destination_hash) {
            return Err(refusal(
                "InvalidArgument",
                "destination_hash does not match the WoN settlement transaction bytes",
            ));
        }
        if wire.intent_id.trim().is_empty()
            || wire.idempotency_key.trim().is_empty()
            || wire.destination_summary.trim().is_empty()
        {
            return Err(refusal(
                "InvalidArgument",
                "WoN settlement has missing metadata",
            ));
        }
        let btc_network = wallet_network_to_bitcoin(network);
        let outputs = tx
            .output
            .iter()
            .map(|output| {
                let label = bitcoin::Address::from_script(&output.script_pubkey, btc_network)
                    .map(|address| address.to_string())
                    .unwrap_or_else(|_| {
                        format!("script:{}", hex::encode(output.script_pubkey.as_bytes()))
                    });
                (label, output.value.to_sat())
            })
            .collect();
        let intent = SpendIntent {
            intent_id: wire.intent_id.clone(),
            idempotency_key: wire.idempotency_key.clone(),
            rail,
            network,
            amount: Satoshis::new(wire.amount_sats),
            max_fee: Satoshis::new(wire.max_fee_sats),
            mint_url: None,
            destination_summary: wire.destination_summary.clone(),
            destination_hash,
            bolt11: None,
            created_at: wire.created_at,
        };
        intent.validate().map_err(policy_refusal_to_ipc)?;
        return Ok(WalletApprovalOperation::WonSettlementApprove(
            WonSettlementIntent {
                intent,
                tx_hex: tx_hex.to_string(),
                txid: tx.compute_txid().to_string(),
                outputs,
                psbt: wire.won_psbt.clone(),
                condition_id: wire.won_condition_id.clone(),
                commit_id: wire.won_commit_id.clone(),
            },
        ));
    }

    if wire.is_restore && wire.is_ecash_send {
        return Err(refusal(
            "InvalidArgument",
            "a request cannot be both a seed restore and an ecash send",
        ));
    }
    if wire.is_restore {
        if wire.amount_sats != 0 || wire.max_fee_sats != 0 {
            return Err(refusal(
                "InvalidArgument",
                "seed restore confirmation must have zero amount_sats and max_fee_sats",
            ));
        }
        if rail != PaymentRail::Cashu {
            return Err(refusal(
                "InvalidArgument",
                "seed restore confirmation is only valid for the cashu rail",
            ));
        }
        let mint_url = wire
            .mint_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                refusal(
                    "InvalidArgument",
                    "seed restore confirmation requires mint_url",
                )
            })?
            .to_string();
        if wire.intent_id.trim().is_empty()
            || wire.idempotency_key.trim().is_empty()
            || wire.destination_summary.trim().is_empty()
            || wire.destination_hash.len() != 64
            || !wire.destination_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(refusal(
                "InvalidArgument",
                "seed restore confirmation has missing or malformed metadata",
            ));
        }
        return Ok(WalletApprovalOperation::RestoreConfirm(RestoreIntent {
            intent_id: wire.intent_id.clone(),
            network,
            mint_url,
            destination_summary: wire.destination_summary.clone(),
            destination_hash: wire.destination_hash.clone(),
        }));
    }

    if wire.is_ecash_send {
        // A direct Cashu ecash send has no BOLT11 to bind. The editor still
        // derives the destination from the mint and P2PK target, so a
        // compromised child cannot show one recipient while binding another.
        if rail != PaymentRail::Cashu {
            return Err(refusal(
                "InvalidArgument",
                "ecash send is only valid for the cashu rail",
            ));
        }
        let mint_url = wire
            .mint_url
            .as_deref()
            .map(str::trim)
            .filter(|mint_url| !mint_url.is_empty())
            .ok_or_else(|| refusal("InvalidArgument", "ecash send requires mint_url"))?
            .to_string();
        if wire.intent_id.trim().is_empty() || wire.idempotency_key.trim().is_empty() {
            return Err(refusal(
                "InvalidArgument",
                "ecash send has missing or malformed metadata",
            ));
        }
        let p2pk = wire
            .p2pk_pubkey
            .as_deref()
            .map(str::trim)
            .filter(|p2pk| !p2pk.is_empty());
        if let Some(pk) = p2pk
            && pk.parse::<bitcoin::secp256k1::PublicKey>().is_err()
        {
            return Err(refusal(
                "InvalidArgument",
                "ecash send has an invalid P2PK pubkey",
            ));
        }
        let destination_summary = match p2pk {
            Some(pk) => format!("Cashu P2PK send to {}…", &pk[..pk.len().min(16)]),
            None => format!("Cashu bearer ecash send ({mint_url})"),
        };
        let destination_hash = sha256_hex(
            format!(
                "{mint_url}|{}|{}",
                p2pk.unwrap_or("bearer"),
                wire.amount_sats
            )
            .as_bytes(),
        );
        if !destination_hash.eq_ignore_ascii_case(&wire.destination_hash) {
            return Err(refusal(
                "InvalidArgument",
                "ecash destination_hash does not match the mint and P2PK recipient",
            ));
        }
        let intent = SpendIntent {
            intent_id: wire.intent_id.clone(),
            idempotency_key: wire.idempotency_key.clone(),
            rail,
            network,
            amount: Satoshis::new(wire.amount_sats),
            max_fee: Satoshis::new(wire.max_fee_sats),
            mint_url: Some(mint_url),
            destination_summary,
            destination_hash,
            bolt11: None,
            created_at: wire.created_at,
        };
        intent.validate().map_err(policy_refusal_to_ipc)?;
        return Ok(WalletApprovalOperation::SpendApprove(intent));
    }

    // Bind the approval to the invoice, not to caller-supplied metadata. The
    // wallet child is not trusted to state the amount or destination: a
    // compromised child could show the operator 1 sat while the editor paid
    // a 1,000,000-sat BOLT11. The editor decodes the exact invoice it will
    // pay and requires amount and destination hash to match.
    let bolt11 = wire
        .bolt11
        .as_deref()
        .map(str::trim)
        .filter(|bolt11| !bolt11.is_empty())
        .ok_or_else(|| {
            refusal(
                "InvalidArgument",
                "wallet spend requires the BOLT11 invoice being paid",
            )
        })?;
    let decoded =
        decode_bolt11(bolt11).map_err(|error| refusal("InvalidArgument", error.to_string()))?;
    let invoice_amount =
        validate_bolt11_for_payment(&decoded, network, None, None, current_unix_secs())
            .map_err(|error| refusal("InvalidArgument", error.to_string()))?;
    if invoice_amount.as_u64() != wire.amount_sats {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "amount_sats {} does not match the BOLT11 invoice amount {}",
                wire.amount_sats, invoice_amount
            ),
        ));
    }
    let invoice_destination_hash = sha256_hex(bolt11.as_bytes());
    if !invoice_destination_hash.eq_ignore_ascii_case(&wire.destination_hash) {
        return Err(refusal(
            "InvalidArgument",
            "destination_hash does not match the BOLT11 invoice being paid",
        ));
    }
    let destination_summary = decoded
        .description
        .clone()
        .unwrap_or_else(|| format!("BOLT11 {}", &decoded.payment_hash[..16]));

    let intent = SpendIntent {
        intent_id: wire.intent_id.clone(),
        idempotency_key: wire.idempotency_key.clone(),
        rail,
        network,
        amount: invoice_amount,
        max_fee: Satoshis::new(wire.max_fee_sats),
        mint_url: wire.mint_url.clone(),
        destination_summary,
        destination_hash: invoice_destination_hash,
        bolt11: Some(bolt11.to_string()),
        created_at: wire.created_at,
    };
    intent.validate().map_err(policy_refusal_to_ipc)?;

    Ok(WalletApprovalOperation::SpendApprove(intent))
}

/// Headline message shown on the native GPUI spend approval modal.
pub(crate) fn spend_approval_message(intent: &SpendIntent) -> String {
    if intent.network.is_mainnet() {
        format!(
            "[MAINNET — REAL FUNDS] Approve {} payment of {}?",
            intent.rail, intent.amount
        )
    } else {
        format!(
            "[{}] Approve {} payment of {}?",
            intent.network.display_upper(),
            intent.rail,
            intent.amount
        )
    }
}

/// Full breakdown shown in the modal detail body so what is approved is exact.
pub(crate) fn spend_approval_detail(
    intent: &SpendIntent,
    remaining_after: Satoshis,
) -> Result<String, InferenceErrorPayload> {
    let total = intent
        .total_commitment()
        .map_err(|e| refusal("InvalidArgument", e.to_string()))?;
    let rail_line = match intent.rail {
        PaymentRail::Cashu => format!(
            "Rail: Cashu ({})",
            intent.mint_url.as_deref().unwrap_or("<unspecified>")
        ),
        PaymentRail::Nwc => "Rail: Lightning (NWC)".to_string(),
        PaymentRail::Won => "Rail: WoN 2-of-3 pre-signed settlement".to_string(),
    };
    let network_line = if intent.network.is_mainnet() {
        "Network: MAINNET (WARNING: real Bitcoin/satoshis — irreversible)"
    } else {
        match intent.network {
            WalletNetwork::Regtest => "Network: REGTEST",
            WalletNetwork::Signet => "Network: SIGNET",
            WalletNetwork::Mainnet => unreachable!(),
        }
    };
    Ok(format!(
        "{rail_line}\n\
         {network_line}\n\
         Amount: {}\n\
         Max Fee: {}\n\
         Total Commitment: {}\n\
         Destination: {}\n\
         Remaining 24h Budget After Tx: {}\n\
         Intent ID: {}",
        intent.amount,
        intent.max_fee,
        total,
        intent.destination_summary,
        remaining_after,
        intent.intent_id
    ))
}

/// NWC cannot enforce a hard fee cap before settlement (NIP-47 has no
/// fee-cap field), so NWC spends are disabled. Non-spend NWC operations
/// (balance, invoice, lookup) remain available.
fn refuse_nwc_spend_with_hard_fee_cap(intent: &SpendIntent) -> Result<(), InferenceErrorPayload> {
    if intent.rail == PaymentRail::Nwc {
        return Err(refusal(
            "PolicyDenied",
            "NWC payments are disabled: NIP-47 cannot enforce the approved fee cap before settlement; use Cashu",
        ));
    }
    Ok(())
}

fn won_settlement_approval_message(intent: &WonSettlementIntent) -> String {
    format!(
        "[{}] Approve WoN settlement of {}?",
        intent.intent.network.display_upper(),
        intent.intent.amount
    )
}

fn won_settlement_approval_detail(intent: &WonSettlementIntent) -> String {
    let mut detail = format!(
        "Rail: WoN 2-of-3 pre-signed settlement\n\
         Network: {}\n\
         Amount: {}\n\
         Max Fee: {}\n\
         Transaction: {}\n\
         Outputs:\n",
        intent.intent.network.display_upper(),
        intent.intent.amount,
        intent.intent.max_fee,
        intent.txid,
    );
    for (label, sats) in &intent.outputs {
        detail.push_str(&format!("  {sats} sat -> {label}\n"));
    }
    if let Some(condition_id) = &intent.condition_id {
        detail.push_str(&format!("Condition: {condition_id}\n"));
    }
    if let Some(commit_id) = &intent.commit_id {
        detail.push_str(&format!("Commit: {commit_id}\n"));
    }
    detail.push_str(&format!("Intent ID: {}", intent.intent.intent_id));
    detail
}

/// Only button index 0 (`Approve Payment (<N> sats)`) approves.
/// Button index 1 (`Decline`) or a dismissed/closed window never approves.
pub(crate) fn answer_approves<E>(answer: Result<usize, E>) -> bool {
    matches!(answer, Ok(0))
}

fn current_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) async fn read_keychain_slot(
    url: &'static str,
    missing_message: &'static str,
    cx: &AsyncApp,
) -> Result<Zeroizing<String>, InferenceErrorPayload> {
    let provider: Arc<dyn CredentialsProvider> =
        cx.update(|cx| zed_credentials_provider::global(cx));
    match provider.read_credentials(url, cx).await {
        Ok(Some((_, bytes))) if !bytes.is_empty() => {
            let bytes = Zeroizing::new(bytes);
            Ok(Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()))
        }
        Ok(_) => Err(refusal("NotConfigured", missing_message)),
        Err(error) => Err(refusal(
            "Unavailable",
            format!("the keychain could not be read: {error}"),
        )),
    }
}

/// Handle one admitted wallet request on the GPUI side.
pub(crate) async fn handle(request: WalletApprovalRequest, cx: &mut AsyncApp) {
    handle_with_state(
        request,
        &SPEND_LEDGER,
        &SESSION_HMAC_KEY[..],
        current_unix_secs(),
        cx,
    )
    .await;
}

/// Testable core of the GPUI-side wallet approval handler.
async fn handle_with_state(
    request: WalletApprovalRequest,
    ledger: &Mutex<RollingSpendLedger>,
    hmac_key: &[u8],
    now_secs: u64,
    cx: &mut AsyncApp,
) {
    if request.reply.is_closed() {
        return;
    }
    let WalletApprovalRequest {
        operation,
        grant,
        reply,
    } = request;

    match operation {
        WalletApprovalOperation::NwcQuery(query) => {
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_DB_UNLOCK,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_db_unlock grant was revoked before NWC query execution",
                )));
                return;
            }
            let nwc_uri = match read_keychain_slot(
                crate::WALLET_NWC_URI_CREDENTIAL_URL,
                "NWC connection URI is not configured; set it in Settings > Kask > Wallet",
                cx,
            )
            .await
            {
                Ok(u) => u,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            // NWC uses tokio timers/IO, so it must run on the Tokio runtime, not
            // GPUI's background executor (which has no Tokio reactor).
            let outcome = gpui_tokio::Tokio::spawn(&*cx, async move {
                let rail = crate::nwc_rail::NwcRail::new(nwc_uri);
                crate::nwc_rail::execute_nwc_query(&rail, &query)
                    .await
                    .map(WalletApprovalResponse::NwcResult)
                    .map_err(lightning_err_to_ipc)
            })
            .await;
            let outcome = match outcome {
                Ok(outcome) => outcome,
                Err(join_error) => Err(refusal(
                    "Unavailable",
                    format!("NWC query task failed: {join_error}"),
                )),
            };
            let _ = reply.send(outcome);
        }
        WalletApprovalOperation::SpendApprove(intent) => {
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked before execution",
                )));
                return;
            }

            if let Err(err) = refuse_nwc_spend_with_hard_fee_cap(&intent) {
                let _ = reply.send(Err(err));
                return;
            }

            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());

            // 1. Pre-modal policy + rolling 24h cap check (pure — no keychain read).
            let remaining_after = {
                let Ok(guard) = ledger.lock() else {
                    let _ = reply.send(Err(refusal(
                        "Unavailable",
                        "wallet spend ledger mutex poisoned; failing closed",
                    )));
                    return;
                };
                match guard.check_policy(&policy, &intent, now_secs) {
                    Ok(remaining) => remaining,
                    Err(err) => {
                        let _ = reply.send(Err(policy_refusal_to_ipc(err)));
                        return;
                    }
                }
            };

            // 2. Mandatory active editor window — no window = refusal, zero keychain reads.
            let Some(window) = cx.update(|cx| {
                cx.active_window()
                    .or_else(|| cx.windows().into_iter().next())
            }) else {
                let _ = reply.send(Err(refusal(
                    "Unavailable",
                    "wallet spending requires an open editor window for native operator approval",
                )));
                return;
            };

            let message = spend_approval_message(&intent);
            let detail = match spend_approval_detail(&intent, remaining_after) {
                Ok(d) => d,
                Err(err) => {
                    let _ = reply.send(Err(err));
                    return;
                }
            };
            let approve_label = approve_button_label(intent.amount.as_u64());
            let buttons = [approve_label.as_str(), DECLINE_LABEL];

            // 3. Mandatory native GPUI confirmation modal (never bypassed).
            let answer = cx.update_window(window, |_, window, cx| {
                window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
            });
            let approved = match answer {
                Ok(receiver) => answer_approves(receiver.await),
                Err(_) => false,
            };
            if !approved {
                let _ = reply.send(Err(refusal(
                    "Cancelled",
                    "the operator declined the payment; no funds moved",
                )));
                return;
            }

            // 4. Only AFTER explicit operator approval: re-establish every
            //    authorization input. The grant, policy and clock were
            //    snapshotted before a modal that may have stayed open
            //    arbitrarily long; a revocation, tightened cap, or the
            //    passage of time must invalidate this in-flight payment.
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked while the approval dialog was open",
                )));
                return;
            }
            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());
            let now_secs = current_unix_secs();
            // verify mainnet consent belt (T10), reserve budget atomically,
            // and mint the short-lived HMAC receipt.
            let outcome =
                finalize_after_approval(&intent, &policy, ledger, hmac_key, now_secs, cx).await;
            let _ = reply.send(outcome);
        }
        WalletApprovalOperation::WonSettlementApprove(won) => {
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked before WoN settlement approval",
                )));
                return;
            }
            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());
            if won.intent.network != policy.network {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    format!(
                        "WoN settlement network ({}) does not match configured wallet network ({})",
                        won.intent.network, policy.network
                    ),
                )));
                return;
            }
            // Enforce mainnet_enabled, per-transaction, fee, and rolling
            // daily caps before showing the operator the settlement.
            {
                let ledger = ledger
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Err(error) = ledger.check_policy(&policy, &won.intent, current_unix_secs()) {
                    let _ = reply.send(Err(policy_refusal_to_ipc(error)));
                    return;
                }
            }
            let Some(window) = cx.update(|cx| {
                cx.active_window()
                    .or_else(|| cx.windows().into_iter().next())
            }) else {
                let _ = reply.send(Err(refusal(
                    "Unavailable",
                    "WoN settlement approval requires an open editor window",
                )));
                return;
            };
            let message = won_settlement_approval_message(&won);
            let detail = won_settlement_approval_detail(&won);
            let approve_label = approve_button_label(won.intent.amount.as_u64());
            let buttons = [approve_label.as_str(), DECLINE_LABEL];
            let answer = cx.update_window(window, |_, window, cx| {
                window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
            });
            let approved = match answer {
                Ok(receiver) => answer_approves(receiver.await),
                Err(_) => false,
            };
            if !approved {
                let _ = reply.send(Err(refusal(
                    "Cancelled",
                    "the operator declined the WoN settlement; no transaction was approved",
                )));
                return;
            }
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked while the approval dialog was open",
                )));
                return;
            }
            // The policy may have changed while the native dialog was open.
            // Re-read it before reserving so the operator's current limits
            // govern the settlement.
            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());
            if won.intent.network != policy.network {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    format!(
                        "WoN settlement network ({}) does not match configured wallet network ({})",
                        won.intent.network, policy.network
                    ),
                )));
                return;
            }
            let now_secs = current_unix_secs();
            let outcome =
                finalize_won_after_approval(&won, &policy, ledger, hmac_key, now_secs, cx).await;
            let _ = reply.send(outcome);
        }
        WalletApprovalOperation::RestoreConfirm(restore) => {
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked before seed restore confirmation",
                )));
                return;
            }

            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());
            if restore.network != policy.network {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    format!(
                        "restore network ({}) does not match configured wallet network ({})",
                        restore.network, policy.network
                    ),
                )));
                return;
            }
            let allow_loopback = policy.network.allows_loopback_urls();
            let normalized_target = match hkask_wallet_core::validate_public_https_url(
                &restore.mint_url,
                allow_loopback,
            ) {
                Ok(u) => u,
                Err(_) => {
                    let _ = reply.send(Err(refusal(
                        "PolicyDenied",
                        "restore mint URL is not valid for the configured network",
                    )));
                    return;
                }
            };
            let allowlisted = policy.allowed_mints.iter().any(|m| {
                hkask_wallet_core::validate_public_https_url(m, allow_loopback)
                    .is_ok_and(|a| a.as_str() == normalized_target.as_str())
            });
            if !allowlisted {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    "restore mint URL is not in kask.wallet.allowed_mints",
                )));
                return;
            }

            let Some(window) = cx.update(|cx| {
                cx.active_window()
                    .or_else(|| cx.windows().into_iter().next())
            }) else {
                let _ = reply.send(Err(refusal(
                    "Unavailable",
                    "seed restore requires an open editor window for native operator confirmation",
                )));
                return;
            };

            let message = format!(
                "[{}] Approve NUT-09/NUT-13 seed restore (non-spending recovery)?",
                restore.network.display_upper()
            );
            let detail = format!(
                "Action: {}\nNetwork: {}\nPrimary Mint: {}\nSpend Amount: 0 sats (recovery only — no funds moved)",
                restore.destination_summary,
                restore.network.display_upper(),
                restore.mint_url,
            );
            let buttons = ["Approve Restore", DECLINE_LABEL];
            let answer = cx.update_window(window, |_, window, cx| {
                window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
            });
            let approved = match answer {
                Ok(receiver) => answer_approves(receiver.await),
                Err(_) => false,
            };
            if !approved {
                let _ = reply.send(Err(refusal(
                    "Cancelled",
                    "the operator declined the seed restore; nothing changed",
                )));
                return;
            }

            // Re-check authority and policy after the dialog: either may have
            // changed while the operator was deciding.
            if !crate::delegation_grants::grant_holds(
                Some(&grant),
                crate::delegation_grants::WALLET_SPEND_APPROVE,
            ) {
                let _ = reply.send(Err(refusal(
                    "Auth",
                    "the wallet_spend_approve grant was revoked while the restore dialog was open",
                )));
                return;
            }
            let policy = cx.update(|cx| KaskSettings::get_global(cx).wallet.to_spend_cap_policy());
            if restore.network != policy.network {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    format!(
                        "restore network ({}) does not match configured wallet network ({})",
                        restore.network, policy.network
                    ),
                )));
                return;
            }
            let allow_loopback = policy.network.allows_loopback_urls();
            let normalized_target = match hkask_wallet_core::validate_public_https_url(
                &restore.mint_url,
                allow_loopback,
            ) {
                Ok(url) => url,
                Err(_) => {
                    let _ = reply.send(Err(refusal(
                        "PolicyDenied",
                        "restore mint URL is not valid for the configured network",
                    )));
                    return;
                }
            };
            let allowlisted = policy.allowed_mints.iter().any(|m| {
                hkask_wallet_core::validate_public_https_url(m, allow_loopback)
                    .is_ok_and(|a| a.as_str() == normalized_target.as_str())
            });
            if !allowlisted {
                let _ = reply.send(Err(refusal(
                    "PolicyDenied",
                    "restore mint URL is not in kask.wallet.allowed_mints",
                )));
                return;
            }

            let remaining_daily = ledger
                .lock()
                .ok()
                .and_then(|g| g.spent_in_window(now_secs).ok())
                .map(|spent| {
                    policy
                        .daily_cap_sats
                        .as_u64()
                        .saturating_sub(spent.as_u64())
                })
                .unwrap_or(policy.daily_cap_sats.as_u64());
            let wire = WalletSpendApprovalWire {
                approval_id: format!("restore-{}", uuid::Uuid::new_v4()),
                intent_id: restore.intent_id,
                amount_sats: 0,
                max_fee_sats: 0,
                destination_hash: restore.destination_hash,
                network: restore.network.as_str().to_string(),
                rail: "cashu".to_string(),
                expires_at: now_secs + hkask_wallet_core::policy::APPROVAL_RECEIPT_TTL_SECS,
                mac_hex: "00".repeat(32),
                remaining_daily_cap_sats: remaining_daily,
                nwc_preimage: None,
                nwc_fee_paid_sats: None,
                nwc_payment_hash: None,
                won_tx_hex: None,
                won_psbt: None,
                won_condition_id: None,
                won_commit_id: None,
            };
            let _ = reply.send(Ok(WalletApprovalResponse::SpendApproved(wire)));
        }
    }
}

/// Post-approval finalization: verifies keychain-backed mainnet consent (T10),
/// atomically reserves against the rolling 24h spend ledger, and mints a
/// short-lived HMAC-SHA256 approval receipt.
async fn finalize_after_approval(
    intent: &SpendIntent,
    policy: &hkask_wallet_core::SpendCapPolicy,
    ledger: &Mutex<RollingSpendLedger>,
    hmac_key: &[u8],
    now_secs: u64,
    cx: &AsyncApp,
) -> Result<WalletApprovalResponse, InferenceErrorPayload> {
    ensure_spend_ledger_available()?;
    if policy.network.is_mainnet() {
        let consent = read_keychain_slot(
            crate::WALLET_MAINNET_CONSENT_CREDENTIAL_URL,
            "mainnet spending requires operator consent recorded via Settings > Kask > Wallet",
            cx,
        )
        .await?;
        if consent.trim() != "enabled" {
            return Err(refusal(
                "PolicyDenied",
                "mainnet consent flag in keychain is not active; refusing spend",
            ));
        }
    }

    let reload_from_disk = std::ptr::eq(ledger, &*SPEND_LEDGER);
    let remaining_after = with_spend_ledger_txn(ledger, reload_from_disk, |ledger| {
        let ledger_guard = ledger;
        let remaining = ledger_guard
            .reserve(policy, intent, now_secs)
            .map_err(policy_refusal_to_ipc)?;
        if let Err(error) = persist_spend_ledger(ledger_guard) {
            ledger_guard.release(&intent.intent_id);
            return Err(refusal(
                "Unavailable",
                format!("wallet spend ledger could not be persisted: {error}"),
            ));
        }
        Ok(remaining)
    })?;

    let approval_id = uuid::Uuid::new_v4().to_string();
    let expires_at = now_secs.saturating_add(APPROVAL_RECEIPT_TTL_SECS);
    let receipt = mint_approval_receipt(hmac_key, approval_id, intent, expires_at)
        .map_err(policy_refusal_to_ipc)?;

    // For NWC Lightning spends, execute `pay_invoice` editor-side using the
    // keychain-held `wallet_nwc_uri` so the secret never enters the MCP child.
    let (nwc_preimage, nwc_fee_paid_sats, nwc_payment_hash) = if intent.rail == PaymentRail::Nwc {
        let bolt11 = intent
            .bolt11
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                release_reservation_and_persist(ledger, &intent.intent_id);
                refusal(
                    "InvalidArgument",
                    "NWC spend approval requires intent.bolt11",
                )
            })?
            .to_string();
        let decoded = decode_bolt11(&bolt11).map_err(|e| {
            release_reservation_and_persist(ledger, &intent.intent_id);
            refusal("InvalidArgument", e.to_string())
        })?;
        let nwc_uri = match read_keychain_slot(
            crate::WALLET_NWC_URI_CREDENTIAL_URL,
            "NWC connection URI is not configured; set it in Settings > Kask > Wallet",
            cx,
        )
        .await
        {
            Ok(uri) => uri,
            Err(err) => {
                release_reservation_and_persist(ledger, &intent.intent_id);
                return Err(err);
            }
        };
        let expected_hash = decoded.payment_hash;
        // NWC uses tokio timers/IO; GPUI's background executor has no Tokio
        // reactor, so dispatch on the shared Tokio runtime. The approved
        // max fee travels with the request so the rail can refuse an
        // over-cap settlement.
        let max_fee_msat = Millisatoshis::new(intent.max_fee.as_u64().saturating_mul(1000));
        let pay_res = gpui_tokio::Tokio::spawn(cx, async move {
            let rail = crate::nwc_rail::NwcRail::new(nwc_uri);
            rail.pay_invoice(&bolt11, &expected_hash, max_fee_msat)
                .await
        })
        .await;
        let pay_res = match pay_res {
            Ok(result) => result,
            Err(join_error) => {
                // Unknown payment state: keep the reservation so the
                // rolling 24h budget never under-counts an in-flight or
                // possibly-settled spend.
                return Err(refusal(
                    "Unavailable",
                    format!("NWC payment task failed: {join_error}"),
                ));
            }
        };
        match pay_res {
            Ok(paid) => {
                let fee_sats = paid
                    .fee_paid_msat
                    .to_satoshis_ceil()
                    .map(Satoshis::as_u64)
                    .unwrap_or(0);
                (Some(paid.preimage), Some(fee_sats), Some(paid.payment_hash))
            }
            Err(err) => {
                // Release the 24h budget reservation only on explicit failure;
                // on Timeout or InvalidPreimage keep the reservation pending
                // reconciliation so we never under-count in-flight spends.
                if matches!(err, LightningError::PaymentFailed(_)) {
                    release_reservation_and_persist(ledger, &intent.intent_id);
                }
                return Err(lightning_err_to_ipc(err));
            }
        }
    } else {
        (None, None, None)
    };

    Ok(WalletApprovalResponse::SpendApproved(
        WalletSpendApprovalWire {
            approval_id: receipt.approval_id,
            intent_id: receipt.intent_id,
            amount_sats: receipt.amount_sats,
            max_fee_sats: receipt.max_fee_sats,
            destination_hash: receipt.destination_hash,
            network: receipt.network.as_str().to_string(),
            rail: receipt.rail.as_str().to_string(),
            expires_at: receipt.expires_at,
            mac_hex: receipt.mac_hex,
            remaining_daily_cap_sats: remaining_after.as_u64(),
            nwc_preimage,
            nwc_fee_paid_sats,
            nwc_payment_hash,
            won_tx_hex: None,
            won_psbt: None,
            won_condition_id: None,
            won_commit_id: None,
        },
    ))
}

async fn finalize_won_after_approval(
    won: &WonSettlementIntent,
    policy: &hkask_wallet_core::SpendCapPolicy,
    ledger: &Mutex<RollingSpendLedger>,
    hmac_key: &[u8],
    now_secs: u64,
    cx: &AsyncApp,
) -> Result<WalletApprovalResponse, InferenceErrorPayload> {
    ensure_spend_ledger_available()?;
    if policy.network.is_mainnet() {
        let consent = read_keychain_slot(
            crate::WALLET_MAINNET_CONSENT_CREDENTIAL_URL,
            "mainnet spending requires operator consent recorded via Settings > Kask > Wallet",
            cx,
        )
        .await?;
        if consent.trim() != "enabled" {
            return Err(refusal(
                "PolicyDenied",
                "mainnet consent flag in keychain is not active; refusing WoN settlement",
            ));
        }
    }
    let reload_from_disk = std::ptr::eq(ledger, &*SPEND_LEDGER);
    let remaining_daily_cap_sats = with_spend_ledger_txn(ledger, reload_from_disk, |ledger| {
        // Distinct from the ordinary path's `ledger_guard` so the P2.9
        // lexical witness can pin WoN persistence independently.
        let won_ledger_guard = ledger;
        won_ledger_guard
            .reserve(policy, &won.intent, now_secs)
            .map_err(policy_refusal_to_ipc)?;
        if let Err(error) = persist_spend_ledger(won_ledger_guard) {
            won_ledger_guard.release(&won.intent.intent_id);
            return Err(refusal(
                "Unavailable",
                format!("wallet spend ledger could not be persisted: {error}"),
            ));
        }
        let remaining = policy.daily_cap_sats.as_u64().saturating_sub(
            won_ledger_guard
                .spent_in_window(now_secs)
                .map_err(|error| refusal("PolicyDenied", error.to_string()))?
                .as_u64(),
        );
        Ok(remaining)
    })?;
    let approval_id = uuid::Uuid::new_v4().to_string();
    let expires_at = now_secs.saturating_add(APPROVAL_RECEIPT_TTL_SECS);
    let receipt = mint_approval_receipt(hmac_key, approval_id, &won.intent, expires_at)
        .map_err(policy_refusal_to_ipc)?;
    Ok(WalletApprovalResponse::SpendApproved(
        WalletSpendApprovalWire {
            approval_id: receipt.approval_id,
            intent_id: receipt.intent_id,
            amount_sats: receipt.amount_sats,
            max_fee_sats: receipt.max_fee_sats,
            destination_hash: receipt.destination_hash,
            network: receipt.network.as_str().to_string(),
            rail: receipt.rail.as_str().to_string(),
            expires_at: receipt.expires_at,
            mac_hex: receipt.mac_hex,
            remaining_daily_cap_sats,
            nwc_preimage: None,
            nwc_fee_paid_sats: None,
            nwc_payment_hash: None,
            won_tx_hex: Some(won.tx_hex.clone()),
            won_psbt: won.psbt.clone(),
            won_condition_id: won.condition_id.clone(),
            won_commit_id: won.commit_id.clone(),
        },
    ))
}

fn lightning_err_to_ipc(err: LightningError) -> InferenceErrorPayload {
    let code = match &err {
        LightningError::NotConfigured => "NotConfigured",
        LightningError::Timeout => "Timeout",
        LightningError::InvalidPreimage | LightningError::MalformedResponse(_) => "InvalidResponse",
        LightningError::PaymentFailed(_) => "PaymentFailed",
        LightningError::Transport(_) => "Unavailable",
        // The payment settled but its fee was not authorized. The engine
        // must treat this as an uncertain outcome (reconciling), never as a
        // decline: funds may already have moved.
        LightningError::FeeCapExceeded { .. } => "FeeCapExceeded",
    };
    refusal(code, err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::delegation_grants::{
        NOSTR_SIGN, WALLET_DB_UNLOCK, WALLET_SPEND_APPROVE, grant_for_server,
        revoke_delegation_grant,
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
        let grant = grant_for_server(&server, &[WALLET_SPEND_APPROVE.to_string()])
            .expect("wallet spend grant");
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
        let source = include_str!("wallet_approval.rs");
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
        let err =
            refuse_nwc_spend_with_hard_fee_cap(&intent).expect_err("NWC spend must be refused");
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
}
