//! First-run DB passphrase provisioning.
//!
//! Every SQLCipher database the managed servers open (curator, corpus,
//! experimentation, kata-kanban, research) shares one passphrase. On first
//! run — when neither the `HKASK_DB_PASSPHRASE` env var nor the keychain
//! entry exists — provisioning generates a random per-install passphrase
//! (32 bytes from the OS CSPRNG, hex-encoded) and stores it in the OS
//! keychain. A missing keychain entry is never replaced by a source-shipped
//! constant: the retired fixed default was a known credential for every
//! install (security remediation R2).
//!
//! The user can change the passphrase later via the settings UI (which
//! triggers atomic DB re-encryption) or the `HKASK_DB_PASSPHRASE` env var.

use rand::TryRngCore as _;
use zeroize::Zeroizing;

/// Failure to generate a fresh DB passphrase.
#[derive(Debug, thiserror::Error)]
pub enum PassphraseError {
    /// The OS CSPRNG could not be read. Callers must fail closed: never
    /// substitute a fallback constant for a per-install passphrase.
    #[error("OS random number generator unavailable: {0}")]
    OsRng(String),
}

/// Generate a fresh high-entropy DB passphrase.
///
/// 32 bytes from the OS CSPRNG, hex-encoded to 64 ASCII characters, wrapped
/// in `Zeroizing`. Fails closed: an OS RNG error is returned to the caller,
/// never replaced by a fallback constant.
pub fn generate_passphrase() -> Result<Zeroizing<String>, PassphraseError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng
        .try_fill_bytes(bytes.as_mut())
        .map_err(|error| PassphraseError::OsRng(error.to_string()))?;
    Ok(Zeroizing::new(hex::encode(&bytes[..])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_passphrase_is_64_lowercase_hex_chars() {
        let passphrase = generate_passphrase().expect("OS CSPRNG must be available");
        assert_eq!(passphrase.len(), 64, "32 bytes hex-encoded is 64 chars");
        assert!(
            passphrase
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
            "hex::encode emits lowercase hex"
        );
    }

    #[test]
    fn generated_passphrases_are_per_install_random() {
        let first = generate_passphrase().expect("OS CSPRNG must be available");
        let second = generate_passphrase().expect("OS CSPRNG must be available");
        assert_ne!(
            first.as_str(),
            second.as_str(),
            "two CSPRNG draws must not collide"
        );
    }
}
