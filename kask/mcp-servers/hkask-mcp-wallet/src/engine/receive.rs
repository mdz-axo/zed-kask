//! Inbound payment flows for `WalletEngine`: BOLT11 receive invoices (NUT-04 /
//! NWC), paid quote minting, Cashu token redemption (NUT-11/12), and NIP-61
//! P2PK nutzap receipt.

use super::*;

impl WalletEngine {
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
}
