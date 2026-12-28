//! Pure protocol admission and payload validation for editor-signed Nostr operations.

use hkask_ipc_wire::inference_ipc::InferenceErrorPayload;
use hkask_ipc_wire::nostr_wire::{
    BlossomBlobSummary, MAX_BLOSSOM_UPLOAD_AUTH_TTL_SECS, MAX_BLOSSOM_UPLOAD_BYTES,
    MAX_CONTENT_CHARS, MAX_MEDIA_ATTACHMENTS, NostrArticleWire, NostrDeletionWire,
    NostrFollowsWire, NostrGitNip34Wire, NostrHighlightWire, NostrKanbanNip100Wire, NostrListWire,
    NostrMediaAttachment, NostrNutzapWire, NostrProfileWire, NostrQuoteWire, NostrReactionWire,
    NostrReplyWire, NostrRepostWire, NostrWonWire, NostrZapRequestWire,
};

use super::NostrSignOperation;

pub(super) fn refusal(code: &str, message: impl Into<String>) -> InferenceErrorPayload {
    InferenceErrorPayload {
        code: code.into(),
        message: message.into(),
        status: None,
    }
}

/// The grant prologue shared by every `admit_*` operation: the caller must
/// hold the parent-granted authority, and the refusal names the action and
/// the authority exactly as the per-operation checks did. `authority_label`
/// is the human-facing grant name in the message (`host/sign_nostr_note`
/// or `host/sign_nostr_zap`), kept separate from the `authority` constant
/// so the message text stays identical to the pre-extraction checks.
fn require_sign_grant(
    grant: Option<&str>,
    authority: &str,
    authority_label: &str,
    action: &str,
) -> Result<(), InferenceErrorPayload> {
    if !crate::delegation_grants::grant_holds(grant, authority) {
        return Err(refusal(
            "Auth",
            format!("Signing {action} requires the parent-granted {authority_label} authority"),
        ));
    }
    Ok(())
}

/// The required-payload prologue shared by every `admit_*` operation.
/// `message` is the operation's own field name (and, where present, its
/// `SignNostr*` method suffix), preserved verbatim.
fn require_payload<'a, T>(
    payload: Option<&'a T>,
    message: &str,
) -> Result<&'a T, InferenceErrorPayload> {
    payload.ok_or_else(|| refusal("InvalidArgument", message))
}

/// The checks the tokio dispatch runs before anything is enqueued: the
/// grant and the shape of the note. Pure.
pub(crate) fn admit(
    grant: Option<&str>,
    content: Option<&str>,
    created_at: Option<u64>,
) -> Result<(String, u64), InferenceErrorPayload> {
    if !crate::delegation_grants::grant_holds(grant, crate::delegation_grants::NOSTR_SIGN) {
        return Err(refusal(
            "Auth",
            "Signing a Nostr note requires the parent-granted host/sign_nostr_note authority \
             (kask.mcp.delegated_tools for this server)",
        ));
    }
    let content = content.unwrap_or_default();
    if content.trim().is_empty() {
        return Err(refusal("InvalidArgument", "the note has no text"));
    }
    if content.chars().count() > MAX_CONTENT_CHARS {
        return Err(refusal(
            "InvalidArgument",
            format!("the note is longer than {MAX_CONTENT_CHARS} characters"),
        ));
    }
    let Some(created_at) = created_at else {
        return Err(refusal("InvalidArgument", "the note has no created_at"));
    };
    Ok((content.to_string(), created_at))
}

fn extract_url_host(raw: &str, expected_schemes: &[&str]) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let (scheme, rest) = trimmed.split_once("://")?;
    let scheme_lower = scheme.to_ascii_lowercase();
    if !expected_schemes.contains(&scheme_lower.as_str()) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let host = if let Some(after_open) = authority.strip_prefix('[') {
        after_open.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    if host.is_empty() {
        return None;
    }
    Some((
        scheme_lower,
        host.trim_end_matches('.').to_ascii_lowercase(),
    ))
}

pub(super) fn is_loopback_relay_url(raw: &str) -> bool {
    let Some((_, host)) = extract_url_host(raw, &["ws", "wss"]) else {
        return false;
    };
    host == "127.0.0.1" || host == "localhost" || host == "::1"
}

fn is_public_https_media_url(raw: &str) -> bool {
    let Some((scheme, host)) = extract_url_host(raw, &["https"]) else {
        return false;
    };
    if scheme != "https" {
        return false;
    }
    // D109-1: single-label names resolve through local search domains, so
    // they are not public media endpoints.
    if !hkask_types::net_guard::is_public_fqdn(&host) {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return hkask_types::net_guard::is_public_ip(ip);
    }
    true
}

/// Refuse a public note carrying local/non-HTTPS media URLs. Used by
/// `admit_note` (client-declared relays) and re-checked in `handle` against
/// the live configured public relays (D109-2).
pub(super) fn validate_public_imeta(
    imeta: &[NostrMediaAttachment],
) -> Result<(), InferenceErrorPayload> {
    for attachment in imeta {
        if !is_public_https_media_url(&attachment.url)
            || attachment
                .fallback_urls
                .iter()
                .any(|url| !is_public_https_media_url(url))
        {
            return Err(refusal(
                "InvalidArgument",
                "a note published to public seed relays cannot carry a local or non-https media URL in imeta",
            ));
        }
    }
    Ok(())
}

/// Admit a note sign request (including optional NIP-92 `imeta` attachments,
/// optional NIP-10 quote target, and optional decoupled `t` hashtags).
pub(crate) fn admit_note(
    grant: Option<&str>,
    content: Option<&str>,
    created_at: Option<u64>,
    relays: Vec<String>,
    imeta: Vec<NostrMediaAttachment>,
    quote: Option<NostrQuoteWire>,
    pow_bits: Option<u8>,
    hashtags: Vec<String>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    if let Some(bits) = pow_bits
        && (bits == 0 || bits > hkask_nostr_core::MAX_NIP13_POW_BITS)
    {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "pow_bits must be between 1 and {}",
                hkask_nostr_core::MAX_NIP13_POW_BITS
            ),
        ));
    }
    let (content, created_at) = admit(grant, content, created_at)?;
    if imeta.len() > MAX_MEDIA_ATTACHMENTS {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "at most {MAX_MEDIA_ATTACHMENTS} media attachments may be signed onto one note"
            ),
        ));
    }
    if hashtags.len() > 16 {
        return Err(refusal(
            "InvalidArgument",
            "at most 16 hashtags may be signed onto one note",
        ));
    }
    let mut normalized_hashtags = Vec::with_capacity(hashtags.len());
    for raw in hashtags {
        let tag = raw.trim().trim_start_matches('#').to_ascii_lowercase();
        if tag.is_empty()
            || tag.chars().count() > 64
            || tag.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(refusal(
                "InvalidArgument",
                "hashtags must be 1..=64 non-whitespace characters",
            ));
        }
        if !normalized_hashtags.contains(&tag) {
            normalized_hashtags.push(tag);
        }
    }
    if let Some(q) = &quote {
        let valid_hex =
            |s: &str| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if !valid_hex(&q.event_id_hex) || !valid_hex(&q.author_pubkey_hex) {
            return Err(refusal(
                "InvalidArgument",
                "quote event_id_hex and author_pubkey_hex must be 64 lowercase hex characters",
            ));
        }
        if let Some(hint) = q.relay_hint.as_deref().map(str::trim)
            && !hint.is_empty()
            && !hint.starts_with("wss://")
        {
            return Err(refusal(
                "InvalidArgument",
                "quote relay_hint must be empty or start with wss://",
            ));
        }
    }
    let publishing_to_public_relays = relays.iter().any(|r| !is_loopback_relay_url(r));
    if publishing_to_public_relays {
        validate_public_imeta(&imeta)?;
    }
    Ok(NostrSignOperation::Note {
        content,
        created_at,
        relays,
        imeta,
        quote,
        pow_bits,
        hashtags: normalized_hashtags,
    })
}

/// Admit a BUD-11 Blossom upload authorization sign request before enqueueing.
pub(crate) fn admit_blossom_upload(
    grant: Option<&str>,
    created_at: Option<u64>,
    expiration: Option<u64>,
    server_domains: Vec<String>,
    server_urls: Vec<String>,
    blobs: Vec<BlossomBlobSummary>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    if !crate::delegation_grants::grant_holds(grant, crate::delegation_grants::NOSTR_SIGN) {
        return Err(refusal(
            "Auth",
            "Signing a Blossom upload token requires the parent-granted host/sign_nostr_note authority \
             (kask.mcp.delegated_tools for this server)",
        ));
    }
    let Some(created_at) = created_at else {
        return Err(refusal(
            "InvalidArgument",
            "the Blossom token has no created_at",
        ));
    };
    let Some(expiration) = expiration else {
        return Err(refusal(
            "InvalidArgument",
            "the Blossom token has no expiration",
        ));
    };
    if expiration <= created_at {
        return Err(refusal(
            "InvalidArgument",
            "the Blossom token expiration must be strictly after created_at",
        ));
    }
    if expiration - created_at > MAX_BLOSSOM_UPLOAD_AUTH_TTL_SECS {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "the Blossom token TTL must not exceed {MAX_BLOSSOM_UPLOAD_AUTH_TTL_SECS} seconds"
            ),
        ));
    }
    if server_domains.is_empty() || server_domains.len() > hkask_nostr_signer::MAX_BLOSSOM_SERVERS {
        return Err(refusal(
            "InvalidArgument",
            "the Blossom token must name between 1 and 8 server domains",
        ));
    }
    if server_urls.len() != server_domains.len() {
        return Err(refusal(
            "InvalidArgument",
            "Blossom server_urls must match server_domains one-to-one",
        ));
    }
    for (raw_url, raw_domain) in server_urls.iter().zip(server_domains.iter()) {
        let parsed = url::Url::parse(raw_url).map_err(|_| {
            refusal(
                "InvalidArgument",
                format!("invalid Blossom server_url: {raw_url}"),
            )
        })?;
        if !matches!(parsed.scheme(), "https" | "http") {
            return Err(refusal(
                "InvalidArgument",
                format!("Blossom server_url must use http or https: {raw_url}"),
            ));
        }
        let Some(host) = parsed.host_str() else {
            return Err(refusal(
                "InvalidArgument",
                format!("Blossom server_url has no host: {raw_url}"),
            ));
        };
        if raw_domain != raw_domain.trim() {
            return Err(refusal(
                "InvalidArgument",
                format!("Blossom server_domain contains surrounding whitespace: '{raw_domain}'"),
            ));
        }
        let host_lower = host.to_ascii_lowercase();
        let host_with_port = parsed.port().map(|port| format!("{host_lower}:{port}"));
        let domain_lower = raw_domain.to_ascii_lowercase();
        let matches_host =
            domain_lower == host_lower || host_with_port.as_deref() == Some(domain_lower.as_str());
        if !matches_host {
            return Err(refusal(
                "InvalidArgument",
                format!(
                    "Blossom server_domain '{raw_domain}' does not match server_url '{raw_url}'"
                ),
            ));
        }
    }
    if blobs.is_empty() || blobs.len() > MAX_MEDIA_ATTACHMENTS {
        return Err(refusal(
            "InvalidArgument",
            format!("between 1 and {MAX_MEDIA_ATTACHMENTS} media files may be uploaded per note"),
        ));
    }
    for blob in &blobs {
        if blob.path.trim().is_empty() || blob.mime_type.trim().is_empty() {
            return Err(refusal(
                "InvalidArgument",
                "each Blossom blob must name its file path and MIME type",
            ));
        }
        if blob.size == 0 || blob.size > MAX_BLOSSOM_UPLOAD_BYTES {
            return Err(refusal(
                "InvalidArgument",
                format!(
                    "Blossom blob size {} is outside 1..={MAX_BLOSSOM_UPLOAD_BYTES} bytes",
                    blob.size
                ),
            ));
        }
    }
    Ok(NostrSignOperation::BlossomUpload {
        created_at,
        expiration,
        server_domains,
        server_urls,
        blobs,
    })
}

/// Admit a NIP-57 `kind: 9734` zap request (requires `host/sign_nostr_zap`).
pub(crate) fn admit_zap_request(
    grant: Option<&str>,
    payload: Option<&NostrZapRequestWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_ZAP_SIGN,
        "host/sign_nostr_zap",
        "a Nostr zap request",
    )?;
    let payload = require_payload(payload, "nostr_zap_request payload is required")?;
    if payload.amount_msat == 0 {
        return Err(refusal(
            "InvalidArgument",
            "zap amount_msat must be greater than zero",
        ));
    }
    if payload.relays.is_empty() {
        return Err(refusal(
            "InvalidArgument",
            "zap request must name at least one relay",
        ));
    }
    Ok(NostrSignOperation::ZapRequest(payload.clone()))
}

/// Verify the child-asserted nutzap value against the proofs themselves and
/// require every proof to be P2PK-locked to the displayed target. The approval
/// prompt and the signed proofs therefore refer to the same value and lock.
fn verify_nutzap_value_and_lock(payload: &NostrNutzapWire) -> Result<(), InferenceErrorPayload> {
    use cashu::nuts::SpendingConditions;
    use cashu::secret::Secret;

    let p2pk =
        hkask_nostr_core::validate_nip61_p2pk_pubkey(&payload.p2pk_pubkey_hex).map_err(|_| {
            refusal(
                "InvalidArgument",
                "nutzap P2PK pubkey must be a 02-prefixed compressed public key",
            )
        })?;
    let proof_total = hkask_ipc_wire::nostr_wire::sum_nutzap_proof_amounts(&payload.proofs_json)
        .map_err(|error| refusal("InvalidArgument", format!("invalid nutzap proofs: {error}")))?;
    if proof_total == 0 {
        return Err(refusal(
            "InvalidArgument",
            "nutzap proof amount must be greater than zero",
        ));
    }
    if payload.amount_sats != proof_total {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "nutzap amount mismatch: child asserted {} sats, proofs total {proof_total} sats",
                payload.amount_sats
            ),
        ));
    }

    for proof in &payload.proofs_json {
        let value: serde_json::Value = serde_json::from_str(proof)
            .map_err(|_| refusal("InvalidArgument", "nutzap proof entry is not valid JSON"))?;
        let secret_value = value
            .get("secret")
            .cloned()
            .ok_or_else(|| refusal("InvalidArgument", "nutzap proof is missing its secret"))?;
        let secret: Secret = serde_json::from_value(secret_value).map_err(|_| {
            refusal(
                "InvalidArgument",
                "nutzap proof secret is not a valid Cashu secret",
            )
        })?;
        let conditions = SpendingConditions::try_from(&secret).map_err(|_| {
            refusal(
                "InvalidArgument",
                "nutzap proof secret does not carry P2PK spending conditions",
            )
        })?;
        let SpendingConditions::P2PKConditions { data, conditions } = conditions else {
            return Err(refusal(
                "InvalidArgument",
                "nutzap proofs must be P2PK-locked",
            ));
        };
        let mut lock_keys = vec![data.to_hex()];
        if let Some(extra) = conditions.and_then(|conditions| conditions.pubkeys) {
            lock_keys.extend(extra.iter().map(|key| key.to_hex()));
        }
        if !lock_keys.iter().any(|key| key.eq_ignore_ascii_case(&p2pk)) {
            return Err(refusal(
                "InvalidArgument",
                "nutzap proof P2PK lock does not match the approved target",
            ));
        }
    }
    Ok(())
}

/// Admit a NIP-61 `kind: 9321` nutzap (requires `host/sign_nostr_zap`).
pub(crate) fn admit_nutzap(
    grant: Option<&str>,
    payload: Option<&NostrNutzapWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_ZAP_SIGN,
        "host/sign_nostr_zap",
        "a Nostr nutzap",
    )?;
    let payload = require_payload(payload, "nostr_nutzap payload is required")?;
    if payload.proofs_json.is_empty() {
        return Err(refusal(
            "InvalidArgument",
            "nutzap must include at least one Cashu proof",
        ));
    }
    verify_nutzap_value_and_lock(payload)?;
    Ok(NostrSignOperation::Nutzap(payload.clone()))
}

/// Admit a NIP-25 `kind: 7` reaction (requires `host/sign_nostr_note`).
pub(crate) fn admit_reaction(
    grant: Option<&str>,
    payload: Option<&NostrReactionWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr reaction",
    )?;
    let payload = require_payload(payload, "nostr_reaction payload is required")?;
    if payload.content.trim().is_empty() || payload.content.trim().chars().count() > 32 {
        return Err(refusal(
            "InvalidArgument",
            "reaction content must be 1..=32 characters",
        ));
    }
    Ok(NostrSignOperation::Reaction(payload.clone()))
}

/// Admit a NIP-10 (`kind: 1`) or NIP-22 (`kind: 1111`) reply (requires `host/sign_nostr_note`).
pub(crate) fn admit_reply(
    grant: Option<&str>,
    payload: Option<&NostrReplyWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr reply",
    )?;
    let payload = require_payload(payload, "nostr_reply payload is required")?;
    if payload.content.trim().is_empty() {
        return Err(refusal("InvalidArgument", "the reply has no text"));
    }
    if payload.content.chars().count() > MAX_CONTENT_CHARS {
        return Err(refusal(
            "InvalidArgument",
            format!("the reply is longer than {MAX_CONTENT_CHARS} characters"),
        ));
    }
    if let Some(bits) = payload.pow_bits
        && (bits == 0 || bits > hkask_nostr_core::MAX_NIP13_POW_BITS)
    {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "pow_bits must be between 1 and {}",
                hkask_nostr_core::MAX_NIP13_POW_BITS
            ),
        ));
    }
    Ok(NostrSignOperation::Reply(payload.clone()))
}

/// Admit a NIP-09 `kind: 5` deletion request (requires `host/sign_nostr_note`;
/// always prompts the operator regardless of `autopublish`).
pub(crate) fn admit_deletion(
    grant: Option<&str>,
    payload: Option<&NostrDeletionWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr deletion request",
    )?;
    let payload = require_payload(payload, "nostr_deletion payload is required")?;
    if payload.target_event_ids.is_empty()
        || payload.target_event_ids.len() > hkask_nostr_signer::MAX_DELETION_TARGETS
    {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "deletion request must name between 1 and {} target event ids",
                hkask_nostr_signer::MAX_DELETION_TARGETS
            ),
        ));
    }
    if payload.reason.chars().count() > MAX_CONTENT_CHARS {
        return Err(refusal(
            "InvalidArgument",
            format!("deletion reason exceeds {MAX_CONTENT_CHARS} characters"),
        ));
    }
    Ok(NostrSignOperation::Deletion(payload.clone()))
}

/// Admit a NIP-18 repost (`kind: 6` or `kind: 16`).
pub(crate) fn admit_repost(
    grant: Option<&str>,
    payload: Option<&NostrRepostWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr repost",
    )?;
    let payload = require_payload(payload, "nostr_repost payload is required")?;
    Ok(NostrSignOperation::Repost(payload.clone()))
}

/// Admit a NIP-02 `kind: 3` follow list (requires `host/sign_nostr_note`;
/// always prompts the operator regardless of `autopublish`).
pub(crate) fn admit_follows(
    grant: Option<&str>,
    payload: Option<&NostrFollowsWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr follow list",
    )?;
    let payload = require_payload(payload, "nostr_follows payload is required")?;
    if payload.followed_pubkeys_hex.len() > hkask_nostr_signer::MAX_FOLLOWS {
        return Err(refusal(
            "InvalidArgument",
            format!(
                "follow list exceeds maximum of {} pubkeys",
                hkask_nostr_signer::MAX_FOLLOWS
            ),
        ));
    }
    Ok(NostrSignOperation::Follows(payload.clone()))
}

/// Admit a NIP-84 `kind: 9802` highlight sign request.
pub(crate) fn admit_highlight(
    grant: Option<&str>,
    payload: Option<&NostrHighlightWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr highlight",
    )?;
    let payload = require_payload(
        payload,
        "nostr_highlight payload is required for SignNostrHighlight",
    )?;
    if payload.quoted_text.trim().is_empty() || payload.quoted_text.chars().count() > 4_000 {
        return Err(refusal(
            "InvalidArgument",
            "highlight quoted_text must be non-empty and at most 4000 characters",
        ));
    }
    Ok(NostrSignOperation::Highlight(payload.clone()))
}

/// Admit a NIP-34 Git-on-Nostr sign request, enforcing both grant authorization
/// and the dual-layer Private-vs-Public relay/URL leak gate.
pub(crate) fn admit_nip34_git(
    grant: Option<&str>,
    payload: Option<&NostrGitNip34Wire>,
    public_relays: &[String],
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a NIP-34 Git event",
    )?;
    let payload = require_payload(payload, "nostr_git_nip34 payload is required")?;
    validate_nip34_git_payload(payload, public_relays)?;
    Ok(NostrSignOperation::Nip34Git(payload.clone()))
}

/// Admit a NIP-100 Kanban-on-Nostr signing request (`kind: 30301` Board or
/// `kind: 30302` Card) after checking the `host/sign_nostr_note` grant and
/// required NIP-100 invariants.
pub(crate) fn admit_nip100_kanban(
    grant: Option<&str>,
    payload: Option<&NostrKanbanNip100Wire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a NIP-100 Kanban event",
    )?;
    let payload = require_payload(
        payload,
        "nostr_kanban payload is required for SignNostrKanban",
    )?;
    if payload.content.len() > hkask_nostr_signer::MAX_KANBAN_CONTENT_BYTES {
        return Err(refusal(
            "InvalidArgument",
            "NIP-100 content exceeds 32 KiB limit",
        ));
    }
    let first_tag = |name: &str| {
        payload
            .tags
            .iter()
            .find(|t| t.len() >= 2 && t[0] == name && !t[1].trim().is_empty())
            .map(|t| t[1].trim())
    };
    match payload.kind {
        hkask_nostr_signer::KANBAN_BOARD_KIND => {
            if first_tag("d").is_none() || first_tag("title").is_none() {
                return Err(refusal(
                    "InvalidArgument",
                    "kind 30301 kanban board requires non-empty d and title tags",
                ));
            }
            if first_tag("title").is_some_and(hkask_ipc_wire::kanban_wire::is_gemba_walk_board_name)
            {
                return Err(refusal(
                    "PermissionDenied",
                    "Gemba walk boards (including legacy-named records) are permanently local-only and cannot be signed for Nostr",
                ));
            }
        }
        hkask_nostr_signer::KANBAN_CARD_KIND => {
            if first_tag("d").is_none() || first_tag("title").is_none() {
                return Err(refusal(
                    "InvalidArgument",
                    "kind 30302 kanban card requires non-empty d and title tags",
                ));
            }
            if !first_tag("a").is_some_and(|a| a.starts_with("30301:")) {
                return Err(refusal(
                    "InvalidArgument",
                    "kind 30302 kanban card requires an a tag referencing a 30301 board coordinate",
                ));
            }
        }
        other => {
            return Err(refusal(
                "InvalidArgument",
                format!("unsupported NIP-100 kanban kind {other}; expected 30301 or 30302"),
            ));
        }
    }
    // NC-2: `u` tags are URL-bearing. The direct tool accepts arbitrary
    // tags, so apply the same public-HTTPS sanitizer the board-export path
    // uses before any signature.
    for tag in &payload.tags {
        if tag.first().map(String::as_str) == Some("u") {
            for raw in tag.iter().skip(1) {
                if hkask_kanban_nostr::sanitize_public_https_url(raw).is_none() {
                    return Err(refusal(
                        "PermissionDenied",
                        format!("NIP-100 u tag `{raw}` is not a public https URL"),
                    ));
                }
            }
        }
    }
    Ok(NostrSignOperation::Nip100Kanban(payload.clone()))
}

fn won_tag_at<'a>(tags: &'a [Vec<String>], name: &str, index: usize) -> Option<&'a Vec<String>> {
    tags.iter()
        .filter(|tag| tag.first().map(String::as_str) == Some(name))
        .nth(index)
}

fn won_event_ref(tag: &Vec<String>) -> hkask_won::EventRef {
    hkask_won::EventRef {
        event_id: tag.get(1).cloned().unwrap_or_default(),
        coordinate: None,
        relay_hint: tag.get(2).cloned().filter(|value| !value.is_empty()),
        author_pubkey: tag.get(3).cloned().filter(|value| !value.is_empty()),
    }
}

fn won_pubkey_at(tags: &[Vec<String>], index: usize) -> Option<String> {
    won_tag_at(tags, "p", index).and_then(|tag| tag.get(1).cloned())
}

/// Admit a WoN signing request after checking the `host/sign_nostr_note`
/// grant, the allowed kind set, the content bound, and the protocol tags.
pub(crate) fn admit_won(
    grant: Option<&str>,
    payload: Option<&NostrWonWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a WoN event",
    )?;
    let payload = require_payload(payload, "nostr_won payload is required for SignNostrWon")?;
    let (expected_tag, addressable) = match payload.kind {
        hkask_nostr_signer::WON_CONDITION_KIND => ("won-condition", true),
        hkask_nostr_signer::WON_OFFER_KIND => ("won-offer", true),
        hkask_nostr_signer::WON_COMMIT_KIND => ("won-commit", false),
        hkask_nostr_signer::WON_SUBMISSION_KIND => ("won-submission", true),
        hkask_nostr_signer::WON_RUBRIC_RESULT_KIND => ("won-rubric-result", false),
        hkask_nostr_signer::WON_ESCALATION_KIND => ("won-escalation", false),
        other => {
            return Err(refusal(
                "InvalidArgument",
                format!(
                    "unsupported WoN kind {other}; expected 39101, 39102, 4601, 39103, 4602 or 4603"
                ),
            ));
        }
    };
    if payload.content.len() > hkask_nostr_signer::MAX_WON_CONTENT_BYTES {
        return Err(refusal(
            "InvalidArgument",
            "WoN content exceeds 64 KiB limit",
        ));
    }
    let has_tag = |name: &str, value: &str| {
        payload
            .tags
            .iter()
            .any(|tag| tag.len() >= 2 && tag[0] == name && tag[1] == value)
    };
    if addressable
        && !payload
            .tags
            .iter()
            .any(|tag| tag.len() >= 2 && tag[0] == "d" && !tag[1].trim().is_empty())
    {
        return Err(refusal(
            "InvalidArgument",
            "addressable WoN event requires a non-empty d tag",
        ));
    }
    if !has_tag("t", expected_tag) {
        return Err(refusal(
            "InvalidArgument",
            "WoN event is missing its protocol t tag",
        ));
    }
    // Defense in depth: the editor signs only the exact canonical event the
    // WoN codec validated. A caller cannot pair valid tags with a different
    // or malformed record.
    let d = || -> Result<String, InferenceErrorPayload> {
        won_tag_at(&payload.tags, "d", 0)
            .and_then(|tag| tag.get(1).cloned())
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                refusal(
                    "InvalidArgument",
                    "addressable WoN event requires a non-empty d tag",
                )
            })
    };
    let required_ref =
        |name: &str, index: usize| -> Result<hkask_won::EventRef, InferenceErrorPayload> {
            won_tag_at(&payload.tags, "e", index)
                .map(won_event_ref)
                .ok_or_else(|| {
                    refusal(
                        "InvalidArgument",
                        format!("WoN event is missing {name} e tag"),
                    )
                })
        };
    let required_pubkey = |name: &str, index: usize| -> Result<String, InferenceErrorPayload> {
        won_pubkey_at(&payload.tags, index).ok_or_else(|| {
            refusal(
                "InvalidArgument",
                format!("WoN event is missing {name} p tag"),
            )
        })
    };
    let encoded = match payload.kind {
        hkask_nostr_signer::WON_CONDITION_KIND => {
            let record: hkask_won::Condition =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal("InvalidArgument", format!("invalid WoN condition: {error}"))
                })?;
            hkask_won::encode_condition(&record, &d()?)
        }
        hkask_nostr_signer::WON_OFFER_KIND => {
            let record: hkask_won::Offer =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal("InvalidArgument", format!("invalid WoN offer: {error}"))
                })?;
            let mut condition = required_ref("condition", 0)?;
            condition.coordinate =
                won_tag_at(&payload.tags, "a", 0).and_then(|tag| tag.get(1).cloned());
            let publisher = required_pubkey("publisher", 0)?;
            hkask_won::encode_offer(&record, &d()?, &condition, &publisher)
        }
        hkask_nostr_signer::WON_COMMIT_KIND => {
            let record: hkask_won::Commit =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal("InvalidArgument", format!("invalid WoN commit: {error}"))
                })?;
            let offer = required_ref("offer", 0)?;
            let condition = required_ref("condition", 1)?;
            hkask_won::encode_commit(&record, &offer, &condition)
        }
        hkask_nostr_signer::WON_SUBMISSION_KIND => {
            let record: hkask_won::Submission =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal(
                        "InvalidArgument",
                        format!("invalid WoN submission: {error}"),
                    )
                })?;
            let offer = required_ref("offer", 0)?;
            let commit = required_ref("commit", 1)?;
            let offeror = required_pubkey("offeror", 0)?;
            let evaluator = required_pubkey("evaluator", 1)?;
            hkask_won::encode_submission(&record, &d()?, &offer, &commit, &offeror, &evaluator)
        }
        hkask_nostr_signer::WON_RUBRIC_RESULT_KIND => {
            let record: hkask_won::RubricResult =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal(
                        "InvalidArgument",
                        format!("invalid WoN rubric result: {error}"),
                    )
                })?;
            let submission = required_ref("submission", 0)?;
            let condition = required_ref("condition", 1)?;
            let submitter = required_pubkey("submitter", 0)?;
            let offeror = required_pubkey("offeror", 1)?;
            let arbiter = required_pubkey("arbiter", 2)?;
            hkask_won::encode_rubric_result(
                &record,
                &submission,
                &condition,
                &submitter,
                &offeror,
                &arbiter,
            )
        }
        hkask_nostr_signer::WON_ESCALATION_KIND => {
            let record: hkask_won::Escalation =
                serde_json::from_str(&payload.content).map_err(|error| {
                    refusal(
                        "InvalidArgument",
                        format!("invalid WoN escalation: {error}"),
                    )
                })?;
            let condition = required_ref("condition", 0)?;
            let commit = required_ref("commit", 1)?;
            let extra: Vec<hkask_won::EventRef> = payload
                .tags
                .iter()
                .filter(|tag| tag.first().map(String::as_str) == Some("e"))
                .skip(2)
                .map(won_event_ref)
                .collect();
            let arbiter = required_pubkey("arbiter", 0)?;
            let parties: Vec<String> = payload
                .tags
                .iter()
                .filter(|tag| tag.first().map(String::as_str) == Some("p"))
                .skip(1)
                .filter_map(|tag| tag.get(1).cloned())
                .collect();
            hkask_won::encode_escalation(&record, &condition, &commit, &extra, &arbiter, &parties)
        }
        _ => unreachable!("kind was matched above"),
    }
    .map_err(|error| refusal("InvalidArgument", error.to_string()))?;
    if payload.tags != encoded.tags || payload.content != encoded.content {
        return Err(refusal(
            "InvalidArgument",
            "WoN event is not the canonical encoding of its validated record",
        ));
    }
    Ok(NostrSignOperation::Won(payload.clone()))
}

/// Validate a NIP-34 Git-on-Nostr sign payload against the allowed kind set
/// and the dual-layer Private-vs-Public relay/URL leak gate.
/// NC-1: the public NIP-34 `u` (upstream fork) tag is URL-bearing. Accept a
/// `30617:<64-lowercase-hex>:<d-tag>` coordinate or a public HTTPS URL;
/// refuse anything else before it is signed into a public event.
fn validate_public_upstream_fork_tag(raw: &str) -> Result<(), InferenceErrorPayload> {
    let trimmed = raw.trim();
    match hkask_git_nostr::classify_upstream_fork_coordinate(trimmed) {
        hkask_git_nostr::UpstreamForkCoordinate::Valid => return Ok(()),
        hkask_git_nostr::UpstreamForkCoordinate::Malformed => {
            return Err(refusal(
                "PermissionDenied",
                format!(
                    "Public NIP-34 upstream fork coordinate `{trimmed}` must be 30617:<64-lowercase-hex>:<d-tag>"
                ),
            ));
        }
        hkask_git_nostr::UpstreamForkCoordinate::NotCoordinate => {}
    }
    let parsed = url::Url::parse(trimmed).map_err(|err| {
        refusal(
            "PermissionDenied",
            format!("Public NIP-34 upstream fork `{trimmed}` is invalid: {err}"),
        )
    })?;
    let host = parsed.host().ok_or_else(|| {
        refusal(
            "PermissionDenied",
            format!("Public NIP-34 upstream fork `{trimmed}` has no host"),
        )
    })?;
    if parsed.scheme() != "https" || !hkask_types::net_guard::is_public_host(host) {
        return Err(refusal(
            "PermissionDenied",
            format!("Public git-nostr event refused non-public upstream fork `{trimmed}`"),
        ));
    }
    Ok(())
}

pub fn validate_nip34_git_payload(
    payload: &NostrGitNip34Wire,
    public_relays: &[String],
) -> Result<(), InferenceErrorPayload> {
    let allowed_kind = matches!(
        payload.kind,
        hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND
            | hkask_nostr_signer::GIT_REPO_STATE_KIND
            | hkask_nostr_signer::GIT_PATCH_KIND
            | hkask_nostr_signer::GIT_PULL_REQUEST_KIND
            | hkask_nostr_signer::GIT_PULL_REQUEST_UPDATE_KIND
            | hkask_nostr_signer::GIT_ISSUE_KIND
            | hkask_nostr_signer::GIT_STATUS_OPEN_KIND
            | hkask_nostr_signer::GIT_STATUS_APPLIED_KIND
            | hkask_nostr_signer::GIT_STATUS_CLOSED_KIND
            | hkask_nostr_signer::GIT_STATUS_DRAFT_KIND
            | hkask_nostr_signer::GIT_SERVICE_LIST_KIND
    );
    if !allowed_kind {
        return Err(refusal(
            "InvalidArgument",
            format!("kind {} is not an admitted NIP-34 Git kind", payload.kind),
        ));
    }
    if payload.relays.is_empty() {
        return Err(refusal(
            "InvalidArgument",
            "NIP-34 Git event must specify at least one target relay",
        ));
    }
    match payload.visibility.as_str() {
        "private" => {
            for relay in &payload.relays {
                // Canonical relay host identity — scheme, port, path and spelling
                // must not evade the gate, and an unparseable private relay
                // fails closed instead of bypassing it.
                let Some(relay_host) = hkask_types::net_guard::relay_url_key(relay) else {
                    return Err(refusal(
                        "InvalidArgument",
                        format!("invalid private relay URL `{relay}`"),
                    ));
                };
                let is_public = public_relays.iter().any(|public| {
                    hkask_types::net_guard::relay_url_key(public)
                        .is_some_and(|public_host| public_host == relay_host)
                });
                if is_public {
                    return Err(refusal(
                        "PermissionDenied",
                        format!(
                            "Private git-nostr connection refused to sign for public relay `{relay}`"
                        ),
                    ));
                }
            }
        }
        "public" => {
            for relay in &payload.relays {
                let parsed = url::Url::parse(relay.trim()).map_err(|err| {
                    refusal(
                        "InvalidArgument",
                        format!("invalid relay URL `{relay}`: {err}"),
                    )
                })?;
                let host = parsed.host().ok_or_else(|| {
                    refusal(
                        "InvalidArgument",
                        format!("relay URL `{relay}` has no host"),
                    )
                })?;
                if parsed.scheme() != "wss" || !hkask_types::net_guard::is_public_host(host) {
                    return Err(refusal(
                        "PermissionDenied",
                        format!("Public git-nostr connection refused non-public relay `{relay}`"),
                    ));
                }
            }
            for tag in &payload.tags {
                if tag.len() >= 2 && tag[0] == "u" {
                    for raw_url in &tag[1..] {
                        validate_public_upstream_fork_tag(raw_url)?;
                    }
                }
                if tag.len() >= 2 && matches!(tag[0].as_str(), "clone" | "web") {
                    for raw_url in &tag[1..] {
                        let parsed = url::Url::parse(raw_url.trim()).map_err(|err| {
                            refusal(
                                "PermissionDenied",
                                format!(
                                    "Public NIP-34 {} URL `{raw_url}` is invalid: {err}",
                                    tag[0]
                                ),
                            )
                        })?;
                        let host = parsed.host().ok_or_else(|| {
                            refusal(
                                "PermissionDenied",
                                format!("Public NIP-34 {} URL `{raw_url}` has no host", tag[0]),
                            )
                        })?;
                        if parsed.scheme() != "https"
                            || !hkask_types::net_guard::is_public_host(host)
                        {
                            return Err(refusal(
                                "PermissionDenied",
                                format!(
                                    "Public git-nostr event refused non-public {} URL `{raw_url}`",
                                    tag[0]
                                ),
                            ));
                        }
                    }
                }
            }
        }
        other => {
            return Err(refusal(
                "InvalidArgument",
                format!("visibility must be `private` or `public`, got `{other}`"),
            ));
        }
    }
    Ok(())
}

/// Admit a NIP-01 `kind: 0` profile metadata sign request.
pub(crate) fn admit_profile(
    grant: Option<&str>,
    payload: Option<&NostrProfileWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr profile",
    )?;
    let payload = require_payload(
        payload,
        "nostr_profile payload is required for SignNostrProfile",
    )?;
    let has_any = [
        &payload.name,
        &payload.display_name,
        &payload.about,
        &payload.picture,
        &payload.banner,
        &payload.website,
        &payload.nip05,
        &payload.lud16,
        &payload.lud06,
    ]
    .iter()
    .any(|f| f.as_deref().is_some_and(|s| !s.trim().is_empty()));
    if !has_any {
        return Err(refusal(
            "InvalidArgument",
            "at least one profile metadata field must be non-empty",
        ));
    }
    Ok(NostrSignOperation::Profile(payload.clone()))
}

/// Admit a NIP-23 `kind: 30023` long-form article sign request.
pub(crate) fn admit_article(
    grant: Option<&str>,
    payload: Option<&NostrArticleWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr article",
    )?;
    let payload = require_payload(
        payload,
        "nostr_article payload is required for SignNostrArticle",
    )?;
    if payload.title.trim().is_empty() || payload.slug.trim().is_empty() {
        return Err(refusal(
            "InvalidArgument",
            "article title and slug must be non-empty",
        ));
    }
    if payload.content.trim().is_empty()
        || payload.content.chars().count() > hkask_nostr_signer::MAX_ARTICLE_CHARS
    {
        return Err(refusal(
            "InvalidArgument",
            "article markdown body must be non-empty and at most 64000 characters",
        ));
    }
    Ok(NostrSignOperation::Article(payload.clone()))
}

/// Admit a NIP-51 `kind: 10000` (mute) or `kind: 10003` (bookmark) list sign request.
pub(crate) fn admit_list(
    grant: Option<&str>,
    payload: Option<&NostrListWire>,
) -> Result<NostrSignOperation, InferenceErrorPayload> {
    require_sign_grant(
        grant,
        crate::delegation_grants::NOSTR_SIGN,
        "host/sign_nostr_note",
        "a Nostr list",
    )?;
    let payload = require_payload(payload, "nostr_list payload is required for SignNostrList")?;
    if !matches!(
        payload.kind,
        hkask_nostr_signer::MUTE_LIST_KIND
            | hkask_nostr_signer::BOOKMARK_LIST_KIND
            | hkask_nostr_signer::RELAY_LIST_KIND
            | hkask_nostr_signer::DM_RELAYS_KIND
            | hkask_nostr_signer::NUTZAP_INFO_KIND
    ) {
        return Err(refusal(
            "InvalidArgument",
            "only kinds 10000 (mute), 10002 (NIP-65 relay list), 10003 (bookmark), 10050 (NIP-17 DM relays), and 10019 (NIP-61 nutzap info) are admitted",
        ));
    }
    if payload.event_ids_hex.len() + payload.pubkeys_hex.len() > hkask_nostr_signer::MAX_LIST_ITEMS
    {
        return Err(refusal(
            "InvalidArgument",
            "list exceeds maximum of 500 entries",
        ));
    }
    Ok(NostrSignOperation::List(payload.clone()))
}
