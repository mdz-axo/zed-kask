//! Approval-gated outbound spend flows for `WalletEngine`: BOLT11 melt
//! (`pay_invoice`, Cashu NUT-05 + NUT-08) and Cashu token creation
//! (`send_ecash`, bearer or NUT-11 P2PK).

use super::*;

impl WalletEngine {
    /// 8. `wallet_pay_invoice` (approval-gated BOLT11 payment via Cashu NUT-05 melt; NWC spends are disabled)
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
                        if fee_paid > approval.max_fee_sats {
                            tracing::error!(
                                target: "hkask.wallet",
                                intent_id = %intent_id,
                                fee_paid,
                                max_fee_sats = approval.max_fee_sats,
                                "post-settlement fee_paid exceeded approved max_fee_sats; recording settled state for ledger accuracy"
                            );
                        }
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
}
