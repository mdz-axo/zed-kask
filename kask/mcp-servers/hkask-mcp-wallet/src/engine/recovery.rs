//! Cashu saga recovery → wallet-ledger reconciliation.
//!
//! CDK reports recovery as aggregate counts, but the durable per-row outcome
//! is the melt quote state it leaves behind plus whether the saga is still
//! incomplete. A Paid quote settles the row; an Unpaid/Failed quote with no
//! payment proof and no remaining saga proves no payment occurred, so the row
//! becomes compensated and its active payment_hash is released.

use std::collections::{HashMap, HashSet};

use cdk::wallet::Wallet;
use cdk_common::MeltQuoteState;
use cdk_common::wallet::TransactionId;

use super::{WalletError, now_unix_secs, warn_ledger_err};
use crate::storage::WalletLedger;

/// Reconcile this mint's recovered/compensated melt sagas back to their
/// wallet_ledger rows. A row is only safe to resolve when it provably reached
/// `prepare_melt` (its saga id was persisted, or its quote is on an incomplete
/// saga), or when a `pending` row with no saga reference has aged past the
/// 300-second grace window (`PENDING_WITHOUT_SAGA_GRACE_SECS`); a fresh
/// `pending` row with no saga reference may belong to an in-flight payment and
/// is left alone.
pub(crate) async fn reconcile_cashu_sagas(
    wallet: &Wallet,
    ledger: &WalletLedger,
    allowed_mint: &str,
) -> Result<usize, WalletError> {
    // Snapshot incomplete sagas before recovery so a ledger row can still be
    // matched by quote id if it was written before the saga id was persisted.
    let incomplete_before = wallet
        .localstore
        .get_incomplete_sagas()
        .await
        .map_err(|e| WalletError::Cashu(format!("incomplete saga query failed: {e}")))?;
    let mut saga_by_quote: HashMap<String, uuid::Uuid> = HashMap::new();
    for saga in &incomplete_before {
        if saga.mint_url == wallet.mint_url
            && saga.unit == wallet.unit
            && let Some(quote_id) = saga.quote_id.as_deref()
        {
            saga_by_quote.insert(quote_id.to_string(), saga.id);
        }
    }

    let saga_report = wallet
        .recover_incomplete_sagas()
        .await
        .map_err(|e| WalletError::Cashu(format!("saga recovery failed: {e}")))?;

    let still_incomplete: HashSet<uuid::Uuid> = wallet
        .localstore
        .get_incomplete_sagas()
        .await
        .map_err(|e| WalletError::Cashu(format!("incomplete saga re-query failed: {e}")))?
        .into_iter()
        .map(|saga| saga.id)
        .collect();
    let mut candidate_rows = ledger.list_all(Some("cashu"), Some("reconciling"), None)?;
    // A `pending` row is only safe to resolve when it provably reached
    // `prepare_melt` (its saga id was persisted, or its quote is on an
    // incomplete saga). A pending row with neither reference is the crash
    // window between the status write and `prepare_melt`; after a grace
    // period no in-flight payment can still be in that window, so it is safe
    // to compensate and release the active payment_hash.
    const PENDING_WITHOUT_SAGA_GRACE_SECS: u64 = 300;
    let now = now_unix_secs();
    let pending_rows = ledger.list_all(Some("cashu"), Some("pending"), None)?;
    candidate_rows.extend(pending_rows.into_iter().filter(|row| {
        row.saga_id.is_some()
            || row
                .quote_id
                .as_deref()
                .is_some_and(|quote_id| saga_by_quote.contains_key(quote_id))
            || (row.saga_id.is_none()
                && now.saturating_sub(row.updated_at) >= PENDING_WITHOUT_SAGA_GRACE_SECS)
    }));
    // A spend row is written `awaiting_approval` before the approval
    // round-trip. A crash in that window must not leave the row, its reserved
    // proofs, or its melt quote outside reconciliation forever.
    let awaiting_rows = ledger.list_all(Some("cashu"), Some("awaiting_approval"), None)?;
    candidate_rows.extend(
        awaiting_rows
            .into_iter()
            .filter(|row| row.saga_id.is_some() || row.quote_id.is_some()),
    );
    for row in candidate_rows {
        if row.mint_url.as_deref() != Some(allowed_mint) {
            continue;
        }
        let row_saga_id = match row.saga_id.as_deref() {
            Some(raw) => match uuid::Uuid::parse_str(raw) {
                Ok(id) => Some(id),
                Err(_) => continue,
            },
            None => None,
        };
        if row_saga_id.is_none() && row.quote_id.is_none() {
            // The row never reached `prepare_melt`, so no payment was
            // submitted. Compensate it and release the active payment_hash.
            warn_ledger_err(
                "reconcile_cashu_compensated",
                &row.id,
                ledger.update_recovery(&row.id, "compensated", Some(0), None, now_unix_secs()),
            );
            continue;
        }
        let Some(quote_id) = row.quote_id.clone() else {
            // Send rows carry a saga id but no melt quote. Their outcome is
            // the CDK transaction status recovery left behind: Completed
            // means the token was created (the send left this wallet), and
            // Failed means the reserved proofs were compensated back.
            if row_saga_id.is_some_and(|id| still_incomplete.contains(&id)) {
                continue;
            }
            let Some(saga_id) = row_saga_id else {
                continue;
            };
            let transaction = wallet
                .localstore
                .get_transaction(TransactionId::from_saga_id(saga_id))
                .await
                .map_err(|e| WalletError::Cashu(format!("send transaction read failed: {e}")))?;
            let Some(transaction) = transaction else {
                continue;
            };
            match transaction.status {
                cdk_common::wallet::TransactionStatus::Completed => {
                    let fee = Some(u64::from(transaction.fee));
                    warn_ledger_err(
                        "reconcile_cashu_send_settled",
                        &row.id,
                        ledger.update_recovery(
                            &row.id,
                            "settled",
                            fee,
                            transaction.payment_proof.as_deref(),
                            now_unix_secs(),
                        ),
                    );
                }
                cdk_common::wallet::TransactionStatus::Failed => {
                    warn_ledger_err(
                        "reconcile_cashu_send_compensated",
                        &row.id,
                        ledger.update_recovery(
                            &row.id,
                            "compensated",
                            Some(0),
                            None,
                            now_unix_secs(),
                        ),
                    );
                }
                cdk_common::wallet::TransactionStatus::Pending => {}
            }
            continue;
        };
        // A row written before its saga id was persisted is matched through
        // the quote index. Resolve that effective id BEFORE deciding whether
        // recovery left the saga incomplete; otherwise a stale local quote
        // can release a payment hash while the mint-side melt is still live.
        let saga_id = row_saga_id.or_else(|| saga_by_quote.get(&quote_id).copied());
        if saga_id.is_some_and(|id| still_incomplete.contains(&id)) {
            // Recovery skipped it (mint unreachable / payment still
            // pending); leave the row for the next reconcile.
            continue;
        }
        let Some(quote) = wallet
            .localstore
            .get_melt_quote(&quote_id)
            .await
            .map_err(|e| WalletError::Cashu(format!("melt quote read failed: {e}")))?
        else {
            continue;
        };
        match quote.state {
            MeltQuoteState::Paid => {
                let transaction = match saga_id {
                    Some(id) => wallet
                        .localstore
                        .get_transaction(TransactionId::from_saga_id(id))
                        .await
                        .map_err(|e| {
                            WalletError::Cashu(format!("melt transaction read failed: {e}"))
                        })?,
                    None => None,
                };
                let fee = transaction.as_ref().map(|tx| u64::from(tx.fee));
                let preimage = transaction
                    .as_ref()
                    .and_then(|tx| tx.payment_proof.clone())
                    .or_else(|| quote.payment_proof.clone());
                warn_ledger_err(
                    "reconcile_cashu_settled",
                    &row.id,
                    ledger.update_recovery(
                        &row.id,
                        "settled",
                        fee,
                        preimage.as_deref(),
                        now_unix_secs(),
                    ),
                );
            }
            MeltQuoteState::Unpaid | MeltQuoteState::Failed if quote.payment_proof.is_none() => {
                warn_ledger_err(
                    "reconcile_cashu_compensated",
                    &row.id,
                    ledger.update_recovery(&row.id, "compensated", Some(0), None, now_unix_secs()),
                );
            }
            _ => {}
        }
    }
    Ok(saga_report.recovered + saga_report.compensated)
}
