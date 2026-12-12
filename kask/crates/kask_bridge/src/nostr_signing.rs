//! Signing a Nostr note in the editor process, for the Nostr client MCP
//! server (D106).
//!
//! The server never holds the key. It asks over the inference IPC wire
//! (`InferenceMethod::SignNostrNote`); the request is admitted only when the
//! child's grant names `host/sign_nostr_note`; and this module, on the GPUI
//! side, applies the operator's autopublish setting, asks the operator when
//! it is off, and only then reads the two keychain slots, decrypts the key,
//! signs one untagged kind 1 note, wipes, and returns the event.
//!
//! The order is the point: the approval comes before any keychain read, so a
//! declined publish never decrypts the key, and the setting is read where the
//! signature is made, so neither the server nor a tool description can skip
//! the approval.

use std::sync::Arc;

use credentials_provider::CredentialsProvider;
use gpui::{AppContext as _, AsyncApp, PromptLevel};
use hkask_ipc_wire::inference_ipc::InferenceErrorPayload;
use hkask_ipc_wire::nostr_wire::{
    BlossomBlobSummary, MAX_BLOSSOM_UPLOAD_AUTH_TTL_SECS, MAX_BLOSSOM_UPLOAD_BYTES,
    MAX_CONTENT_CHARS, MAX_MEDIA_ATTACHMENTS, NostrArticleWire, NostrDeletionWire,
    NostrFollowsWire, NostrGitNip34Wire, NostrHighlightWire, NostrKanbanNip100Wire, NostrListWire,
    NostrMediaAttachment, NostrNutzapWire, NostrProfileWire, NostrQuoteWire, NostrReactionWire,
    NostrReplyWire, NostrRepostWire, NostrWonWire, NostrZapRequestWire,
};
use settings::Settings as _;
use tokio::sync::oneshot;
use zeroize::Zeroizing;

use crate::settings::KaskSettings;

/// What the admitted Nostr sign request asks the editor to sign.
#[derive(Debug)]
pub(crate) enum NostrSignOperation {
    /// Sign one kind 1 note (untagged, or carrying validated NIP-92 `imeta`
    /// tags and/or an optional NIP-10 quote target).
    Note {
        content: String,
        created_at: u64,
        relays: Vec<String>,
        imeta: Vec<NostrMediaAttachment>,
        quote: Option<NostrQuoteWire>,
        pow_bits: Option<u8>,
    },
    /// Sign a short-lived BUD-11 `kind: 24242` Blossom upload authorization token.
    BlossomUpload {
        created_at: u64,
        expiration: u64,
        server_domains: Vec<String>,
        server_urls: Vec<String>,
        blobs: Vec<BlossomBlobSummary>,
    },
    /// Sign a NIP-57 `kind: 9734` zap request (D110 Phase 4 — gated by
    /// `NOSTR_ZAP_SIGN`, NEVER bypassed by `autopublish`).
    ZapRequest(NostrZapRequestWire),
    /// Sign a NIP-61 `kind: 9321` nutzap event (D110 Phase 4 — gated by
    /// `NOSTR_ZAP_SIGN`, NEVER bypassed by `autopublish`).
    Nutzap(NostrNutzapWire),
    /// Sign a NIP-25 `kind: 7` reaction (<https://nostr-nips.com/nip-25>).
    Reaction(NostrReactionWire),
    /// Sign a NIP-10 (`kind: 1`) or NIP-22 (`kind: 1111`) reply/comment.
    Reply(NostrReplyWire),
    /// Sign a NIP-09 `kind: 5` event deletion request (NEVER bypassed by `autopublish`).
    Deletion(NostrDeletionWire),
    /// Sign a NIP-18 repost (`kind: 6` or `kind: 16`).
    Repost(NostrRepostWire),
    /// Sign a NIP-02 `kind: 3` follow list (NEVER bypassed by `autopublish`).
    Follows(NostrFollowsWire),
    /// Sign a NIP-23 `kind: 30023` long-form Markdown article (NEVER bypassed by `autopublish`).
    Article(NostrArticleWire),
    /// Sign a NIP-51 `kind: 10000` (mute) or `kind: 10003` (bookmark) list (NEVER bypassed by `autopublish`).
    List(NostrListWire),
    /// Sign a NIP-01 `kind: 0` profile metadata event (NEVER bypassed by `autopublish`).
    Profile(NostrProfileWire),
    /// Sign a NIP-84 `kind: 9802` highlight event (<https://nostr-nips.com/nip-84>).
    Highlight(NostrHighlightWire),
    /// Sign a NIP-34 Git-on-Nostr event (`30617`, `30618`, `1617`–`1619`, `10317`).
    /// Announcements, patches, PRs, Grasp lists, and any Private->Public
    /// escalation are NEVER bypassed by `autopublish`.
    Nip34Git(NostrGitNip34Wire),
    /// Sign a NIP-100 Kanban-on-Nostr event (`30301` Board or `30302` Card).
    /// Board publications (`30301`) are NEVER bypassed by `autopublish`.
    Nip100Kanban(NostrKanbanNip100Wire),
    /// Sign a WoN event (Condition 39101, Offer 39102, Commit 4601, Submission
    /// 39103, Rubric Result 4602, or Escalation 4603). Always requires native approval.
    Won(NostrWonWire),
}

/// The admitted sign request, carried from the tokio dispatch task to the
/// GPUI-side task over a channel (the `WorktreeSpawnRequest` pattern).
pub(crate) struct NostrSignRequest {
    pub(crate) operation: NostrSignOperation,
    pub(crate) grant: String,
    pub(crate) reply: oneshot::Sender<Result<serde_json::Value, InferenceErrorPayload>>,
}

pub(crate) const NOSTR_SIGN_QUEUE_CAPACITY: usize = 8;

/// The label on the note approval's affirmative button.
pub const APPROVE_LABEL: &str = "Publish";
/// The label on the note approval's negative button.
pub const DECLINE_LABEL: &str = "Don't publish";
/// The label on the Blossom upload approval's affirmative button.
pub const UPLOAD_APPROVE_LABEL: &str = "Upload";
/// The label on the Blossom upload approval's negative button.
pub const UPLOAD_DECLINE_LABEL: &str = "Don't upload";
/// Affirmative label on zap/nutzap approval modal (never bypassed by autopublish).
pub const ZAP_APPROVE_LABEL: &str = "Approve Zap";
/// Negative label on zap/nutzap approval modal.
pub const ZAP_DECLINE_LABEL: &str = "Decline";
/// Affirmative label on NIP-09 deletion modal (never bypassed by autopublish).
pub const DELETE_APPROVE_LABEL: &str = "Request Deletion";
/// Negative label on NIP-09 deletion modal.
pub const DELETE_DECLINE_LABEL: &str = "Cancel";

fn refusal(code: &str, message: impl Into<String>) -> InferenceErrorPayload {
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

fn is_loopback_relay_url(raw: &str) -> bool {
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
fn validate_public_imeta(imeta: &[NostrMediaAttachment]) -> Result<(), InferenceErrorPayload> {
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

/// Admit a note sign request (including optional NIP-92 `imeta` attachments
/// and optional NIP-10 quote target).
pub(crate) fn admit_note(
    grant: Option<&str>,
    content: Option<&str>,
    created_at: Option<u64>,
    relays: Vec<String>,
    imeta: Vec<NostrMediaAttachment>,
    quote: Option<NostrQuoteWire>,
    pow_bits: Option<u8>,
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
            if first_tag("title").is_some_and(|t| t.eq_ignore_ascii_case("Algedonic review")) {
                return Err(refusal(
                    "PermissionDenied",
                    "Algedonic review boards are permanently local-only and cannot be signed for Nostr",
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
            | hkask_nostr_signer::GIT_GRASP_LIST_KIND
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
        &payload.website,
        &payload.nip05,
        &payload.lud16,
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

/// What the operator is shown when autopublish is off. The whole text is in
/// the detail so what is approved is what is signed.
pub(crate) fn approval_text(npub: &str, relays: &[String]) -> String {
    let identity = if npub.is_empty() {
        "the saved key".to_string()
    } else {
        npub.to_string()
    };
    let targets = if relays.is_empty() {
        "no relay".to_string()
    } else {
        relays.join(", ")
    };
    format!("The Curator wants to publish this note as {identity} to {targets}.")
}

/// Prompt message for approving a Blossom media upload before bytes leave the machine.
pub(crate) fn upload_approval_text(npub: &str, server_urls: &[String]) -> String {
    let identity = if npub.is_empty() {
        "the saved key".to_string()
    } else {
        npub.to_string()
    };
    let targets = if server_urls.is_empty() {
        "no Blossom server".to_string()
    } else {
        server_urls.join(", ")
    };
    format!("The Curator wants to upload media as {identity} to {targets}.")
}

fn note_approval_detail(content: &str, imeta: &[NostrMediaAttachment]) -> String {
    if imeta.is_empty() {
        return content.to_string();
    }
    let mut detail = content.to_string();
    detail.push_str("\n\nMedia attachments (NIP-92 imeta):");
    for att in imeta {
        detail.push_str(&format!(
            "\n- {} ({}, {} bytes, sha256: {})",
            att.url, att.mime_type, att.size, att.sha256
        ));
    }
    detail
}

fn upload_approval_detail(blobs: &[BlossomBlobSummary]) -> String {
    blobs
        .iter()
        .map(|blob| {
            format!(
                "{} ({} bytes, {}, sha256: {})",
                blob.path, blob.size, blob.mime_type, blob.sha256
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether the operator's answer index on a prompt built with
/// `[APPROVE_LABEL, DECLINE_LABEL]` is an approval. A closed prompt (the
/// window went away) is not.
pub(crate) fn answer_approves<E>(answer: Result<usize, E>) -> bool {
    matches!(answer, Ok(0))
}

/// Decrypt, check and sign a plain kind 1 note straight from the two
/// slots. Retained for the direct-signing tests; the production path goes
/// through `sign_operation_after_approval`. `configured_npub` is
/// `kask.nostr.npub` as set; empty means none, and then the key's own
/// identity is the identity.
#[cfg(test)]
pub(crate) fn sign_with_slots(
    ncryptsec: &str,
    password: &str,
    configured_npub: &str,
    content: &str,
    created_at: u64,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    sign_operation_with_slots(
        ncryptsec,
        password,
        configured_npub,
        &NostrSignOperation::Note {
            content: content.to_string(),
            created_at,
            relays: Vec::new(),
            imeta: Vec::new(),
            quote: None,
            pow_bits: None,
        },
    )
}

pub(crate) fn sign_operation_with_slots(
    ncryptsec: &str,
    password: &str,
    configured_npub: &str,
    operation: &NostrSignOperation,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    let key = hkask_nostr_signer::decrypt_ncryptsec(ncryptsec, password).map_err(|_| {
        refusal(
            "Auth",
            "the saved key did not open under the saved password",
        )
    })?;
    let npub = hkask_nostr_core::encode_npub(&key.x_only_public_key());
    let configured = configured_npub.trim();
    if !configured.is_empty() && configured != npub {
        return Err(refusal(
            "Auth",
            "the saved key is not the identity set in kask.nostr.npub; nothing was signed",
        ));
    }
    let event = sign_operation_with_key(&key, operation)?;
    if matches!(operation, NostrSignOperation::Won(_)) {
        hkask_won::decode_event(&event).map_err(|error| {
            refusal(
                "InvalidArgument",
                format!("signed WoN event failed its own validation: {error}"),
            )
        })?;
    }
    drop(key);
    serde_json::from_str(&event.to_json()).map_err(|error| {
        refusal(
            "Json",
            format!("the signed event did not serialize: {error}"),
        )
    })
}

fn sign_operation_with_key(
    key: &hkask_nostr_signer::SecretKey,
    operation: &NostrSignOperation,
) -> Result<hkask_nostr_core::Event, InferenceErrorPayload> {
    let event = match operation {
        NostrSignOperation::Note {
            content,
            created_at,
            imeta,
            quote,
            pow_bits,
            ..
        } if imeta.is_empty() && quote.is_none() && pow_bits.is_none() => {
            hkask_nostr_signer::sign_event(
                &key,
                hkask_nostr_signer::NOTE_KIND,
                *created_at,
                content,
            )
            .map_err(|error| refusal("Generation", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Note {
            content,
            created_at,
            imeta,
            quote,
            pow_bits,
            ..
        } => {
            let attachments: Vec<hkask_nostr_signer::ImetaAttachment> = imeta
                .iter()
                .map(|att| hkask_nostr_signer::ImetaAttachment {
                    url: att.url.clone(),
                    mime_type: att.mime_type.clone(),
                    sha256: att.sha256.clone(),
                    size: att.size,
                    dimensions: att.dimensions,
                    fallback_urls: att.fallback_urls.clone(),
                })
                .collect();
            let quote_target = quote.as_ref().map(|q| hkask_nostr_signer::QuoteTarget {
                event_id_hex: q.event_id_hex.clone(),
                author_pubkey_hex: q.author_pubkey_hex.clone(),
                relay_hint: q.relay_hint.clone(),
            });
            hkask_nostr_signer::sign_note_with_imeta_quote_and_pow(
                &key,
                *created_at,
                content,
                &attachments,
                quote_target.as_ref(),
                *pow_bits,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::BlossomUpload {
            created_at,
            expiration,
            server_domains,
            blobs,
            ..
        } => {
            let hashes: Vec<String> = blobs.iter().map(|blob| blob.sha256.clone()).collect();
            hkask_nostr_signer::sign_blossom_upload_auth(
                &key,
                *created_at,
                *expiration,
                server_domains,
                &hashes,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::ZapRequest(zap) => hkask_nostr_signer::sign_zap_request(
            &key,
            zap.created_at,
            &zap.recipient_pubkey_hex,
            zap.amount_msat,
            &zap.relays,
            zap.lnurl.as_deref(),
            zap.event_id_hex.as_deref(),
            &zap.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Nutzap(nz) => hkask_nostr_signer::sign_nutzap(
            &key,
            nz.created_at,
            &nz.recipient_pubkey_hex,
            &nz.mint_url,
            &nz.proofs_json,
            nz.event_id_hex.as_deref(),
            &nz.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Reaction(rx) => hkask_nostr_signer::sign_reaction(
            &key,
            rx.created_at,
            &rx.target_event_id_hex,
            &rx.target_pubkey_hex,
            &rx.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Reply(reply) => {
            let target = hkask_nostr_signer::ReplyTarget {
                root_event_id_hex: reply.root_event_id_hex.clone(),
                reply_to_event_id_hex: reply.reply_to_event_id_hex.clone(),
                // A top-level reply names one author for both roles. A nested
                // NIP-22 comment may name the root author separately; the
                // immediate parent author is always `target_pubkey_hex`.
                root_author_pubkey_hex: reply
                    .root_author_pubkey_hex
                    .clone()
                    .unwrap_or_else(|| reply.target_pubkey_hex.clone()),
                parent_author_pubkey_hex: reply.target_pubkey_hex.clone(),
                root_kind: reply.root_kind,
            };
            hkask_nostr_signer::sign_reply_with_pow(
                &key,
                reply.created_at,
                &reply.content,
                &target,
                reply.pow_bits,
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Deletion(del) => hkask_nostr_signer::sign_deletion(
            &key,
            del.created_at,
            &del.target_event_ids,
            del.target_kind,
            &del.reason,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Repost(repost) => hkask_nostr_signer::sign_repost(
            &key,
            repost.created_at,
            &repost.target_event_id_hex,
            &repost.target_pubkey_hex,
            repost.target_kind,
            repost.relay_hint.as_deref(),
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Follows(follows) => hkask_nostr_signer::sign_follows(
            &key,
            follows.created_at,
            &follows.followed_pubkeys_hex,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Article(article) => {
            let draft = hkask_nostr_signer::ArticleDraft {
                slug: article.slug.clone(),
                title: article.title.clone(),
                summary: article.summary.clone(),
                published_at: article.published_at,
                hashtags: article.hashtags.clone(),
            };
            hkask_nostr_signer::sign_article(&key, article.created_at, &article.content, &draft)
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Profile(profile) => {
            let meta = hkask_nostr_signer::ProfileMetadata {
                name: profile.name.clone(),
                display_name: profile.display_name.clone(),
                about: profile.about.clone(),
                picture: profile.picture.clone(),
                banner: profile.banner.clone(),
                website: profile.website.clone(),
                nip05: profile.nip05.clone(),
                lud16: profile.lud16.clone(),
                lud06: profile.lud06.clone(),
            };
            hkask_nostr_signer::sign_profile(&key, profile.created_at, &meta)
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Highlight(hl) => {
            let draft = hkask_nostr_signer::HighlightDraft {
                source_event_id_hex: hl.source_event_id_hex.clone(),
                source_address: hl.source_address.clone(),
                source_author_hex: hl.source_author_hex.clone(),
                source_url: hl.source_url.clone(),
                comment: hl.comment.clone(),
            };
            hkask_nostr_signer::sign_highlight(&key, hl.created_at, &hl.quoted_text, &draft)
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
        }
        NostrSignOperation::Nip34Git(git) => hkask_nostr_signer::sign_nip34_git(
            &key,
            git.kind,
            git.created_at,
            git.tags.clone(),
            &git.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Nip100Kanban(kanban) => hkask_nostr_signer::sign_nip100_kanban(
            &key,
            kanban.kind,
            kanban.created_at,
            kanban.tags.clone(),
            &kanban.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::Won(won) => hkask_nostr_signer::sign_won_event(
            &key,
            won.kind,
            won.created_at,
            won.tags.clone(),
            &won.content,
        )
        .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        NostrSignOperation::List(list) => match list.kind {
            hkask_nostr_signer::RELAY_LIST_KIND => {
                hkask_nostr_signer::sign_relay_list(&key, list.created_at, &list.relay_urls)
                    .map_err(|error| {
                        refusal("InvalidArgument", format!("signing failed: {error}"))
                    })?
            }
            hkask_nostr_signer::DM_RELAYS_KIND => {
                hkask_nostr_signer::sign_dm_relays(&key, list.created_at, &list.relay_urls)
                    .map_err(|error| {
                        refusal("InvalidArgument", format!("signing failed: {error}"))
                    })?
            }
            hkask_nostr_signer::NUTZAP_INFO_KIND => {
                let p2pk = list.p2pk_pubkey_hex.as_deref().unwrap_or("");
                hkask_nostr_signer::sign_nutzap_info(
                    &key,
                    list.created_at,
                    &list.relay_urls,
                    &list.mint_urls,
                    p2pk,
                )
                .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?
            }
            _ => hkask_nostr_signer::sign_list_with_preserved(
                key,
                list.created_at,
                list.kind,
                &list.event_ids_hex,
                &list.pubkeys_hex,
                &list.preserved_tags,
                list.preserved_content.as_deref().unwrap_or(""),
            )
            .map_err(|error| refusal("InvalidArgument", format!("signing failed: {error}")))?,
        },
    };
    Ok(event)
}

/// Handle one admitted request on the GPUI side. Reads the setting, asks
/// the operator if the setting says so, then signs.
pub(crate) async fn handle(request: NostrSignRequest, cx: &mut AsyncApp) {
    if request.reply.is_closed() {
        return;
    }
    let NostrSignRequest {
        operation,
        grant,
        reply,
    } = request;

    let is_zap_op = matches!(
        operation,
        NostrSignOperation::ZapRequest(_) | NostrSignOperation::Nutzap(_)
    );
    let required_grant = if is_zap_op {
        crate::delegation_grants::NOSTR_ZAP_SIGN
    } else {
        crate::delegation_grants::NOSTR_SIGN
    };

    // Re-check the grant at the admission boundary, as the worktree path does.
    if !crate::delegation_grants::grant_holds(Some(&grant), required_grant) {
        let _ = reply.send(Err(refusal(
            "Auth",
            "the sign grant was revoked before execution",
        )));
        return;
    }

    let (autopublish, configured_npub, configured_public_relays) = cx.update(|cx| {
        let nostr = &KaskSettings::get_global(cx).nostr;
        let mut pub_relays = nostr.git.public_relays.clone();
        pub_relays.extend(nostr.seed_relays.iter().cloned());
        (nostr.autopublish, nostr.npub.clone(), pub_relays)
    });

    // Re-check NIP-34 Private-vs-Public leak gate against live editor settings
    // (including `kask.nostr.git.public_relays` and `kask.nostr.seed_relays`)
    // before prompting or touching the keychain.
    if let NostrSignOperation::Nip34Git(git) = &operation
        && let Err(err) = validate_nip34_git_payload(git, &configured_public_relays)
    {
        let _ = reply.send(Err(err));
        return;
    }

    // D109-2: the client-declared relay list is not the authority for the
    // imeta gate. Re-check against the live configured public relays
    // (git public relays + seed relays) so a client that declares loopback
    // targets while broadcasting publicly cannot bypass the media gate.
    if let NostrSignOperation::Note { imeta, .. } = &operation {
        let configured_public = configured_public_relays
            .iter()
            .any(|relay| !is_loopback_relay_url(relay));
        if configured_public && let Err(err) = validate_public_imeta(imeta) {
            let _ = reply.send(Err(err));
            return;
        }
    }

    // D110, NIP-09 & NIP-02 rulings: `autopublish` NEVER applies to zaps,
    // nutzaps, deletions, or replaceable kind:3 follow list updates.
    let always_prompt_op = matches!(
        &operation,
        NostrSignOperation::Deletion(_)
            | NostrSignOperation::Follows(_)
            | NostrSignOperation::Article(_)
            | NostrSignOperation::List(_)
            | NostrSignOperation::Profile(_)
    ) || matches!(
        &operation,
        NostrSignOperation::Nip34Git(git)
            if git.kind != hkask_nostr_signer::GIT_REPO_STATE_KIND
                || git.visibility_escalation
                || git.visibility == "public"
    ) || matches!(
        &operation,
        NostrSignOperation::Nip100Kanban(kanban)
            if kanban.kind == hkask_nostr_signer::KANBAN_BOARD_KIND
    ) || matches!(&operation, NostrSignOperation::Won(_));
    if is_zap_op || always_prompt_op || !autopublish {
        let Some(window) = cx.update(|cx| {
            cx.active_window()
                .or_else(|| cx.windows().into_iter().next())
        }) else {
            let _ = reply.send(Err(refusal(
                "Unavailable",
                if is_zap_op {
                    "signing a Nostr zap/nutzap always requires an open editor window for operator approval"
                } else if always_prompt_op {
                    "this Nostr operation always requires an open editor window for operator approval"
                } else {
                    "autopublish is off and no editor window is open to approve the action"
                },
            )));
            return;
        };
        let (message, detail, buttons, decline_msg) = match &operation {
            NostrSignOperation::Note {
                content,
                relays,
                imeta,
                quote,
                ..
            } => {
                let mut detail = note_approval_detail(content, imeta);
                if let Some(q) = quote {
                    detail.push_str(&format!(
                        "\n\nQuoting event (NIP-10 q tag): {}\nQuoted author: {}",
                        q.event_id_hex, q.author_pubkey_hex
                    ));
                }
                (
                    approval_text(&configured_npub, relays),
                    detail,
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the note; nothing was signed",
                )
            }
            NostrSignOperation::BlossomUpload {
                server_urls, blobs, ..
            } => (
                upload_approval_text(&configured_npub, server_urls),
                upload_approval_detail(blobs),
                [UPLOAD_APPROVE_LABEL, UPLOAD_DECLINE_LABEL],
                "the operator did not approve the media upload; nothing was signed or uploaded",
            ),
            NostrSignOperation::ZapRequest(zap) => (
                format!(
                    "Approve signing NIP-57 Zap Request ({} sats)?",
                    zap.amount_msat / 1_000
                ),
                format!(
                    "Recipient: {}\nAmount: {} msat\nRelays: {}\nEvent: {}\nMessage: {}",
                    zap.recipient_pubkey_hex,
                    zap.amount_msat,
                    zap.relays.join(", "),
                    zap.event_id_hex.as_deref().unwrap_or("<profile zap>"),
                    zap.content
                ),
                [ZAP_APPROVE_LABEL, ZAP_DECLINE_LABEL],
                "the operator declined the zap request; nothing was signed",
            ),
            NostrSignOperation::Nutzap(nz) => (
                format!(
                    "Approve publishing NIP-61 Nutzap ({} sats, {} proof(s))?",
                    nz.amount_sats,
                    nz.proofs_json.len()
                ),
                format!(
                    "Amount: {} sats\nP2PK lock: {}\nRecipient: {}\nMint: {}\nEvent: {}\nMessage: {}",
                    nz.amount_sats,
                    nz.p2pk_pubkey_hex,
                    nz.recipient_pubkey_hex,
                    nz.mint_url,
                    nz.event_id_hex.as_deref().unwrap_or("<profile nutzap>"),
                    nz.content
                ),
                [ZAP_APPROVE_LABEL, ZAP_DECLINE_LABEL],
                "the operator declined the nutzap; nothing was signed",
            ),
            NostrSignOperation::Reaction(rx) => (
                approval_text(&configured_npub, &rx.relays),
                format!(
                    "NIP-25 Reaction: {}\nTarget event: {}\nTarget author: {}",
                    rx.content, rx.target_event_id_hex, rx.target_pubkey_hex
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the reaction; nothing was signed",
            ),
            NostrSignOperation::Reply(reply) => (
                approval_text(&configured_npub, &reply.relays),
                format!(
                    "Reply ({} to {}):\n\n{}",
                    if reply.root_kind == hkask_nostr_signer::NOTE_KIND {
                        "NIP-10 kind:1"
                    } else {
                        "NIP-22 kind:1111"
                    },
                    reply
                        .reply_to_event_id_hex
                        .as_deref()
                        .unwrap_or(&reply.root_event_id_hex),
                    reply.content
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the reply; nothing was signed",
            ),
            NostrSignOperation::Deletion(del) => (
                format!(
                    "Request deletion of {} Nostr event(s) (NIP-09 kind:5)?",
                    del.target_event_ids.len()
                ),
                format!(
                    "This cannot be undone, and relays are not guaranteed to honor deletion requests.\n\
                     Target event(s): {}\nKind: {}\nRelays: {}\nReason: {}",
                    del.target_event_ids.join(", "),
                    del.target_kind
                        .map(|k| k.to_string())
                        .unwrap_or_else(|| "<unspecified>".to_string()),
                    del.relays.join(", "),
                    if del.reason.trim().is_empty() {
                        "<none>"
                    } else {
                        del.reason.trim()
                    }
                ),
                [DELETE_APPROVE_LABEL, DELETE_DECLINE_LABEL],
                "the operator declined the deletion request; nothing was signed",
            ),
            NostrSignOperation::Repost(repost) => (
                format!(
                    "Repost Nostr event (NIP-18 kind:{})?",
                    if repost.target_kind == hkask_nostr_signer::NOTE_KIND {
                        hkask_nostr_signer::REPOST_KIND
                    } else {
                        hkask_nostr_signer::GENERIC_REPOST_KIND
                    }
                ),
                format!(
                    "Target event: {}\nTarget author: {}\nTarget kind: {}\nRelays: {}",
                    repost.target_event_id_hex,
                    repost.target_pubkey_hex,
                    repost.target_kind,
                    repost.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the repost; nothing was signed",
            ),
            NostrSignOperation::Follows(follows) => (
                format!(
                    "Publish updated Nostr follow list ({} followed author(s), NIP-02 kind:3)?",
                    follows.followed_pubkeys_hex.len()
                ),
                format!(
                    "This replaces your kind:3 contact list across relays.\n\
                     Total followed pubkeys: {}\nRelays: {}",
                    follows.followed_pubkeys_hex.len(),
                    follows.relays.join(", ")
                ),
                [APPROVE_LABEL, DECLINE_LABEL],
                "the operator did not approve the follow list update; nothing was signed",
            ),
            NostrSignOperation::Article(article) => {
                let preview: String = article.content.chars().take(400).collect();
                (
                    format!(
                        "Publish NIP-23 long-form article \"{}\" (kind:30023)?",
                        article.title
                    ),
                    format!(
                        "Slug (d tag): {}\nLength: {} chars\nRelays: {}\n\nPreview:\n{}",
                        article.slug,
                        article.content.chars().count(),
                        article.relays.join(", "),
                        preview,
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the article; nothing was signed",
                )
            }
            NostrSignOperation::Profile(profile) => {
                let mut lines = Vec::new();
                if let Some(v) = &profile.name {
                    lines.push(format!("Name: {v}"));
                }
                if let Some(v) = &profile.display_name {
                    lines.push(format!("Display name: {v}"));
                }
                if let Some(v) = &profile.about {
                    lines.push(format!("About: {v}"));
                }
                if let Some(v) = &profile.nip05 {
                    lines.push(format!("NIP-05: {v}"));
                }
                if let Some(v) = &profile.lud16 {
                    lines.push(format!("Lightning Address (lud16): {v}"));
                }
                if let Some(v) = &profile.website {
                    lines.push(format!("Website: {v}"));
                }
                if let Some(v) = &profile.picture {
                    lines.push(format!("Picture: {v}"));
                }
                lines.push(format!("Relays: {}", profile.relays.join(", ")));
                (
                    "Publish updated Nostr profile metadata (NIP-01 kind:0)?".to_string(),
                    format!(
                        "This replaces your kind:0 profile metadata across relays.\n{}",
                        lines.join("\n")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the profile update; nothing was signed",
                )
            }
            NostrSignOperation::Highlight(hl) => {
                let preview: String = hl.quoted_text.chars().take(400).collect();
                (
                    "Publish NIP-84 highlight (kind:9802)?".to_string(),
                    format!(
                        "Quoted text:\n{preview}\n\nComment: {}\nSource address: {}\nSource URL: {}\nRelays: {}",
                        hl.comment.as_deref().unwrap_or("<none>"),
                        hl.source_address.as_deref().unwrap_or("<none>"),
                        hl.source_url.as_deref().unwrap_or("<none>"),
                        hl.relays.join(", ")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the highlight; nothing was signed",
                )
            }
            NostrSignOperation::Nip34Git(git) => {
                let kind_label = match git.kind {
                    hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND => {
                        "NIP-34 Repository Announcement (kind:30617)"
                    }
                    hkask_nostr_signer::GIT_REPO_STATE_KIND => {
                        "NIP-34 Repository State (kind:30618)"
                    }
                    hkask_nostr_signer::GIT_PATCH_KIND => "NIP-34 Patch (kind:1617)",
                    hkask_nostr_signer::GIT_PULL_REQUEST_KIND => "NIP-34 Pull Request (kind:1618)",
                    hkask_nostr_signer::GIT_PULL_REQUEST_UPDATE_KIND => {
                        "NIP-34 Pull Request Update (kind:1619)"
                    }
                    hkask_nostr_signer::GIT_ISSUE_KIND => "NIP-34 Issue (kind:1621)",
                    hkask_nostr_signer::GIT_STATUS_OPEN_KIND => "NIP-34 Status: Open (kind:1630)",
                    hkask_nostr_signer::GIT_STATUS_APPLIED_KIND => {
                        "NIP-34 Status: Applied (kind:1631)"
                    }
                    hkask_nostr_signer::GIT_STATUS_CLOSED_KIND => {
                        "NIP-34 Status: Closed (kind:1632)"
                    }
                    hkask_nostr_signer::GIT_STATUS_DRAFT_KIND => "NIP-34 Status: Draft (kind:1633)",
                    hkask_nostr_signer::GIT_GRASP_LIST_KIND => {
                        "NIP-34 User Grasp List (kind:10317)"
                    }
                    _ => "NIP-34 Git Event",
                };
                let visibility_line = if git.visibility_escalation {
                    "Visibility: PRIVATE -> PUBLIC ESCALATION"
                } else if git.visibility == "public" {
                    "Visibility: PUBLIC"
                } else {
                    "Visibility: PRIVATE (local/private relays only)"
                };
                let repo_id = git
                    .tags
                    .iter()
                    .find_map(|t| {
                        (t.len() >= 2 && (t[0] == "d" || t[0] == "a")).then(|| t[1].as_str())
                    })
                    .unwrap_or("<unspecified>");
                (
                    format!("Sign {kind_label}?"),
                    format!(
                        "{visibility_line}\nRepository: {repo_id}\nRelays: {}\nTags: {} | Content bytes: {}",
                        git.relays.join(", "),
                        git.tags.len(),
                        git.content.len()
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the NIP-34 Git event; nothing was signed",
                )
            }
            NostrSignOperation::Nip100Kanban(kanban) => {
                let kind_label = if kanban.kind == hkask_nostr_signer::KANBAN_BOARD_KIND {
                    "NIP-100 Kanban Board (kind:30301)"
                } else {
                    "NIP-100 Kanban Card (kind:30302)"
                };
                let title = kanban
                    .tags
                    .iter()
                    .find_map(|t| (t.len() >= 2 && t[0] == "title").then(|| t[1].as_str()))
                    .unwrap_or("<untitled>");
                let tag_lines = kanban
                    .tags
                    .iter()
                    .map(|tag| tag.join(" "))
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    format!("Publish {kind_label} to Nostr?"),
                    format!(
                        "Title: {title}\nRelays: {}\nTags:\n{}\nContent ({} bytes):\n{}\n\nNote: Published Nostr events are public and permanent on external relays.",
                        kanban.relays.join(", "),
                        tag_lines,
                        kanban.content.len(),
                        kanban.content
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the NIP-100 kanban publish; nothing was signed",
                )
            }
            NostrSignOperation::Won(won) => {
                let kind_label = match won.kind {
                    hkask_nostr_signer::WON_CONDITION_KIND => "WoN Condition of Work (kind:39101)",
                    hkask_nostr_signer::WON_OFFER_KIND => "WoN Offer of Work (kind:39102)",
                    hkask_nostr_signer::WON_COMMIT_KIND => "WoN Commit (kind:4601)",
                    hkask_nostr_signer::WON_SUBMISSION_KIND => {
                        "WoN Submission of Work (kind:39103)"
                    }
                    hkask_nostr_signer::WON_RUBRIC_RESULT_KIND => "WoN Rubric Result (kind:4602)",
                    hkask_nostr_signer::WON_ESCALATION_KIND => "WoN Escalation (kind:4603)",
                    _ => "WoN event",
                };
                let d_tag = won
                    .tags
                    .iter()
                    .find_map(|t| (t.len() >= 2 && t[0] == "d").then(|| t[1].as_str()))
                    .unwrap_or("<unspecified>");
                (
                    format!("Sign {kind_label}?"),
                    format!(
                        "Identifier: {d_tag}\nRelays: {}\nTags: {} | Content bytes: {}\n\nNote: Published Nostr events are public and permanent on external relays.",
                        won.relays.join(", "),
                        won.tags.len(),
                        won.content.len()
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the WoN event; nothing was signed",
                )
            }
            NostrSignOperation::List(list) => match list.kind {
                hkask_nostr_signer::RELAY_LIST_KIND => (
                    format!(
                        "Publish NIP-65 relay list ({} relay(s), kind:10002)?",
                        list.relay_urls.len()
                    ),
                    format!(
                        "NIP-65 relays:\n{}\n\nPublishing to relays: {}",
                        list.relay_urls.join("\n"),
                        list.relays.join(", ")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the NIP-65 relay list; nothing was signed",
                ),
                hkask_nostr_signer::DM_RELAYS_KIND => (
                    format!(
                        "Publish NIP-17 DM inbox relay list ({} relay(s), kind:10050)?",
                        list.relay_urls.len()
                    ),
                    format!(
                        "DM inbox relays:\n{}\n\nPublishing to relays: {}",
                        list.relay_urls.join("\n"),
                        list.relays.join(", ")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the DM relay list; nothing was signed",
                ),
                hkask_nostr_signer::NUTZAP_INFO_KIND => (
                    format!(
                        "Publish NIP-61 nutzap info ({} mint(s), {} relay(s), kind:10019)?",
                        list.mint_urls.len(),
                        list.relay_urls.len()
                    ),
                    format!(
                        "Mints: {}\nNutzap relays: {}\nP2PK pubkey: {}\nPublishing to relays: {}",
                        list.mint_urls.join(", "),
                        list.relay_urls.join(", "),
                        list.p2pk_pubkey_hex.as_deref().unwrap_or(""),
                        list.relays.join(", ")
                    ),
                    [APPROVE_LABEL, DECLINE_LABEL],
                    "the operator did not approve the nutzap info update; nothing was signed",
                ),
                _ => {
                    let label = if list.kind == hkask_nostr_signer::BOOKMARK_LIST_KIND {
                        "bookmark list (NIP-51 kind:10003)"
                    } else {
                        "mute list (NIP-51 kind:10000)"
                    };
                    (
                        format!(
                            "Publish updated Nostr {label} ({} event(s), {} pubkey(s))?",
                            list.event_ids_hex.len(),
                            list.pubkeys_hex.len()
                        ),
                        format!(
                            "This replaces your {label} across relays.\nRelays: {}",
                            list.relays.join(", ")
                        ),
                        [APPROVE_LABEL, DECLINE_LABEL],
                        "the operator did not approve the list update; nothing was signed",
                    )
                }
            },
        };
        let answer = cx.update_window(window, |_, window, cx| {
            window.prompt(PromptLevel::Warning, &message, Some(&detail), &buttons, cx)
        });
        let approved = match answer {
            Ok(receiver) => answer_approves(receiver.await),
            Err(_) => false,
        };
        if !approved {
            let _ = reply.send(Err(refusal("Cancelled", decline_msg)));
            return;
        }
    }

    let outcome = sign_operation_after_approval(operation, &configured_npub, cx).await;
    if reply.send(outcome).is_err() {
        tracing::debug!(
            target: "reg.inference",
            "Nostr sign caller disconnected after approval; the signed event was dropped"
        );
    }
}

/// Rebase a Blossom upload token's validity window onto `now_secs` at
/// post-approval signing time so human review latency on the native confirmation
/// dialog never consumes or expires the token's TTL before the upload starts.
fn rebase_blossom_window(mut operation: NostrSignOperation, now_secs: u64) -> NostrSignOperation {
    if let NostrSignOperation::BlossomUpload {
        created_at,
        expiration,
        ..
    } = &mut operation
    {
        let requested_ttl = expiration.saturating_sub(*created_at).max(300);
        let fresh_created_at = now_secs.saturating_sub(5);
        if fresh_created_at > *created_at {
            *created_at = fresh_created_at;
        }
        let min_expiration = created_at.saturating_add(requested_ttl);
        if *expiration < min_expiration {
            *expiration = min_expiration;
        }
    }
    operation
}

/// Read the two slots and sign `operation` on the background executor.
pub(crate) async fn sign_operation_after_approval(
    operation: NostrSignOperation,
    configured_npub: &str,
    cx: &mut AsyncApp,
) -> Result<serde_json::Value, InferenceErrorPayload> {
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let operation = rebase_blossom_window(operation, now_secs);
    let provider: Arc<dyn CredentialsProvider> =
        cx.update(|cx| zed_credentials_provider::global(cx));
    let read = |url: &'static str| {
        let provider = provider.clone();
        let cx = cx.clone();
        async move {
            match provider.read_credentials(url, &cx).await {
                Ok(Some((_, bytes))) if !bytes.is_empty() => {
                    Ok(Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned()))
                }
                Ok(_) => Err(refusal(
                    "NotConfigured",
                    "no Nostr key is saved; enter it on Settings > Kask > Nostr",
                )),
                Err(error) => Err(refusal(
                    "Unavailable",
                    format!("the keychain could not be read: {error}"),
                )),
            }
        }
    };
    let use_remote_bunker = cx.update(|cx| {
        cx.has_global::<settings::SettingsStore>()
            && KaskSettings::get_global(cx).nostr.use_remote_bunker
    });
    if use_remote_bunker {
        let bunker_uri = match provider
            .read_credentials(crate::NOSTR_BUNKER_URI_CREDENTIAL_URL, cx)
            .await
        {
            Ok(Some((_, bytes))) if !bytes.is_empty() => {
                Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned())
            }
            Ok(_) => {
                return Err(refusal(
                    "NotConfigured",
                    "use_remote_bunker is enabled, but no NIP-46 bunker URI is saved in keychain slot kask://credentials/nostr_bunker_uri",
                ));
            }
            Err(error) => {
                return Err(refusal(
                    "Unavailable",
                    format!("the keychain could not be read: {error}"),
                ));
            }
        };
        let pubkey_bytes = hkask_nostr_core::decode_npub(configured_npub.trim()).map_err(|_| {
            refusal(
                "InvalidArgument",
                "kask.nostr.npub must be a valid npub when use_remote_bunker is enabled",
            )
        })?;
        let pubkey_hex: String = pubkey_bytes.iter().map(|b| format!("{b:02x}")).collect();
        // Reuse hkask_nostr_signer's full validation & tag construction with a
        // throwaway ephemeral key, then send the exact validated unsigned payload
        // to the NIP-46 bunker and verify the returned signature & fields.
        let ephemeral = nostr_sdk::prelude::Keys::generate();
        let ephemeral_nsec = Zeroizing::new(
            nostr_sdk::prelude::ToBech32::to_bech32(ephemeral.secret_key()).map_err(|error| {
                refusal("Generation", format!("ephemeral nsec failed: {error}"))
            })?,
        );
        let ephemeral_key = hkask_nostr_signer::SecretKey::from_nsec(&ephemeral_nsec)
            .map_err(|error| refusal("Generation", format!("ephemeral key failed: {error}")))?;
        let template = sign_operation_with_key(&ephemeral_key, &operation)?;
        drop(ephemeral_key);
        let mut tags = template.tags().to_vec();
        let pow_bits = match &operation {
            NostrSignOperation::Note { pow_bits, .. } => *pow_bits,
            NostrSignOperation::Reply(reply) => reply.pow_bits,
            _ => None,
        };
        if let Some(bits) = pow_bits {
            tags.retain(|t| t.first().map(String::as_str) != Some("nonce"));
            let nonce_tag = hkask_nostr_core::mine_nip13_nonce(
                &pubkey_bytes,
                template.created_at(),
                template.kind(),
                &tags,
                template.content(),
                bits,
            )
            .ok_or_else(|| refusal("InvalidArgument", "failed to mine NIP-13 nonce"))?;
            tags.push(nonce_tag);
        }
        let approved = crate::nostr_bunker::UnsignedApprovedEvent {
            pubkey_hex,
            created_at: template.created_at(),
            kind: template.kind(),
            tags,
            content: template.content().to_string(),
        };
        let signed = gpui_tokio::Tokio::spawn(cx, async move {
            crate::nostr_bunker::sign_event_via_bunker(&bunker_uri, &approved).await
        })
        .await
        .map_err(|error| refusal("Unavailable", format!("bunker task failed: {error}")))?
        .map_err(|error| refusal("Unavailable", error))?;
        return serde_json::from_str(&signed.to_json()).map_err(|error| {
            refusal(
                "Json",
                format!("the bunker-signed event did not serialize: {error}"),
            )
        });
    }
    let ncryptsec = read(crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL).await?;
    let password = read(crate::NOSTR_PASSWORD_CREDENTIAL_URL).await?;
    let configured_npub = configured_npub.to_string();
    cx.background_executor()
        .spawn(async move {
            sign_operation_with_slots(&ncryptsec, &password, &configured_npub, &operation)
        })
        .await
}

fn read_local_relay_url() -> Option<String> {
    let path = hkask_types::agent_paths::resolve_under_data_dir(
        &hkask_ipc_wire::nostr_wire::local_relay_announcement_path(),
    );
    let raw = std::fs::read_to_string(path).ok()?;
    let doc: serde_json::Value = serde_json::from_str(&raw).ok()?;
    doc.get("address")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Sign and publish a NIP-34 `kind: 30618` repository ref-state event after a
/// successful Git push when `kask.nostr.git.announce_state_on_push` is enabled.
///
/// Reuses `nostr_signing::handle` so every leak gate, visibility rule, and
/// mandatory native confirmation prompt applies identically to MCP tool calls.
pub fn announce_git_state_on_push(
    repo_id: String,
    head_branch: String,
    refs: Vec<(String, String)>,
    cx: &mut gpui::App,
) {
    let nostr = KaskSettings::get_global(cx).nostr.clone();
    if !nostr.git.announce_state_on_push {
        return;
    }
    let visibility = match nostr.git.default_visibility {
        crate::settings::NostrGitVisibility::Private => {
            hkask_git_nostr::ConnectionVisibility::Private
        }
        crate::settings::NostrGitVisibility::Public => {
            hkask_git_nostr::ConnectionVisibility::Public
        }
    };
    let visibility_str = match visibility {
        hkask_git_nostr::ConnectionVisibility::Private => "private".to_string(),
        hkask_git_nostr::ConnectionVisibility::Public => "public".to_string(),
    };
    let public_relays = if !nostr.git.public_relays.is_empty() {
        nostr.git.public_relays.clone()
    } else {
        nostr.seed_relays.clone()
    };
    let cfg = hkask_git_nostr::GitNostrConfig {
        local_relay_url: read_local_relay_url(),
        public_relays,
        private_relays: nostr.git.private_relays,
    };
    let unsigned = match hkask_git_nostr::build_repo_state(
        hkask_git_nostr::RepoStateInput {
            repo_id: repo_id.clone(),
            visibility,
            refs,
            head_branch: Some(head_branch),
            relays_override: Vec::new(),
        },
        &cfg,
    ) {
        Ok(ev) => ev,
        Err(err) => {
            tracing::warn!(%err, repo_id, "skipping NIP-34 kind:30618 announce on push");
            return;
        }
    };
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let target_relays = unsigned.target_relays.clone();
    let wire = NostrGitNip34Wire {
        kind: unsigned.kind,
        created_at: now_secs,
        content: unsigned.content,
        tags: unsigned.tags,
        visibility: visibility_str,
        relays: target_relays.clone(),
        visibility_escalation: false,
    };

    cx.spawn(async move |cx| {
        let server_id = format!("editor-git-push-{}", uuid::Uuid::new_v4());
        let Some(grant) = crate::delegation_grants::grant_for_server(
            &server_id,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        ) else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        handle(
            NostrSignRequest {
                operation: NostrSignOperation::Nip34Git(wire),
                grant,
                reply: tx,
            },
            cx,
        )
        .await;
        crate::delegation_grants::revoke_delegation_grant(&server_id);

        let signed_json = match rx.await {
            Ok(Ok(val)) => val,
            Ok(Err(err)) => {
                tracing::info!(
                    code = %err.code,
                    message = %err.message,
                    repo_id,
                    "NIP-34 kind:30618 push announce not signed"
                );
                return;
            }
            Err(_) => return,
        };

        let event: nostr_sdk::prelude::Event = match serde_json::from_value(signed_json) {
            Ok(ev) => ev,
            Err(err) => {
                tracing::warn!(%err, repo_id, "signed NIP-34 kind:30618 failed to decode");
                return;
            }
        };

        cx.background_executor()
            .spawn(async move {
                let client = nostr_sdk::prelude::Client::default();
                let mut added = 0usize;
                for relay in &target_relays {
                    if client.add_relay(relay.as_str()).await.is_ok() {
                        added += 1;
                    }
                }
                if added == 0 {
                    tracing::warn!(repo_id, "no usable relays to publish NIP-34 kind:30618");
                    return;
                }
                client.connect().await;
                match client.send_event(&event).await {
                    Ok(out) => {
                        tracing::info!(
                            repo_id,
                            event_id = %event.id,
                            succeeded = out.success.len(),
                            failed = out.failed.len(),
                            "published NIP-34 kind:30618 ref-state on push"
                        );
                    }
                    Err(err) => {
                        tracing::warn!(%err, repo_id, "failed to publish NIP-34 kind:30618 on push");
                    }
                }
                client.disconnect().await;
            })
            .await;
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key made at run time from the published NIP-19 example
    /// nsec (specification test data, not anyone's key), encrypted under a
    /// test password at NIP-49's cost.
    const EXAMPLE_NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
    const EXAMPLE_NPUB: &str = "npub10elfcs4fr0l0r8af98jlmgdh9c8tcxjvz9qkw038js35mp4dma8qzvjptg";

    fn encrypted_example(password: &str) -> String {
        hkask_nostr_signer::encrypt_nsec(EXAMPLE_NSEC, password).expect("encrypts")
    }

    /// expect: nothing is enqueued without the sign grant, with no text, or
    /// with text over the wire bound; a worktree grant does not sign.
    #[test]
    fn admission_refuses_without_the_sign_grant_or_a_note() {
        let server = format!("sign-test-{}", uuid::Uuid::new_v4());
        assert_eq!(admit(None, Some("hi"), Some(1)).unwrap_err().code, "Auth");
        let worktree = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::WORKTREE_SPAWN.to_string()],
        )
        .expect("grant");
        assert_eq!(
            admit(Some(&worktree), Some("hi"), Some(1))
                .unwrap_err()
                .code,
            "Auth"
        );
        let signing = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("grant");
        assert_eq!(
            admit(Some(&signing), Some("  "), Some(1)).unwrap_err().code,
            "InvalidArgument"
        );
        let long = "x".repeat(MAX_CONTENT_CHARS + 1);
        assert_eq!(
            admit(Some(&signing), Some(&long), Some(1))
                .unwrap_err()
                .code,
            "InvalidArgument"
        );
        assert_eq!(
            admit(Some(&signing), Some("hi"), None).unwrap_err().code,
            "InvalidArgument"
        );
        assert_eq!(
            admit(Some(&signing), Some("hi"), Some(1)).expect("admitted"),
            ("hi".to_string(), 1)
        );
        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    /// expect: only the first button approves; a closed prompt does not.
    #[test]
    fn only_the_publish_button_approves() {
        assert!(answer_approves::<()>(Ok(0)));
        assert!(!answer_approves::<()>(Ok(1)));
        let (tx, rx) = futures::channel::oneshot::channel::<usize>();
        drop(tx);
        assert!(!answer_approves(futures::executor::block_on(rx)));
        let text = approval_text(EXAMPLE_NPUB, &["wss://a".into(), "wss://b".into()]);
        assert!(text.contains(EXAMPLE_NPUB));
        assert!(text.contains("wss://a, wss://b"));
        assert!(approval_text("", &[]).contains("no relay"));
    }

    /// expect: with the right password and a matching or empty identity, the
    /// saved slots yield a verified kind 1 event under the key's npub; the
    /// wrong password, a different identity, or a tagged kind are refused and
    /// no refusal carries key material.
    #[test]
    fn the_slots_sign_a_kind_1_note_under_the_saved_identity_or_refuse() {
        let ncryptsec = encrypted_example("correct horse");
        for configured in ["", EXAMPLE_NPUB] {
            let event = sign_with_slots(
                &ncryptsec,
                "correct horse",
                configured,
                "hello",
                1_700_000_000,
            )
            .expect("signs");
            assert_eq!(event["kind"], 1);
            assert_eq!(event["content"], "hello");
            assert_eq!(event["created_at"], 1_700_000_000u64);
            assert_eq!(event["tags"], serde_json::json!([]));
            let parsed = hkask_nostr_core::Event::from_json(&event.to_string())
                .expect("the returned event verifies");
            assert_eq!(hkask_nostr_core::encode_npub(parsed.pubkey()), EXAMPLE_NPUB);
        }
        let wrong = sign_with_slots(&ncryptsec, "wrong", "", "hello", 1).unwrap_err();
        assert_eq!(wrong.code, "Auth");
        let other = sign_with_slots(&ncryptsec, "correct horse", "npub1someoneelse", "hello", 1)
            .unwrap_err();
        assert_eq!(other.code, "Auth");
        for message in [wrong.message, other.message] {
            assert!(!message.contains("nsec1"));
            assert!(!message.contains("ncryptsec1"));
            assert!(!message.contains("correct horse"));
        }
    }

    /// expect: `admit_blossom_upload` and `sign_operation_with_slots` enforce
    /// the grant, expiration, server-domain and SHA-256 bounds, and produce
    /// verified `kind: 24242` Blossom auth tokens and `kind: 1` `imeta` notes.
    #[test]
    fn blossom_upload_and_imeta_note_sign_and_verify() {
        let server = format!("sign-blossom-test-{}", uuid::Uuid::new_v4());
        let signing = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("grant");
        let sha = "b1674191a88ec5cdd733e4240a81803105dc412d6c6708d53ab94fc248f4f553".to_string();
        let blob = BlossomBlobSummary {
            path: "/tmp/Knife_Fight.mp4".to_string(),
            mime_type: "video/mp4".to_string(),
            sha256: sha.clone(),
            size: 29_028_878,
        };
        assert_eq!(
            admit_blossom_upload(
                None,
                Some(100),
                Some(400),
                vec!["blossom.example.com".into()],
                vec!["https://blossom.example.com".into()],
                vec![blob.clone()],
            )
            .unwrap_err()
            .code,
            "Auth"
        );
        let upload_op = admit_blossom_upload(
            Some(&signing),
            Some(1_700_000_000),
            Some(1_700_000_300),
            vec!["blossom.example.com".into()],
            vec!["https://blossom.example.com".into()],
            vec![blob],
        )
        .expect("valid Blossom upload admitted");

        let ncryptsec = encrypted_example("correct horse");
        let auth_event =
            sign_operation_with_slots(&ncryptsec, "correct horse", EXAMPLE_NPUB, &upload_op)
                .expect("signs Blossom auth");
        assert_eq!(auth_event["kind"], 24_242);
        let parsed_auth = hkask_nostr_core::Event::from_json(&auth_event.to_string())
            .expect("Blossom auth verifies");
        assert_eq!(parsed_auth.kind(), 24_242);

        let imeta_op = admit_note(
            Some(&signing),
            Some("watch https://blossom.example.com/clip.mp4"),
            Some(1_700_000_001),
            vec!["wss://relay.example.com".into()],
            vec![NostrMediaAttachment {
                url: "https://blossom.example.com/clip.mp4".to_string(),
                mime_type: "video/mp4".to_string(),
                sha256: sha,
                size: 29_028_878,
                dimensions: Some((1920, 1080)),
                fallback_urls: Vec::new(),
            }],
            None,
            None,
        )
        .expect("imeta note admitted");
        let note_event =
            sign_operation_with_slots(&ncryptsec, "correct horse", EXAMPLE_NPUB, &imeta_op)
                .expect("signs imeta note");
        let parsed_note = hkask_nostr_core::Event::from_json(&note_event.to_string())
            .expect("imeta note verifies");
        assert_eq!(parsed_note.kind(), 1);
        assert_eq!(parsed_note.tags().len(), 1);
        assert_eq!(parsed_note.tags()[0][0], "imeta");

        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    /// expect: the post-approval path reads exactly the two named slots
    /// through the credentials provider and returns a verified event; with
    /// no key saved it refuses `NotConfigured` and reads nothing else. Runs
    /// against the fake provider, never the keyring.
    #[gpui::test]
    async fn after_approval_the_two_slots_are_read_and_the_note_is_signed(
        cx: &mut gpui::TestAppContext,
    ) {
        let fake = cx.update(zed_credentials_provider::set_fake_credentials_provider);
        let mut async_cx = cx.to_async();

        let missing = sign_operation_after_approval(
            NostrSignOperation::Note {
                content: "hello".to_string(),
                created_at: 1,
                relays: Vec::new(),
                imeta: Vec::new(),
                quote: None,
                pow_bits: None,
            },
            "",
            &mut async_cx,
        )
        .await
        .unwrap_err();
        assert_eq!(missing.code, "NotConfigured");
        assert_eq!(
            fake.take_reads(),
            vec![crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string()]
        );

        {
            let mut state = fake.state.lock();
            state.keys.insert(
                crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string(),
                encrypted_example("correct horse").into_bytes(),
            );
            state.keys.insert(
                crate::NOSTR_PASSWORD_CREDENTIAL_URL.to_string(),
                b"correct horse".to_vec(),
            );
        }
        let event = sign_operation_after_approval(
            NostrSignOperation::Note {
                content: "hello".to_string(),
                created_at: 1_700_000_000,
                relays: Vec::new(),
                imeta: Vec::new(),
                quote: None,
                pow_bits: None,
            },
            EXAMPLE_NPUB,
            &mut async_cx,
        )
        .await
        .expect("signs");
        let parsed = hkask_nostr_core::Event::from_json(&event.to_string()).expect("verifies");
        assert_eq!(parsed.kind(), 1);
        assert_eq!(parsed.content(), "hello");
        assert_eq!(hkask_nostr_core::encode_npub(parsed.pubkey()), EXAMPLE_NPUB);
        let mut reads = fake.take_reads();
        reads.sort();
        assert_eq!(
            reads,
            vec![
                crate::NOSTR_NCRYPTSEC_CREDENTIAL_URL.to_string(),
                crate::NOSTR_PASSWORD_CREDENTIAL_URL.to_string(),
            ]
        );
    }

    #[test]
    fn blossom_window_rebases_onto_approval_time_so_prompt_wait_never_expires_token() {
        let op = NostrSignOperation::BlossomUpload {
            created_at: 1_700_000_000,
            expiration: 1_700_000_300,
            server_domains: vec!["blossom.primal.net".to_string()],
            server_urls: vec!["https://blossom.primal.net".to_string()],
            blobs: vec![hkask_ipc_wire::nostr_wire::BlossomBlobSummary {
                path: "/tmp/clip.mp4".to_string(),
                mime_type: "video/mp4".to_string(),
                sha256: "a".repeat(64),
                size: 1024,
            }],
        };
        let rebased = rebase_blossom_window(op, 1_700_001_000);
        match rebased {
            NostrSignOperation::BlossomUpload {
                created_at,
                expiration,
                ..
            } => {
                assert_eq!(created_at, 1_700_000_995);
                assert_eq!(expiration, 1_700_001_295);
            }
            NostrSignOperation::Note { .. }
            | NostrSignOperation::ZapRequest(_)
            | NostrSignOperation::Nutzap(_)
            | NostrSignOperation::Reaction(_)
            | NostrSignOperation::Reply(_)
            | NostrSignOperation::Deletion(_)
            | NostrSignOperation::Repost(_)
            | NostrSignOperation::Follows(_)
            | NostrSignOperation::Article(_)
            | NostrSignOperation::List(_)
            | NostrSignOperation::Profile(_)
            | NostrSignOperation::Highlight(_)
            | NostrSignOperation::Nip34Git(_)
            | NostrSignOperation::Nip100Kanban(_)
            | NostrSignOperation::Won(_) => panic!("expected BlossomUpload"),
        }
    }

    #[test]
    fn admit_nip34_git_enforces_private_and_public_leak_gates() {
        let server = format!("nip34-gate-test-{}", uuid::Uuid::new_v4());
        let grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("mints grant");
        let public_relays = vec!["wss://relay.ngit.dev".to_string()];

        // Private connection targeting a configured public relay MUST be refused.
        let private_leak = NostrGitNip34Wire {
            kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
            created_at: 1_700_000_000,
            content: String::new(),
            tags: vec![
                vec!["d".to_string(), "local-repo".to_string()],
                vec![
                    "clone".to_string(),
                    "http://127.0.0.1:8080/repo.git".to_string(),
                ],
            ],
            visibility: "private".to_string(),
            relays: vec!["wss://relay.ngit.dev".to_string()],
            visibility_escalation: false,
        };
        assert_eq!(
            admit_nip34_git(Some(&grant), Some(&private_leak), &public_relays)
                .unwrap_err()
                .code,
            "PermissionDenied"
        );

        // Canonical-spelling variant of the same public relay (trailing root
        // dot + explicit default port) must not evade the private leak gate.
        let canonical_spelling_leak = NostrGitNip34Wire {
            relays: vec!["wss://relay.ngit.dev.:443".to_string()],
            ..private_leak.clone()
        };
        assert_eq!(
            admit_nip34_git(Some(&grant), Some(&canonical_spelling_leak), &public_relays)
                .unwrap_err()
                .code,
            "PermissionDenied"
        );

        // Public connection carrying a loopback clone URL MUST be refused.
        let public_loopback = NostrGitNip34Wire {
            kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
            created_at: 1_700_000_000,
            content: String::new(),
            tags: vec![
                vec!["d".to_string(), "pub-repo".to_string()],
                vec![
                    "clone".to_string(),
                    "http://127.0.0.1:8080/repo.git".to_string(),
                ],
            ],
            visibility: "public".to_string(),
            relays: vec!["wss://relay.ngit.dev".to_string()],
            visibility_escalation: false,
        };
        assert_eq!(
            admit_nip34_git(Some(&grant), Some(&public_loopback), &public_relays)
                .unwrap_err()
                .code,
            "PermissionDenied"
        );

        // Valid Private connection targeting local loopback relay is admitted.
        let private_ok = NostrGitNip34Wire {
            relays: vec!["ws://127.0.0.1:7447".to_string()],
            ..private_leak
        };
        assert!(admit_nip34_git(Some(&grant), Some(&private_ok), &public_relays).is_ok());
    }

    #[test]
    fn admit_note_refuses_loopback_imeta_url_when_publishing_to_public_relays() {
        let server = format!("sign-gate-test-{}", uuid::Uuid::new_v4());
        let signing = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("mints grant");
        let local_att = NostrMediaAttachment {
            url: "http://127.0.0.1:41234/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.mp4"
                .to_string(),
            mime_type: "video/mp4".to_string(),
            sha256: "a".repeat(64),
            size: 1024,
            dimensions: None,
            fallback_urls: Vec::new(),
        };

        let public_err = admit_note(
            Some(&signing),
            Some("clip"),
            Some(1_700_000_000),
            vec!["wss://relay.damus.io".to_string()],
            vec![local_att.clone()],
            None,
            None,
        )
        .expect_err("loopback imeta URL must be refused when publishing to public relays");
        assert_eq!(public_err.code, "InvalidArgument");

        // Local-only staging (only loopback relay) allows loopback imeta URL.
        assert!(
            admit_note(
                Some(&signing),
                Some("clip"),
                Some(1_700_000_000),
                vec!["ws://127.0.0.1:7447".to_string()],
                vec![local_att],
                None,
                None,
            )
            .is_ok()
        );
    }

    #[test]
    fn zap_and_nutzap_require_zap_grant_and_sign_and_verify() {
        let server = format!("test-zap-sign-{}", uuid::Uuid::new_v4());
        let note_grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("note grant");
        let zap_wire = NostrZapRequestWire {
            created_at: 1_700_000_000,
            recipient_pubkey_hex: "aa".repeat(32),
            amount_msat: 21_000,
            relays: vec!["wss://relay.example.com".to_string()],
            lnurl: None,
            event_id_hex: None,
            content: "great post".to_string(),
        };
        let p2pk = "0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
        let p2pk_secret = format!(r#"["P2PK",{{"nonce":"001122","data":"{p2pk}","tags":[]}}]"#);
        let proof = serde_json::json!({
            "amount": 100,
            "id": "00ad",
            "secret": p2pk_secret,
            "C": "02...",
        })
        .to_string();
        let nutzap_wire = NostrNutzapWire {
            created_at: 1_700_000_000,
            recipient_pubkey_hex: "bb".repeat(32),
            mint_url: "https://mint.example.com".to_string(),
            p2pk_pubkey_hex: p2pk.to_string(),
            amount_sats: 100,
            proofs_json: vec![proof],
            event_id_hex: None,
            content: "nutzap".to_string(),
        };

        assert_eq!(
            admit_zap_request(Some(&note_grant), Some(&zap_wire))
                .unwrap_err()
                .code,
            "Auth"
        );
        assert_eq!(
            admit_nutzap(Some(&note_grant), Some(&nutzap_wire))
                .unwrap_err()
                .code,
            "Auth"
        );

        let zap_grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_ZAP_SIGN.to_string()],
        )
        .expect("zap grant");
        let zap_op = admit_zap_request(Some(&zap_grant), Some(&zap_wire)).expect("admit zap");
        let nutzap_op = admit_nutzap(Some(&zap_grant), Some(&nutzap_wire)).expect("admit nutzap");

        let mut wrong_amount = nutzap_wire.clone();
        wrong_amount.amount_sats += 1;
        let error = admit_nutzap(Some(&zap_grant), Some(&wrong_amount))
            .expect_err("child-asserted amount must match the proofs");
        assert_eq!(error.code, "InvalidArgument");
        assert!(error.message.contains("amount mismatch"), "{error:?}");

        let mut wrong_target = nutzap_wire;
        wrong_target.p2pk_pubkey_hex =
            std::iter::repeat_with(|| cashu::nuts::SecretKey::generate().public_key().to_hex())
                .find(|key| key.starts_with("02"))
                .expect("an even-Y test public key");
        let error = admit_nutzap(Some(&zap_grant), Some(&wrong_target))
            .expect_err("proofs must be locked to the displayed target");
        assert_eq!(error.code, "InvalidArgument");
        assert!(
            error.message.contains("does not match"),
            "unexpected error: {error:?}"
        );

        let enc = encrypted_example("correct horse");
        let signed_zap = sign_operation_with_slots(&enc, "correct horse", EXAMPLE_NPUB, &zap_op)
            .expect("sign kind 9734");
        let parsed_zap = hkask_nostr_core::Event::from_json(&signed_zap.to_string())
            .expect("kind 9734 verifies");
        assert_eq!(parsed_zap.kind(), hkask_nostr_core::ZAP_REQUEST_KIND);

        let signed_nz = sign_operation_with_slots(&enc, "correct horse", EXAMPLE_NPUB, &nutzap_op)
            .expect("sign kind 9321");
        let parsed_nz_ev =
            hkask_nostr_core::Event::from_json(&signed_nz.to_string()).expect("kind 9321 verifies");
        let parsed_nz = hkask_nostr_core::parse_nutzap(&parsed_nz_ev).expect("parse nutzap");
        assert_eq!(parsed_nz.mint_url, "https://mint.example.com");
        assert_eq!(parsed_nz.proofs_json.len(), 1);

        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    #[test]
    fn admit_nip100_kanban_enforces_grant_kind_and_algedonic_gate() {
        let server = format!("nip100-gate-test-{}", uuid::Uuid::new_v4());
        let grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("nostr sign grant");

        let board_wire = NostrKanbanNip100Wire {
            kind: hkask_nostr_signer::KANBAN_BOARD_KIND,
            created_at: 1_700_000_000,
            content: String::new(),
            tags: vec![
                vec!["d".into(), "board-1".into()],
                vec!["title".into(), "Public Roadmap".into()],
            ],
            relays: vec!["wss://nos.lol".into()],
        };

        // Missing grant refused.
        assert_eq!(
            admit_nip100_kanban(None, Some(&board_wire))
                .unwrap_err()
                .code,
            "Auth"
        );

        // Algedonic review refused with PermissionDenied.
        let alg_wire = NostrKanbanNip100Wire {
            tags: vec![
                vec!["d".into(), "alg".into()],
                vec!["title".into(), "Algedonic review".into()],
            ],
            ..board_wire.clone()
        };
        assert_eq!(
            admit_nip100_kanban(Some(&grant), Some(&alg_wire))
                .unwrap_err()
                .code,
            "PermissionDenied"
        );

        // Valid 30301 board admitted and signs cleanly.
        let op = admit_nip100_kanban(Some(&grant), Some(&board_wire)).expect("board admitted");
        let enc = encrypted_example("correct horse");
        let signed = sign_operation_with_slots(&enc, "correct horse", EXAMPLE_NPUB, &op)
            .expect("sign kind 30301");
        let parsed =
            hkask_nostr_core::Event::from_json(&signed.to_string()).expect("kind 30301 verifies");
        assert_eq!(parsed.kind(), hkask_nostr_signer::KANBAN_BOARD_KIND);

        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    #[test]
    fn admit_nip100_kanban_refuses_non_public_u_tags() {
        let server = format!("nip100-u-tag-test-{}", uuid::Uuid::new_v4());
        let grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("nostr sign grant");
        let mut wire = NostrKanbanNip100Wire {
            kind: hkask_nostr_signer::KANBAN_CARD_KIND,
            created_at: 1_700_000_000,
            content: "card".into(),
            tags: vec![
                vec!["d".into(), "card-1".into()],
                vec!["title".into(), "Card".into()],
                vec!["a".into(), "30301:aaaa:board".into()],
                vec!["u".into(), "file:///home/user/private".into()],
            ],
            relays: vec!["wss://nos.lol".into()],
        };
        let error = admit_nip100_kanban(Some(&grant), Some(&wire))
            .expect_err("a local u tag must be refused");
        assert_eq!(error.code, "PermissionDenied");

        wire.tags[3] = vec!["u".into(), "https://example.com/upstream".into()];
        assert!(
            admit_nip100_kanban(Some(&grant), Some(&wire)).is_ok(),
            "a public https u tag is admitted"
        );
        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    #[test]
    fn validate_nip34_git_payload_refuses_non_public_upstream_fork() {
        let mut payload = NostrGitNip34Wire {
            kind: hkask_nostr_signer::GIT_REPO_ANNOUNCEMENT_KIND,
            created_at: 1_700_000_000,
            content: String::new(),
            tags: vec![
                vec!["d".into(), "repo".into()],
                vec!["clone".into(), "https://github.com/org/repo.git".into()],
                vec!["u".into(), "http://127.0.0.1/upstream".into()],
            ],
            visibility: "public".into(),
            relays: vec!["wss://relay.ngit.dev".into()],
            visibility_escalation: false,
        };
        let error = validate_nip34_git_payload(&payload, &[]).expect_err("loopback u tag");
        assert_eq!(error.code, "PermissionDenied");

        let pubkey = "a".repeat(64);
        for coordinate in [
            format!("30617:{pubkey}:upstream"),
            format!(" 30617:{pubkey}:upstream:repo\n"),
            format!("30617:{pubkey}:upstream repo"),
        ] {
            payload.tags[2] = vec!["u".into(), coordinate];
            assert!(
                validate_nip34_git_payload(&payload, &[]).is_ok(),
                "a public coordinate u tag is admitted"
            );
        }

        for coordinate in [
            "30617:abc:upstream".to_string(),
            format!("30617:{}:upstream", "A".repeat(64)),
            format!("30617:{pubkey}:"),
        ] {
            payload.tags[2] = vec!["u".into(), coordinate];
            let error = validate_nip34_git_payload(&payload, &[])
                .expect_err("malformed public coordinate must be refused");
            assert_eq!(error.code, "PermissionDenied");
            assert!(error.message.contains("coordinate"), "{error:?}");
        }
    }

    #[test]
    fn validate_public_imeta_refuses_loopback_and_single_label() {
        let attachment = |url: &str| NostrMediaAttachment {
            url: url.to_string(),
            mime_type: "video/mp4".into(),
            sha256: "a".repeat(64),
            size: 1,
            dimensions: None,
            fallback_urls: Vec::new(),
        };
        assert!(validate_public_imeta(&[attachment("http://127.0.0.1/x.mp4")]).is_err());
        assert!(validate_public_imeta(&[attachment("https://intranet/x.mp4")]).is_err());
        assert!(validate_public_imeta(&[attachment("https://blossom.example.com/x.mp4")]).is_ok());
    }

    #[test]
    fn admit_won_enforces_grant_kind_and_protocol_tags() {
        let server = format!("won-gate-test-{}", uuid::Uuid::new_v4());
        let grant = crate::delegation_grants::grant_for_server(
            &server,
            &[crate::delegation_grants::NOSTR_SIGN.to_string()],
        )
        .expect("nostr sign grant");

        let signer_pubkey =
            hex::encode(hkask_nostr_core::decode_npub(EXAMPLE_NPUB).expect("example npub decodes"));
        let offer = hkask_won::Offer {
            v: 1,
            summary: "test the WoN signing gate".into(),
            expires_at: 1_700_000_100,
        };
        let condition_ref = hkask_won::EventRef {
            event_id: "ab".repeat(32),
            coordinate: Some(format!("39101:{signer_pubkey}:condition-1")),
            relay_hint: None,
            author_pubkey: Some(signer_pubkey.clone()),
        };
        let encoded = hkask_won::encode_offer(&offer, "offer-1", &condition_ref, &signer_pubkey)
            .expect("offer encodes");
        let offer_wire = NostrWonWire {
            kind: encoded.kind,
            created_at: 1_700_000_000,
            content: encoded.content,
            tags: encoded.tags,
            relays: vec!["wss://nos.lol".into()],
        };

        assert_eq!(admit_won(None, Some(&offer_wire)).unwrap_err().code, "Auth");

        let mut bad_kind = offer_wire.clone();
        bad_kind.kind = 1;
        assert_eq!(
            admit_won(Some(&grant), Some(&bad_kind)).unwrap_err().code,
            "InvalidArgument"
        );

        let mut bad_tag = offer_wire.clone();
        bad_tag.tags = vec![vec!["d".into(), "offer-1".into()]];
        assert_eq!(
            admit_won(Some(&grant), Some(&bad_tag)).unwrap_err().code,
            "InvalidArgument"
        );

        let mut bad_content = offer_wire.clone();
        bad_content.content = "{}".into();
        assert_eq!(
            admit_won(Some(&grant), Some(&bad_content))
                .unwrap_err()
                .code,
            "InvalidArgument"
        );

        let op = admit_won(Some(&grant), Some(&offer_wire)).expect("offer admitted");
        let enc = encrypted_example("correct horse");
        let signed = sign_operation_with_slots(&enc, "correct horse", EXAMPLE_NPUB, &op)
            .expect("sign WoN offer");
        let parsed =
            hkask_nostr_core::Event::from_json(&signed.to_string()).expect("WoN offer verifies");
        assert_eq!(parsed.kind(), hkask_nostr_signer::WON_OFFER_KIND);

        crate::delegation_grants::revoke_delegation_grant(&server);
    }

    #[test]
    fn nested_reply_uses_distinct_root_and_parent_authors() {
        let key = hkask_nostr_signer::SecretKey::from_nsec(EXAMPLE_NSEC).expect("key");
        let root = "1".repeat(64);
        let parent = "2".repeat(64);
        let root_author = "4".repeat(64);
        let parent_author = "5".repeat(64);

        let operation = NostrSignOperation::Reply(NostrReplyWire {
            created_at: 1_700_000_000,
            root_event_id_hex: root.clone(),
            reply_to_event_id_hex: Some(parent.clone()),
            target_pubkey_hex: parent_author.clone(),
            root_author_pubkey_hex: Some(root_author.clone()),
            root_kind: 30023,
            content: "nested comment".into(),
            relays: vec![],
            pow_bits: None,
        });
        let event = sign_operation_with_key(&key, &operation).expect("signs");
        let tags = event.tags();
        assert!(tags.contains(&vec!["E".into(), root, String::new(), root_author.clone()]));
        assert!(tags.contains(&vec!["P".into(), root_author]));
        assert!(tags.contains(&vec![
            "e".into(),
            parent,
            String::new(),
            parent_author.clone()
        ]));
        assert!(tags.contains(&vec!["p".into(), parent_author]));
    }

    #[test]
    fn top_level_reply_defaults_the_root_author_to_the_target() {
        let key = hkask_nostr_signer::SecretKey::from_nsec(EXAMPLE_NSEC).expect("key");
        let root = "1".repeat(64);
        let author = "4".repeat(64);
        let operation = NostrSignOperation::Reply(NostrReplyWire {
            created_at: 1_700_000_000,
            root_event_id_hex: root.clone(),
            reply_to_event_id_hex: None,
            target_pubkey_hex: author.clone(),
            root_author_pubkey_hex: None,
            root_kind: 30023,
            content: "top-level comment".into(),
            relays: vec![],
            pow_bits: None,
        });
        let event = sign_operation_with_key(&key, &operation).expect("signs");
        let tags = event.tags();
        assert!(tags.contains(&vec!["E".into(), root, String::new(), author.clone()]));
        assert!(tags.contains(&vec!["P".into(), author.clone()]));
        assert!(tags.contains(&vec!["p".into(), author]));
    }
}
