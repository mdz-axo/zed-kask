//! NIP-34 `nostr://` clone URL parsing and RFC 3986 percent-decoding.

use crate::{GitNostrError, NostrRemoteOwner, NostrRemoteRef};

pub(crate) fn parse_nostr_remote_url(input: &str) -> Result<NostrRemoteRef, GitNostrError> {
    let trimmed = input.trim();
    let rest = trimmed.strip_prefix("nostr://").ok_or_else(|| {
        GitNostrError::InvalidNostrUrl("URL must start with nostr://".to_string())
    })?;
    if rest.is_empty() {
        return Err(GitNostrError::InvalidNostrUrl(
            "URL is missing target authority".to_string(),
        ));
    }
    if rest.contains('?') || rest.contains('#') {
        return Err(GitNostrError::InvalidNostrUrl(
            "nostr:// URLs must not contain query strings or fragments".to_string(),
        ));
    }

    let segments: Vec<&str> = rest.split('/').collect();
    match segments.as_slice() {
        // `nostr://<naddr>`
        [single] => {
            if !single.starts_with("naddr1") || single.len() < 16 {
                return Err(GitNostrError::InvalidNostrUrl(
                    "single-segment nostr:// URL must be a NIP-19 naddr".to_string(),
                ));
            }
            Ok(NostrRemoteRef::Address {
                naddr: (*single).to_string(),
            })
        }
        // `nostr://<npub|nip05>/<identifier>`
        [owner_raw, id_raw] => {
            let owner = parse_owner(owner_raw)?;
            let identifier = percent_decode(id_raw)?;
            if identifier.trim().is_empty() {
                return Err(GitNostrError::InvalidNostrUrl(
                    "repository identifier must not be empty".to_string(),
                ));
            }
            Ok(NostrRemoteRef::Named {
                owner,
                relay_hint: None,
                identifier,
            })
        }
        // `nostr://<npub|nip05>/<relay-hint>/<identifier>`
        [owner_raw, relay_raw, id_raw] => {
            let owner = parse_owner(owner_raw)?;
            let relay_decoded = percent_decode(relay_raw)?;
            if relay_decoded.trim().is_empty() {
                return Err(GitNostrError::InvalidNostrUrl(
                    "relay hint segment must not be empty".to_string(),
                ));
            }
            let relay_hint = normalize_relay_hint(&relay_decoded)?;
            let identifier = percent_decode(id_raw)?;
            if identifier.trim().is_empty() {
                return Err(GitNostrError::InvalidNostrUrl(
                    "repository identifier must not be empty".to_string(),
                ));
            }
            Ok(NostrRemoteRef::Named {
                owner,
                relay_hint: Some(relay_hint),
                identifier,
            })
        }
        _ => Err(GitNostrError::InvalidNostrUrl(
            "expected nostr://<naddr>, nostr://<owner>/<id>, or nostr://<owner>/<relay-hint>/<id>"
                .to_string(),
        )),
    }
}

fn parse_owner(raw: &str) -> Result<NostrRemoteOwner, GitNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(GitNostrError::InvalidNostrUrl(
            "owner segment must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with("npub1") {
        let pubkey = hkask_nostr_core::decode_npub(trimmed).map_err(|_| {
            GitNostrError::InvalidNostrUrl(format!("invalid npub owner `{trimmed}`"))
        })?;
        return Ok(NostrRemoteOwner::Npub {
            npub: trimmed.to_string(),
            pubkey_hex: hex_encode_32(&pubkey),
        });
    }
    // NIP-05 identifier (`user@domain` or bare domain such as `purplekarrot.net`).
    if let Some((local, domain)) = trimmed.split_once('@') {
        if local.is_empty() || !is_valid_domain(domain) {
            return Err(GitNostrError::InvalidNostrUrl(format!(
                "invalid NIP-05 owner `{trimmed}`"
            )));
        }
        return Ok(NostrRemoteOwner::Nip05(trimmed.to_ascii_lowercase()));
    }
    if is_valid_domain(trimmed) {
        return Ok(NostrRemoteOwner::Nip05(trimmed.to_ascii_lowercase()));
    }
    Err(GitNostrError::InvalidNostrUrl(format!(
        "owner `{trimmed}` is neither a valid npub nor a NIP-05 identifier"
    )))
}

fn is_valid_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn normalize_relay_hint(decoded: &str) -> Result<String, GitNostrError> {
    let candidate = if decoded.starts_with("wss://") || decoded.starts_with("ws://") {
        decoded.to_string()
    } else {
        format!("wss://{decoded}")
    };
    let parsed = url::Url::parse(&candidate).map_err(|err| {
        GitNostrError::InvalidNostrUrl(format!("invalid relay hint `{decoded}`: {err}"))
    })?;
    if !matches!(parsed.scheme(), "ws" | "wss") || parsed.host_str().is_none() {
        return Err(GitNostrError::InvalidNostrUrl(format!(
            "relay hint `{decoded}` must resolve to a ws:// or wss:// host"
        )));
    }
    Ok(candidate)
}

fn percent_decode(input: &str) -> Result<String, GitNostrError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 >= bytes.len() {
                return Err(GitNostrError::InvalidNostrUrl(
                    "truncated percent-escape in nostr:// URL".to_string(),
                ));
            }
            let hi = from_hex(bytes[idx + 1]).ok_or_else(|| {
                GitNostrError::InvalidNostrUrl("invalid percent-escape hex".to_string())
            })?;
            let lo = from_hex(bytes[idx + 2]).ok_or_else(|| {
                GitNostrError::InvalidNostrUrl("invalid percent-escape hex".to_string())
            })?;
            out.push((hi << 4) | lo);
            idx += 3;
        } else {
            out.push(bytes[idx]);
            idx += 1;
        }
    }
    String::from_utf8(out).map_err(|_| {
        GitNostrError::InvalidNostrUrl("percent-decoded segment is not valid UTF-8".to_string())
    })
}

fn from_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_encode_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Normalize a GitHub HTTPS or SSH remote URL into a credential-free
/// `https://github.com/<owner>/<repo>.git` clone URL suitable for a NIP-34
/// `kind: 30617` announcement.
pub(crate) fn normalize_github_clone_url(remote_url: &str) -> Option<String> {
    let trimmed = remote_url.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }

    let raw_path = if let Some((prefix, rest)) = trimmed.split_once(':')
        && !rest.starts_with("//")
    {
        if !prefix.eq_ignore_ascii_case("git@github.com") {
            return None;
        }
        rest
    } else {
        let parsed = url::Url::parse(trimmed).ok()?;
        let host = parsed.host_str()?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        if parsed.query().is_some() || parsed.fragment().is_some() {
            return None;
        }
        match parsed.scheme() {
            "https" => {
                if !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.port().is_some()
                {
                    return None;
                }
            }
            "ssh" => {
                if parsed.username() != "git"
                    || parsed.password().is_some()
                    || !matches!(parsed.port(), None | Some(22))
                {
                    return None;
                }
            }
            _ => return None,
        }
        // `parsed` borrows nothing from `trimmed`, so extract the path slice below.
        let path_str = parsed.path();
        return format_github_owner_repo(path_str);
    };

    if raw_path.contains('@') || raw_path.contains('?') || raw_path.contains('#') {
        return None;
    }
    format_github_owner_repo(raw_path)
}

fn format_github_owner_repo(raw_path: &str) -> Option<String> {
    let clean = raw_path.trim_matches('/').trim_end_matches(".git");
    let mut parts = clean.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty()
        || repo.is_empty()
        || parts.next().is_some()
        || !is_safe_github_segment(owner)
        || !is_safe_github_segment(repo)
    {
        return None;
    }
    Some(format!("https://github.com/{owner}/{repo}.git"))
}

fn is_safe_github_segment(seg: &str) -> bool {
    !matches!(seg, "." | "..")
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
