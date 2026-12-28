//! Pure-local payment input decoder (BOLT11, Lightning Address, Cashu tokens).

use super::*;

/// Pure-local decoder for BOLT11 invoices, Lightning Addresses (`user@domain`),
/// and Cashu tokens (`cashuA`/`cashuB`). Contacts nothing and works even when
/// the wallet SQLCipher database is locked.
pub fn decode_payment_input(input: &str) -> Result<DecodedPaymentReport, WalletError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(WalletError::InvalidArgument("input is empty".to_string()));
    }

    // Cashu token (`cashuA...` / `cashuB...`)
    if trimmed.starts_with("cashuA") || trimmed.starts_with("cashuB") {
        let token = Token::from_str(trimmed)
            .map_err(|_| WalletError::InvalidArgument("invalid Cashu token".to_string()))?;
        let mint_url = token.mint_url().ok().map(|u| u.to_string());
        let amount_sats = token.value().ok().map(u64::from);
        let (proof_count, p2pk_locked) = match &token {
            Token::TokenV3(v3) => {
                let proofs: Vec<_> = v3.token.iter().flat_map(|t| t.proofs.iter()).collect();
                let p2pk = proofs
                    .iter()
                    .any(|p| p.secret.to_string().contains("\"P2PK\""));
                (Some(proofs.len()), Some(p2pk))
            }
            Token::TokenV4(v4) => {
                let count: usize = v4.token.iter().map(|t| t.proofs.len()).sum();
                let p2pk = v4
                    .token
                    .iter()
                    .flat_map(|t| t.proofs.iter())
                    .any(|p| p.secret.to_string().contains("\"P2PK\""));
                (Some(count), Some(p2pk))
            }
        };
        return Ok(DecodedPaymentReport {
            kind: "cashu_token".to_string(),
            network: None,
            amount_sats,
            amount_msat: amount_sats.and_then(|s| s.checked_mul(1_000)),
            mint_url,
            payment_hash: None,
            description: token.memo().clone(),
            description_hash: None,
            expires_at: None,
            expired: None,
            proof_count,
            p2pk_locked,
        });
    }

    // Lightning Address (`user@domain`)
    if let Some((user, domain)) = trimmed.split_once('@') {
        if !user.is_empty() && domain.contains('.') && !trimmed.contains(' ') {
            return Ok(DecodedPaymentReport {
                kind: "lightning_address".to_string(),
                network: None,
                amount_sats: None,
                amount_msat: None,
                mint_url: None,
                payment_hash: None,
                description: Some(format!("{user}@{domain}")),
                description_hash: None,
                expires_at: None,
                expired: None,
                proof_count: None,
                p2pk_locked: None,
            });
        }
    }

    // BOLT11 invoice
    let decoded =
        decode_bolt11(trimmed).map_err(|e| WalletError::InvalidArgument(e.to_string()))?;
    let now = now_unix_secs();
    Ok(DecodedPaymentReport {
        kind: "bolt11".to_string(),
        network: Some(decoded.network.as_str().to_string()),
        amount_sats: decoded.amount_sats_exact.map(Satoshis::as_u64),
        amount_msat: decoded.amount_msat.map(|m| m.as_u64()),
        mint_url: None,
        payment_hash: Some(decoded.payment_hash.clone()),
        description: decoded.description.clone(),
        description_hash: decoded.description_hash.clone(),
        expires_at: Some(decoded.expires_at_secs),
        expired: Some(decoded.is_expired(now)),
        proof_count: None,
        p2pk_locked: None,
    })
}
