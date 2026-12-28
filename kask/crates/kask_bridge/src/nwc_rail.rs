//! Editor-side NIP-47 NWC implementation of [`hkask_wallet_core::LightningRail`] (D110 Phase 3).
//!
//! `wallet_nwc_uri` is read exclusively inside the editor process (`kask_bridge`)
//! and NEVER crosses into `hkask-mcp-wallet`. All `pay_invoice` calls run only
//! after mandatory native GPUI approval in `wallet_approval.rs` and verify
//! `SHA-256(preimage) == payment_hash` before reporting settlement.

use std::str::FromStr as _;
use std::time::Duration;

use async_trait::async_trait;
use hkask_ipc_wire::wallet_wire::{WalletNwcOperationWire, WalletNwcResultWire};
use hkask_wallet_core::{
    CreatedLightningInvoice, LightningError, LightningInvoiceLookup, LightningInvoiceState,
    LightningPaymentResult, LightningRail, Millisatoshis, Satoshis, ensure_fee_within_cap,
    verify_preimage_matches_payment_hash,
};
use nwc::prelude::{
    LookupInvoiceRequest, MakeInvoiceRequest, NostrWalletConnect, NostrWalletConnectUri,
    PayInvoiceRequest, TransactionState,
};
use zeroize::Zeroizing;

/// Default per-call timeout for NIP-47 relay round-trips.
const NWC_CALL_TIMEOUT: Duration = Duration::from_secs(45);

/// NIP-47 NWC client implementing [`LightningRail`].
pub(crate) struct NwcRail {
    uri: Zeroizing<String>,
    timeout: Duration,
}

impl NwcRail {
    pub(crate) fn new(uri: Zeroizing<String>) -> Self {
        Self {
            uri,
            timeout: NWC_CALL_TIMEOUT,
        }
    }

    async fn connect_client(&self) -> Result<NostrWalletConnect, LightningError> {
        let parsed = NostrWalletConnectUri::from_str(self.uri.trim()).map_err(|_| {
            LightningError::MalformedResponse(
                "stored NWC URI could not be parsed (re-enter in Settings > Kask > Wallet)"
                    .to_string(),
            )
        })?;
        // SA-01: nwc-0.45.2's NostrWalletConnectBuilder does not expose a custom
        // websocket_transport hook, so enforce strict wss:// + public-host +
        // bounded DNS IP validation before dialing.
        validate_nwc_relay_urls(&parsed.relays, self.timeout).await?;
        Ok(NostrWalletConnect::builder(parsed)
            .timeout(self.timeout)
            .build())
    }
}

async fn validate_nwc_relay_urls(
    relays: &[nwc::prelude::RelayUrl],
    timeout: Duration,
) -> Result<(), LightningError> {
    if relays.is_empty() {
        return Err(LightningError::MalformedResponse(
            "NWC URI declares no relay URL".to_string(),
        ));
    }
    for relay in relays {
        let parsed = url::Url::parse(relay.as_str()).map_err(|_| {
            LightningError::MalformedResponse("NWC relay URL could not be parsed".to_string())
        })?;
        if parsed.scheme() != "wss" {
            return Err(LightningError::Transport(format!(
                "NWC relay URL must use wss:// (got {}://)",
                parsed.scheme()
            )));
        }
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(LightningError::Transport(
                "NWC relay URL must not contain embedded credentials".to_string(),
            ));
        }
        let host = parsed.host().ok_or_else(|| {
            LightningError::MalformedResponse("NWC relay URL is missing a host".to_string())
        })?;
        if !hkask_types::net_guard::is_public_host(host) {
            return Err(LightningError::Transport(
                "NWC relay host is not a public routable address".to_string(),
            ));
        }
        let host_str = parsed
            .host_str()
            .unwrap_or_default()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let port = parsed.port_or_known_default().unwrap_or(443);
        let addrs = tokio::time::timeout(timeout, tokio::net::lookup_host((host_str, port)))
            .await
            .map_err(|_| LightningError::Timeout)?
            .map_err(|e| LightningError::Transport(format!("NWC relay DNS lookup failed: {e}")))?;
        let mut resolved = 0usize;
        for addr in addrs {
            resolved += 1;
            if !hkask_types::net_guard::is_public_ip(addr.ip()) {
                return Err(LightningError::Transport(
                    "NWC relay DNS resolved to a non-public IP address".to_string(),
                ));
            }
        }
        if resolved == 0 {
            return Err(LightningError::Transport(
                "NWC relay DNS resolution returned no addresses".to_string(),
            ));
        }
    }
    Ok(())
}

fn map_nwc_error(err: nwc::error::Error) -> LightningError {
    let msg = err.to_string();
    if msg.to_ascii_lowercase().contains("timeout") {
        LightningError::Timeout
    } else if msg.to_ascii_lowercase().contains("insufficient")
        || msg.to_ascii_lowercase().contains("payment_failed")
    {
        // "rejected" is deliberately not an explicit payment failure: an
        // operation/connection rejection can arrive after the wallet sent
        // the payment, so it is uncertain transport state, not proof that
        // no funds moved.
        LightningError::PaymentFailed(msg)
    } else {
        LightningError::Transport(msg)
    }
}

const NWC_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

async fn shutdown_nwc_client(client: NostrWalletConnect) {
    if tokio::time::timeout(NWC_SHUTDOWN_TIMEOUT, client.shutdown())
        .await
        .is_err()
    {
        tracing::warn!(
            target: "hkask.wallet",
            timeout_secs = NWC_SHUTDOWN_TIMEOUT.as_secs(),
            "NWC client shutdown timed out; dropping handle"
        );
    }
}

#[async_trait]
impl LightningRail for NwcRail {
    async fn get_balance_msat(&self) -> Result<Millisatoshis, LightningError> {
        let client = self.connect_client().await?;
        let res = tokio::time::timeout(self.timeout, client.get_balance()).await;
        shutdown_nwc_client(client).await;
        match res {
            Ok(Ok(resp)) => Ok(Millisatoshis::new(resp.balance)),
            Ok(Err(err)) => Err(map_nwc_error(err)),
            Err(_) => Err(LightningError::Timeout),
        }
    }

    async fn make_invoice(
        &self,
        amount_msat: Millisatoshis,
        description: Option<String>,
        expiry_secs: Option<u32>,
    ) -> Result<CreatedLightningInvoice, LightningError> {
        let client = self.connect_client().await?;
        let req = MakeInvoiceRequest {
            amount: amount_msat.as_u64(),
            description,
            description_hash: None,
            expiry: expiry_secs.map(u64::from),
        };
        let res = tokio::time::timeout(self.timeout, client.make_invoice(req)).await;
        shutdown_nwc_client(client).await;
        match res {
            Ok(Ok(resp)) => {
                let decoded = hkask_wallet_core::decode_bolt11(&resp.invoice).map_err(|_| {
                    LightningError::MalformedResponse(
                        "NWC make_invoice returned an unparseable BOLT11 invoice".to_string(),
                    )
                })?;
                let payment_hash = resp
                    .payment_hash
                    .filter(|h| !h.trim().is_empty())
                    .unwrap_or_else(|| decoded.payment_hash.clone());
                Ok(CreatedLightningInvoice {
                    bolt11: resp.invoice,
                    payment_hash,
                    amount_msat,
                    expires_at: decoded.expires_at_secs,
                })
            }
            Ok(Err(err)) => Err(map_nwc_error(err)),
            Err(_) => Err(LightningError::Timeout),
        }
    }

    async fn pay_invoice(
        &self,
        bolt11: &str,
        expected_payment_hash: &str,
        max_fee: Millisatoshis,
    ) -> Result<LightningPaymentResult, LightningError> {
        let client = self.connect_client().await?;
        let req = PayInvoiceRequest::new(bolt11.trim());
        let res = tokio::time::timeout(self.timeout, client.pay_invoice(req)).await;
        shutdown_nwc_client(client).await;
        match res {
            Ok(Ok(resp)) => {
                verify_preimage_matches_payment_hash(&resp.preimage, expected_payment_hash)?;
                // NIP-47 has no fee-cap field on pay_invoice, so the approved cap
                // can only be checked after settlement. A missing fee is not
                // zero: it is an unverifiable settlement and must stay
                // reserved/reconciling, never be reported as a free payment.
                let fee_paid_msat = match resp.fees_paid {
                    Some(fee_msat) => Millisatoshis::new(fee_msat),
                    None => {
                        return Err(LightningError::MalformedResponse(
                            "NWC pay_invoice response omitted fees_paid; the approved fee cap cannot be verified"
                                .to_string(),
                        ));
                    }
                };
                ensure_fee_within_cap(fee_paid_msat, max_fee)?;
                Ok(LightningPaymentResult {
                    preimage: resp.preimage.trim().to_ascii_lowercase(),
                    payment_hash: expected_payment_hash.trim().to_ascii_lowercase(),
                    fee_paid_msat,
                })
            }
            Ok(Err(err)) => Err(map_nwc_error(err)),
            Err(_) => Err(LightningError::Timeout),
        }
    }

    async fn lookup_invoice(
        &self,
        payment_hash: &str,
    ) -> Result<LightningInvoiceLookup, LightningError> {
        let client = self.connect_client().await?;
        let req = LookupInvoiceRequest {
            payment_hash: Some(payment_hash.trim().to_ascii_lowercase()),
            invoice: None,
        };
        let res = tokio::time::timeout(self.timeout, client.lookup_invoice(req)).await;
        shutdown_nwc_client(client).await;
        match res {
            Ok(Ok(resp)) => {
                let state = match resp.state {
                    Some(TransactionState::Settled) => LightningInvoiceState::Settled,
                    Some(TransactionState::Pending | TransactionState::Accepted) => {
                        LightningInvoiceState::Pending
                    }
                    Some(TransactionState::Failed) => LightningInvoiceState::Failed,
                    Some(TransactionState::Expired) => LightningInvoiceState::Expired,
                    None => {
                        if resp
                            .preimage
                            .as_deref()
                            .is_some_and(|p| !p.trim().is_empty())
                        {
                            LightningInvoiceState::Settled
                        } else {
                            LightningInvoiceState::Pending
                        }
                    }
                };
                if state == LightningInvoiceState::Settled {
                    if let Some(preimage) = resp.preimage.as_deref() {
                        verify_preimage_matches_payment_hash(preimage, payment_hash)?;
                    } else {
                        return Err(LightningError::MalformedResponse(
                            "settled NWC lookup_invoice response omitted preimage".to_string(),
                        ));
                    }
                }
                Ok(LightningInvoiceLookup {
                    payment_hash: resp.payment_hash,
                    state,
                    preimage: resp.preimage,
                    // NIP-47 lookup responses deserialize an omitted fee to 0, which is
                    // indistinguishable from a genuinely free payment. Preserve
                    // the ledger's approved max fee instead of settling an
                    // unverifiable zero.
                    fee_paid_msat: (resp.fees_paid > 0).then(|| Millisatoshis::new(resp.fees_paid)),
                })
            }
            Ok(Err(err)) => Err(map_nwc_error(err)),
            Err(_) => Err(LightningError::Timeout),
        }
    }
}

/// Dispatch a non-spending [`WalletNwcOperationWire`] over any [`LightningRail`].
pub(crate) async fn execute_nwc_query(
    rail: &dyn LightningRail,
    operation: &WalletNwcOperationWire,
) -> Result<WalletNwcResultWire, LightningError> {
    match operation {
        WalletNwcOperationWire::GetBalance => {
            let msat = rail.get_balance_msat().await?;
            let sats = msat.as_u64() / 1_000;
            Ok(WalletNwcResultWire::Balance { balance_sats: sats })
        }
        WalletNwcOperationWire::MakeInvoice {
            amount_sats,
            description,
        } => {
            let msat = Satoshis::new(*amount_sats)
                .checked_to_msat()
                .map_err(|e| LightningError::MalformedResponse(e.to_string()))?;
            let created = rail
                .make_invoice(msat, description.clone(), Some(3600))
                .await?;
            Ok(WalletNwcResultWire::Invoice {
                bolt11: created.bolt11,
                payment_hash: created.payment_hash,
                amount_sats: *amount_sats,
                expiry: created.expires_at,
            })
        }
        WalletNwcOperationWire::LookupInvoice { payment_hash } => {
            let lookup = rail.lookup_invoice(payment_hash).await?;
            let fee_paid_sats = lookup
                .fee_paid_msat
                .map(|m| m.to_satoshis_ceil().map(Satoshis::as_u64))
                .transpose()
                .map_err(|e| LightningError::MalformedResponse(e.to_string()))?;
            Ok(WalletNwcResultWire::Lookup {
                payment_hash: lookup.payment_hash,
                state: lookup.state.as_str().to_string(),
                preimage: lookup.preimage,
                fee_paid_sats,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn nwc_relay_validation_refuses_private_ip_and_plaintext_ws() {
        let timeout = Duration::from_secs(2);
        let plaintext = nwc::prelude::RelayUrl::parse("ws://relay.example.com").expect("url");
        assert!(
            validate_nwc_relay_urls(&[plaintext], timeout)
                .await
                .is_err(),
            "plaintext ws:// NWC relay must be refused"
        );
        let loopback = nwc::prelude::RelayUrl::parse("wss://127.0.0.1:8443").expect("url");
        assert!(
            validate_nwc_relay_urls(&[loopback], timeout).await.is_err(),
            "loopback NWC relay must be refused"
        );
        let metadata = nwc::prelude::RelayUrl::parse("wss://169.254.169.254").expect("url");
        assert!(
            validate_nwc_relay_urls(&[metadata], timeout).await.is_err(),
            "link-local metadata NWC relay must be refused"
        );
    }
}
