//! Editor IPC boundary for DB unlock and mandatory native spend approval (D110).
//!
//! `ApprovalPort` is the single system-boundary port between `hkask-mcp-wallet`
//! and the editor process (`kask_bridge::wallet_approval`). Production uses
//! `IpcApprovalPort` over `HKASK_INFERENCE_SOCKET`; tests inject a boundary
//! implementation to test approved, declined, and cap-exceeded flows.

use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{
    WalletNwcOperationWire, WalletNwcResultWire, WalletSpendApprovalWire, WalletSpendRequestWire,
};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ApprovalError {
    #[error("editor IPC is not configured (HKASK_INFERENCE_SOCKET not set)")]
    IpcUnavailable,
    #[error("operator declined the payment: {0}")]
    Declined(String),
    #[error("editor approval authority refused: {0}")]
    Auth(String),
    #[error("editor rejected the approval request shape: {0}")]
    InvalidArgument(String),
    #[error("spend conflicts with an existing intent: {0}")]
    Conflict(String),
    #[error("spend policy denied by editor: {0}")]
    PolicyDenied(String),
    #[error("wallet not configured in editor keychain: {0}")]
    NotConfigured(String),
    #[error("payment timed out awaiting editor/NWC response: {0}")]
    Timeout(String),
    #[error("invalid response from editor/NWC: {0}")]
    InvalidResponse(String),
    #[error("payment failed: {0}")]
    PaymentFailed(String),
    #[error("settled fee exceeded the approved cap: {0}")]
    FeeCapExceeded(String),
    #[error("editor approval request failed: {0}")]
    Transport(String),
}

#[async_trait]
pub trait ApprovalPort: Send + Sync {
    /// Request mandatory native GPUI operator approval for one bounded spend
    /// (and editor-side NWC execution when `request.rail == "nwc"`).
    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError>;

    /// Execute a non-spending editor-side NIP-47 NWC query (`get_balance`,
    /// `make_invoice`, `lookup_invoice`).
    async fn nwc_query(
        &self,
        operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError>;
}

/// Production `ApprovalPort` backed by `hkask_inference::InferenceIpcClient`.
pub struct IpcApprovalPort {
    client: hkask_inference::InferenceIpcClient,
}

impl IpcApprovalPort {
    pub async fn from_env() -> Option<Self> {
        match hkask_inference::InferenceIpcClient::from_env().await? {
            Ok(client) => Some(Self { client }),
            Err(err) => {
                tracing::warn!(
                    target: "hkask.wallet",
                    %err,
                    "failed to connect to editor inference IPC socket; wallet will start locked"
                );
                None
            }
        }
    }
}

pub(crate) fn map_ipc_err(err: hkask_types::InferenceError) -> ApprovalError {
    let msg = err.to_string();
    // Known `InferenceError` variants that carry no wallet code.
    match &err {
        hkask_types::InferenceError::Auth(_) => return ApprovalError::Auth(msg),
        hkask_types::InferenceError::InvalidArgument(_) => {
            return ApprovalError::InvalidArgument(msg);
        }
        hkask_types::InferenceError::NotConfigured(_) => {
            return ApprovalError::NotConfigured(msg);
        }
        hkask_types::InferenceError::Timeout(_) => return ApprovalError::Timeout(msg),
        _ => {}
    }
    // Wallet-specific codes survive the IPC conversion as a leading
    // `[CODE]` in a `Generation` message. Match the code only at that
    // position: NWC wallet text is untrusted and must not be able to spoof
    // an explicit pre-payment refusal (e.g. `[Auth]`) inside an uncertain
    // transport error. Newer peers carry the same codes structurally in
    // `Unknown`; older peers still use the leading-code compatibility path.
    if let hkask_types::InferenceError::Unknown { code, .. } = &err {
        return match code.as_str() {
            "Auth" => ApprovalError::Auth(msg),
            "InvalidArgument" => ApprovalError::InvalidArgument(msg),
            "Conflict" => ApprovalError::Conflict(msg),
            "Cancelled" | "Declined" => ApprovalError::Declined(msg),
            "PolicyDenied" => ApprovalError::PolicyDenied(msg),
            "NotConfigured" => ApprovalError::NotConfigured(msg),
            "Timeout" => ApprovalError::Timeout(msg),
            "InvalidResponse" => ApprovalError::InvalidResponse(msg),
            "PaymentFailed" => ApprovalError::PaymentFailed(msg),
            "FeeCapExceeded" => ApprovalError::FeeCapExceeded(msg),
            "Transport" => ApprovalError::Transport(msg),
            // An unrecognized code is not evidence of a transient failure.
            _ => ApprovalError::InvalidResponse(msg),
        };
    }
    let generation = msg
        .strip_prefix("Generation error: ")
        .unwrap_or(msg.as_str());
    let code = generation
        .strip_prefix('[')
        .and_then(|rest| rest.split_once(']'))
        .map(|(code, _)| code);
    match code {
        Some("Auth") => ApprovalError::Auth(msg),
        Some("InvalidArgument") => ApprovalError::InvalidArgument(msg),
        Some("Conflict") => ApprovalError::Conflict(msg),
        Some("Cancelled") | Some("Declined") => ApprovalError::Declined(msg),
        Some("PolicyDenied") => ApprovalError::PolicyDenied(msg),
        Some("NotConfigured") => ApprovalError::NotConfigured(msg),
        Some("Timeout") => ApprovalError::Timeout(msg),
        Some("InvalidResponse") => ApprovalError::InvalidResponse(msg),
        Some("PaymentFailed") => ApprovalError::PaymentFailed(msg),
        Some("FeeCapExceeded") => ApprovalError::FeeCapExceeded(msg),
        Some("Unavailable") | Some("Connection") | Some("Overloaded") | Some("CircuitOpen")
        | Some("Generation") => ApprovalError::Transport(msg),
        // An unrecognized code is not evidence of a transient failure.
        Some(_) => ApprovalError::InvalidResponse(msg),
        // No code means this is an uncertain transport outcome, not a
        // definite pre-payment refusal.
        None => ApprovalError::Transport(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `InferenceError` has no wallet variants, so the IPC conversion
    /// collapses our codes into `Generation`; the `[CODE]` prefix in the
    /// message is what preserves pre-payment vs uncertain classification.
    #[test]
    fn wallet_error_codes_survive_the_ipc_generation_collapse() {
        let collapsed =
            |code: &str| hkask_types::InferenceError::Generation(format!("[{code}] detail"));
        assert!(matches!(
            map_ipc_err(collapsed("Auth")),
            ApprovalError::Auth(_)
        ));
        assert!(matches!(
            map_ipc_err(collapsed("InvalidArgument")),
            ApprovalError::InvalidArgument(_)
        ));
        assert!(matches!(
            map_ipc_err(collapsed("Conflict")),
            ApprovalError::Conflict(_)
        ));
        assert!(matches!(
            map_ipc_err(collapsed("FeeCapExceeded")),
            ApprovalError::FeeCapExceeded(_)
        ));
        assert!(matches!(
            map_ipc_err(collapsed("PaymentFailed")),
            ApprovalError::PaymentFailed(_)
        ));
    }

    /// NWC wallets choose their own error text. A wallet-controlled substring
    /// such as `[Auth]` must not turn an uncertain post-payment outcome into
    /// an explicit pre-payment refusal.
    #[test]
    fn wallet_controlled_error_text_cannot_spoof_a_leading_code() {
        let spoofed = hkask_types::InferenceError::Generation(
            "[Unavailable] Lightning transport error: rejected [Auth] [PaymentFailed]".to_string(),
        );
        assert!(matches!(map_ipc_err(spoofed), ApprovalError::Transport(_)));

        let embedded = hkask_types::InferenceError::Generation(
            "Generation error: wallet said [Auth] but no code led the message".to_string(),
        );
        assert!(matches!(map_ipc_err(embedded), ApprovalError::Transport(_)));
    }

    #[test]
    fn typed_and_unknown_ipc_codes_keep_their_approval_classes() {
        assert!(matches!(
            map_ipc_err(hkask_types::InferenceError::Generation(
                "[FuturePolicy] new refusal".into()
            )),
            ApprovalError::InvalidResponse(_)
        ));
        assert!(matches!(
            map_ipc_err(hkask_types::InferenceError::InvalidArgument(
                "bad spend".into()
            )),
            ApprovalError::InvalidArgument(_)
        ));
        assert!(matches!(
            map_ipc_err(hkask_types::InferenceError::Unknown {
                code: "Conflict".into(),
                message: "existing intent".into(),
            }),
            ApprovalError::Conflict(_)
        ));
        assert!(matches!(
            map_ipc_err(hkask_types::InferenceError::Unknown {
                code: "FuturePolicy".into(),
                message: "new refusal".into(),
            }),
            ApprovalError::InvalidResponse(_)
        ));
    }
}

#[async_trait]
impl ApprovalPort for IpcApprovalPort {
    async fn request_spend_approval(
        &self,
        request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        self.client
            .wallet_spend_approve(request)
            .await
            .map_err(map_ipc_err)
    }

    async fn nwc_query(
        &self,
        operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        self.client
            .wallet_nwc_query(operation)
            .await
            .map_err(map_ipc_err)
    }
}

/// Fail-closed port used when `HKASK_INFERENCE_SOCKET` is absent.
pub struct UnavailableApprovalPort;

#[async_trait]
impl ApprovalPort for UnavailableApprovalPort {
    async fn request_spend_approval(
        &self,
        _request: WalletSpendRequestWire,
    ) -> Result<WalletSpendApprovalWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }

    async fn nwc_query(
        &self,
        _operation: WalletNwcOperationWire,
    ) -> Result<WalletNwcResultWire, ApprovalError> {
        Err(ApprovalError::IpcUnavailable)
    }
}
