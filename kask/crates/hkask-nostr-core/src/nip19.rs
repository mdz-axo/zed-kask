//! NIP-19 bare identifiers: `npub` (public keys) and `note` (event ids).

use bech32::primitives::decode::CheckedHrpstring;
use bech32::{Bech32, ByteIterExt, Fe32IterExt, Hrp};
use thiserror::Error;

/// Why a NIP-19 identifier was not accepted. No variant carries the payload:
/// the text may be a secret key pasted into the wrong field.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum IdentifierError {
    /// The text is not a valid bech32 string.
    #[error("not a bech32 string")]
    NotBech32,
    /// The text is bech32 but carries a different prefix.
    #[error("expected the `{expected}` prefix, found `{found}`")]
    WrongPrefix {
        expected: &'static str,
        found: String,
    },
    /// The payload is not 32 bytes.
    #[error("payload is {found} bytes, expected 32")]
    WrongLength { found: usize },
}

/// Whether `raw` should be treated as secret-key material.
///
/// This is a conservative input-safety predicate, not a parser. It recognizes
/// the bech32 `nsec` and `ncryptsec` forms, including a `nostr:` wrapper and
/// whitespace introduced while copying. Callers use a positive result only to
/// refuse or redact wrong-field input; they never accept or decode a key.
pub fn is_secret_key_like(raw: &str) -> bool {
    let trimmed = raw.trim();
    let stripped = match trimmed.get(..6) {
        Some(prefix) if prefix.eq_ignore_ascii_case("nostr:") => trimmed[6..].trim(),
        _ => trimmed,
    };
    let lower = stripped.to_ascii_lowercase();
    lower.contains("nsec1") || lower.contains("ncryptsec1")
}

/// Decode a NIP-19 `npub` into the 32-byte x-only public key.
pub fn decode_npub(text: &str) -> Result<[u8; 32], IdentifierError> {
    decode_bare("npub", text)
}

/// Encode a 32-byte x-only public key as a NIP-19 `npub`.
pub fn encode_npub(public_key: &[u8; 32]) -> String {
    encode_bare("npub", public_key)
}

/// Decode a NIP-19 `note` into the 32-byte event id.
pub fn decode_note(text: &str) -> Result<[u8; 32], IdentifierError> {
    decode_bare("note", text)
}

/// Encode a 32-byte event id as a NIP-19 `note`.
pub fn encode_note(event_id: &[u8; 32]) -> String {
    encode_bare("note", event_id)
}

/// Bech32 (not bech32m) with no witness version, as NIP-19 specifies. The
/// iterator form cannot fail, so there is no error to hide.
fn encode_bare(prefix: &'static str, payload: &[u8; 32]) -> String {
    let hrp = Hrp::parse_unchecked(prefix);
    payload
        .iter()
        .copied()
        .bytes_to_fes()
        .with_checksum::<Bech32>(&hrp)
        .chars()
        .collect()
}

fn decode_bare(expected: &'static str, text: &str) -> Result<[u8; 32], IdentifierError> {
    let parsed = CheckedHrpstring::new::<Bech32>(text).map_err(|_| IdentifierError::NotBech32)?;
    let found = parsed.hrp().to_lowercase();
    // Checked before the payload is decoded, so a secret key pasted here is
    // never turned into bytes.
    if found != expected {
        return Err(IdentifierError::WrongPrefix { expected, found });
    }
    let payload: Vec<u8> = parsed.byte_iter().collect();
    <[u8; 32]>::try_from(payload).map_err(|payload| IdentifierError::WrongLength {
        found: payload.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::is_secret_key_like;

    #[test]
    fn secret_key_forms_are_recognized_before_decoding() {
        for text in [
            "nsec1secretmaterial",
            "NSEC1SECRETMATERIAL",
            "ncryptsec1secretmaterial",
            "NCRYPTSEC1SECRETMATERIAL",
        ] {
            assert!(is_secret_key_like(text), "{text:?} must be recognized");
        }
    }

    #[test]
    fn copied_secret_key_wrapping_is_recognized() {
        for text in [
            "  nsec1secretmaterial\n",
            "nostr:nsec1secretmaterial",
            "NOSTR:NCRYPTSEC1SECRETMATERIAL",
            "nostr: nsec1secretmaterial",
            "nostr:\tncryptsec1secretmaterial  ",
            "prefix nsec1secretmaterial suffix",
        ] {
            assert!(is_secret_key_like(text), "{text:?} must be recognized");
        }
    }

    #[test]
    fn public_identifier_forms_are_not_secret_keys() {
        for text in [
            "",
            "hello",
            "npub1publicmaterial",
            "note1publicmaterial",
            "nostr:npub1publicmaterial",
            "nsec2secretmaterial",
        ] {
            assert!(
                !is_secret_key_like(text),
                "{text:?} is not secret-key material"
            );
        }
    }
}
