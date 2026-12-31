//! BIP-340 signing for the editor's Nostr operations: notes, articles,
//! profiles, highlights, lists, NIP-34 Git, NIP-100 Kanban, WoN work records,
//! NIP-57/NIP-61 zaps, and scoped BUD-11 `kind: 24242` Blossom upload
//! authorization tokens. Every operation is allowlisted and validated before
//! the key is used.

use chacha20poly1305::aead::Generate;
use hkask_nostr_core::{Event, event_id};
use hkask_types::hashing::is_lower_hex_64 as is_lower_sha256_hex;
use thiserror::Error;
use zeroize::Zeroizing;

use crate::secret::SecretKey;

/// Profile metadata kind (NIP-01: <https://nostr-nips.com/nip-01>).
pub const PROFILE_KIND: u16 = 0;

/// Short text note kind (NIP-01: <https://nostr-nips.com/nip-01>).
pub const NOTE_KIND: u16 = 1;

/// Follow list kind (NIP-02: <https://nostr-nips.com/nip-02>).
pub const FOLLOWS_KIND: u16 = 3;

/// Maximum followed pubkeys in one NIP-02 `kind: 3` contact list.
pub const MAX_FOLLOWS: usize = 2_000;

/// Event deletion request kind (NIP-09: <https://nostr-nips.com/nip-09>).
pub const DELETION_KIND: u16 = 5;

/// Repost kind for `kind: 1` notes (NIP-18: <https://nostr-nips.com/nip-18>).
pub const REPOST_KIND: u16 = 6;

/// Generic repost kind for non-`kind: 1` events (NIP-18: <https://nostr-nips.com/nip-18>).
pub const GENERIC_REPOST_KIND: u16 = 16;

/// Maximum target event IDs in one NIP-09 deletion request.
pub const MAX_DELETION_TARGETS: usize = 20;

/// Reaction kind (NIP-25: <https://nostr-nips.com/nip-25>).
pub const REACTION_KIND: u16 = 7;

/// Comment kind (NIP-22: <https://nostr-nips.com/nip-22>).
pub const COMMENT_KIND: u16 = 1111;

/// Long-form Markdown article kind (NIP-23: <https://nostr-nips.com/nip-23>).
pub const ARTICLE_KIND: u16 = 30_023;

/// Highlight kind (NIP-84: <https://nostr-nips.com/nip-84>).
pub const HIGHLIGHT_KIND: u16 = 9_802;

/// Maximum Markdown characters in one NIP-23 `kind: 30023` article.
pub const MAX_ARTICLE_CHARS: usize = 64_000;

/// Mute list kind (NIP-51: <https://nostr-nips.com/nip-51>).
pub const MUTE_LIST_KIND: u16 = 10_000;

/// Bookmark list kind (NIP-51: <https://nostr-nips.com/nip-51>).
pub const BOOKMARK_LIST_KIND: u16 = 10_003;

/// Relay list metadata kind (NIP-65: <https://nostr-nips.com/nip-65>).
pub const RELAY_LIST_KIND: u16 = 10_002;

/// DM inbox relay list kind (NIP-17: <https://nostr-nips.com/nip-17>).
pub const DM_RELAYS_KIND: u16 = 10_050;

/// Nutzap info kind (NIP-61: <https://nostr-nips.com/nip-61>).
pub const NUTZAP_INFO_KIND: u16 = 10_019;

/// Maximum entries in one NIP-51 list (`kind: 10000` or `kind: 10003`).
pub const MAX_LIST_ITEMS: usize = 500;

/// Blossom authorization token kind (BUD-11).
pub const BLOSSOM_AUTH_KIND: u16 = 24_242;

/// NIP-57 Lightning zap request kind.
pub const ZAP_REQUEST_KIND: u16 = hkask_nostr_core::ZAP_REQUEST_KIND;

/// NIP-61 Cashu nutzap kind.
pub const NUTZAP_KIND: u16 = hkask_nostr_core::NUTZAP_KIND;

// NIP-34/NIP-100 kinds and limits are single-sourced in `hkask-nostr-core`;
// the aliases preserve this crate's public names.
pub use hkask_nostr_core::KIND_GIT_SERVICE_LIST as GIT_SERVICE_LIST_KIND;
pub use hkask_nostr_core::KIND_ISSUE as GIT_ISSUE_KIND;
pub use hkask_nostr_core::KIND_KANBAN_BOARD as KANBAN_BOARD_KIND;
pub use hkask_nostr_core::KIND_KANBAN_CARD as KANBAN_CARD_KIND;
pub use hkask_nostr_core::KIND_PATCH as GIT_PATCH_KIND;
pub use hkask_nostr_core::KIND_PULL_REQUEST as GIT_PULL_REQUEST_KIND;
pub use hkask_nostr_core::KIND_PULL_REQUEST_UPDATE as GIT_PULL_REQUEST_UPDATE_KIND;
pub use hkask_nostr_core::KIND_REPO_ANNOUNCEMENT as GIT_REPO_ANNOUNCEMENT_KIND;
pub use hkask_nostr_core::KIND_REPO_STATE as GIT_REPO_STATE_KIND;
pub use hkask_nostr_core::KIND_STATUS_APPLIED as GIT_STATUS_APPLIED_KIND;
pub use hkask_nostr_core::KIND_STATUS_CLOSED as GIT_STATUS_CLOSED_KIND;
pub use hkask_nostr_core::KIND_STATUS_DRAFT as GIT_STATUS_DRAFT_KIND;
pub use hkask_nostr_core::KIND_STATUS_OPEN as GIT_STATUS_OPEN_KIND;
pub use hkask_nostr_core::KIND_WON_COMMIT as WON_COMMIT_KIND;
pub use hkask_nostr_core::KIND_WON_CONDITION as WON_CONDITION_KIND;
pub use hkask_nostr_core::KIND_WON_ESCALATION as WON_ESCALATION_KIND;
pub use hkask_nostr_core::KIND_WON_OFFER as WON_OFFER_KIND;
pub use hkask_nostr_core::KIND_WON_RUBRIC_RESULT as WON_RUBRIC_RESULT_KIND;
pub use hkask_nostr_core::KIND_WON_SUBMISSION as WON_SUBMISSION_KIND;
pub use hkask_nostr_core::MAX_KANBAN_CONTENT_BYTES;
pub use hkask_nostr_core::MAX_PATCH_BYTES as MAX_GIT_PATCH_BYTES;
pub use hkask_nostr_core::MAX_WON_CONTENT_BYTES;

/// Maximum `imeta` attachments signed onto one kind 1 note.
pub const MAX_IMETA_ATTACHMENTS: usize = 4;

/// Maximum Blossom servers scoped into one `kind: 24242` upload token.
pub const MAX_BLOSSOM_SERVERS: usize = 8;

/// Validated input for one NIP-92 `imeta` media tag on a kind 1 note.
///
/// Only `imeta` tags can be built from this struct — never `e`, `p`, `a`, `q`
/// or any reply/mention tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImetaAttachment {
    pub url: String,
    pub mime_type: String,
    pub sha256: String,
    pub size: u64,
    pub dimensions: Option<(u32, u32)>,
    pub fallback_urls: Vec<String>,
}

/// Outward-looking NIP-32 delegation disclosure attached when an event is
/// signed without interactive operator approval (e.g. `kask.nostr.autopublish`).
///
/// Closed enum: callers cannot inject arbitrary Nostr tags through this type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DelegationDisclosure {
    /// Event was signed under standing `autopublish` authorization without
    /// interactive operator approval.
    Autopublish,
}

impl DelegationDisclosure {
    /// Exact NIP-32 self-labeling tags (`L` namespace + `l` label).
    pub fn nip32_tags(self) -> [Vec<String>; 2] {
        match self {
            Self::Autopublish => [
                vec!["L".to_string(), "kask.delegation".to_string()],
                vec![
                    "l".to_string(),
                    "autopublish".to_string(),
                    "kask.delegation".to_string(),
                ],
            ],
        }
    }
}

fn push_delegation_disclosure(
    tags: &mut Vec<Vec<String>>,
    disclosure: Option<DelegationDisclosure>,
) {
    if let Some(d) = disclosure {
        tags.extend(d.nip32_tags());
    }
}

/// Why nothing was signed. No variant carries key material.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SignError {
    /// The kind is not allowed for this signing operation. Refused before the
    /// key is used.
    #[error("kind {kind} is not allowed for this signing operation")]
    KindNotAllowed { kind: u16 },
    /// A NIP-01 `kind: 0` profile metadata request violated its field invariants.
    #[error("invalid profile metadata: {reason}")]
    InvalidProfile { reason: &'static str },
    /// A NIP-84 `kind: 9802` highlight violated its field invariants.
    #[error("invalid highlight: {reason}")]
    InvalidHighlight { reason: &'static str },
    /// An `imeta` attachment violated NIP-92's shape invariants.
    #[error("invalid media attachment: {reason}")]
    InvalidAttachment { reason: &'static str },
    /// A Blossom upload auth request violated BUD-11's scoping invariants.
    #[error("invalid Blossom upload authorization: {reason}")]
    InvalidBlossomAuth { reason: &'static str },
    /// A NIP-57 zap request or NIP-61 nutzap violated its protocol invariants.
    #[error("invalid zap payload: {reason}")]
    InvalidZap { reason: &'static str },
    /// A NIP-25 reaction violated its protocol invariants.
    #[error("invalid reaction payload: {reason}")]
    InvalidReaction { reason: &'static str },
    /// A NIP-10 or NIP-22 reply violated its protocol invariants.
    #[error("invalid reply payload: {reason}")]
    InvalidReply { reason: &'static str },
    /// A NIP-09 deletion request violated its protocol invariants.
    #[error("invalid deletion payload: {reason}")]
    InvalidDeletion { reason: &'static str },
    /// A NIP-18 repost violated its protocol invariants.
    #[error("invalid repost payload: {reason}")]
    InvalidRepost { reason: &'static str },
    /// A NIP-02 follow list violated its protocol invariants.
    #[error("invalid follow list payload: {reason}")]
    InvalidFollows { reason: &'static str },
    /// A NIP-23 long-form article violated its protocol invariants.
    #[error("invalid article payload: {reason}")]
    InvalidArticle { reason: &'static str },
    /// A NIP-51 list (`kind: 10000` / `kind: 10003`) violated its protocol invariants.
    #[error("invalid list payload: {reason}")]
    InvalidList { reason: &'static str },
    /// A NIP-34 Git-on-Nostr payload violated its protocol invariants.
    #[error("invalid NIP-34 git payload: {reason}")]
    InvalidNip34 { reason: &'static str },
    /// A NIP-100 Kanban-on-Nostr payload violated its protocol invariants.
    #[error("invalid NIP-100 kanban payload: {reason}")]
    InvalidNip100 { reason: &'static str },
    /// A WoN payload violated its protocol invariants.
    #[error("invalid WoN payload: {reason}")]
    InvalidWon { reason: &'static str },
    /// The operating system did not supply random bytes for the signature's
    /// auxiliary randomness.
    #[error("the operating system did not supply random bytes")]
    Randomness,
    /// The curve library produced no signature, or the signature it produced
    /// did not verify. Not reachable for a valid key; present so no path
    /// panics and nothing unverified is returned.
    #[error("signing failed")]
    Signature,
}

fn is_clean_http_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() > "https://".len()
        && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn is_clean_server_domain(domain: &str) -> bool {
    !domain.is_empty()
        && !domain.contains("://")
        && !domain.contains('/')
        && !domain
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c.is_ascii_uppercase())
}

fn build_imeta_tag(attachment: &ImetaAttachment) -> Result<Vec<String>, SignError> {
    if !is_clean_http_url(&attachment.url) {
        return Err(SignError::InvalidAttachment {
            reason: "url must be an http(s) URL with no whitespace or control characters",
        });
    }
    if attachment.mime_type.is_empty()
        || !attachment.mime_type.contains('/')
        || attachment
            .mime_type
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(SignError::InvalidAttachment {
            reason: "mime_type must be type/subtype with no whitespace",
        });
    }
    if !is_lower_sha256_hex(&attachment.sha256) {
        return Err(SignError::InvalidAttachment {
            reason: "sha256 must be 64 lowercase hex characters",
        });
    }
    if attachment.size == 0 {
        return Err(SignError::InvalidAttachment {
            reason: "size must be greater than zero",
        });
    }
    if let Some((w, h)) = attachment.dimensions
        && (w == 0 || h == 0)
    {
        return Err(SignError::InvalidAttachment {
            reason: "dimensions must have non-zero width and height",
        });
    }
    for fallback in &attachment.fallback_urls {
        if !is_clean_http_url(fallback) {
            return Err(SignError::InvalidAttachment {
                reason: "fallback url must be an http(s) URL with no whitespace",
            });
        }
    }

    let mut tag = vec![
        "imeta".to_string(),
        format!("url {}", attachment.url),
        format!("m {}", attachment.mime_type),
        format!("x {}", attachment.sha256),
        format!("size {}", attachment.size),
    ];
    if let Some((w, h)) = attachment.dimensions {
        tag.push(format!("dim {w}x{h}"));
    }
    for fallback in &attachment.fallback_urls {
        tag.push(format!("fallback {fallback}"));
    }
    Ok(tag)
}

fn sign_verified_parts(
    key: &SecretKey,
    kind: u16,
    created_at: u64,
    tags: Vec<Vec<String>>,
    content: &str,
) -> Result<Event, SignError> {
    let pubkey = key.x_only_public_key();
    let id = event_id(&pubkey, created_at, kind, &tags, content);
    let aux_rand = Zeroizing::new(<[u8; 32]>::try_generate().map_err(|_| SignError::Randomness)?);
    let signature = sign_with_aux(key, &id, &aux_rand)?;
    // `Event::from_parts` recomputes the id and verifies the signature, so an
    // event that does not verify never leaves this function.
    Event::from_parts(
        pubkey,
        created_at,
        kind,
        tags,
        content.to_string(),
        signature,
    )
    .map_err(|_| SignError::Signature)
}

/// Validated NIP-01 `kind: 0` profile metadata fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileMetadata {
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub about: Option<String>,
    pub picture: Option<String>,
    pub banner: Option<String>,
    pub website: Option<String>,
    pub nip05: Option<String>,
    pub lud16: Option<String>,
    pub lud06: Option<String>,
}

fn json_escape_str(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 2);
    out.push('"');
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_valid_handle_address(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && domain.contains('.')
        && !value.chars().any(char::is_whitespace)
        && !local.contains('/')
        && !domain.contains('/')
        && !domain.contains('@')
}

/// Sign a NIP-01 `kind: 0` replaceable profile metadata event.
pub fn sign_profile(
    key: &SecretKey,
    created_at: u64,
    meta: &ProfileMetadata,
) -> Result<Event, SignError> {
    let mut entries: Vec<(&'static str, String)> = Vec::new();
    let mut push_text =
        |field: &'static str, raw: Option<&str>, max_len: usize| -> Result<(), SignError> {
            if let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) {
                if val.chars().count() > max_len {
                    return Err(SignError::InvalidProfile {
                        reason: "profile field exceeds maximum character length",
                    });
                }
                entries.push((field, val.to_string()));
            }
            Ok(())
        };
    push_text("name", meta.name.as_deref(), 200)?;
    push_text("display_name", meta.display_name.as_deref(), 200)?;
    push_text("about", meta.about.as_deref(), 2_000)?;
    push_text("lud06", meta.lud06.as_deref(), 500)?;

    for (field, raw) in [
        ("picture", meta.picture.as_deref()),
        ("banner", meta.banner.as_deref()),
        ("website", meta.website.as_deref()),
    ] {
        if let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) {
            if val.chars().count() > 500
                || !val.starts_with("https://")
                || val.chars().any(char::is_whitespace)
            {
                return Err(SignError::InvalidProfile {
                    reason: "picture and website must be clean https:// URLs (<=500 chars)",
                });
            }
            entries.push((field, val.to_string()));
        }
    }
    for (field, raw) in [
        ("nip05", meta.nip05.as_deref()),
        ("lud16", meta.lud16.as_deref()),
    ] {
        if let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) {
            if val.chars().count() > 256 || !is_valid_handle_address(val) {
                return Err(SignError::InvalidProfile {
                    reason: "nip05 and lud16 must be valid user@domain addresses",
                });
            }
            entries.push((field, val.to_string()));
        }
    }
    if entries.is_empty() {
        return Err(SignError::InvalidProfile {
            reason: "at least one profile metadata field must be provided",
        });
    }
    let mut content = String::from("{");
    for (ix, (k, v)) in entries.iter().enumerate() {
        if ix > 0 {
            content.push(',');
        }
        content.push_str(&json_escape_str(k));
        content.push(':');
        content.push_str(&json_escape_str(v));
    }
    content.push('}');
    sign_verified_parts(key, PROFILE_KIND, created_at, Vec::new(), &content)
}

/// Validated metadata for a NIP-84 `kind: 9802` highlight event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HighlightDraft {
    pub source_event_id_hex: Option<String>,
    /// Optional NIP-33 / NIP-84 addressable coordinate (`<kind>:<64-hex-pubkey>:<d-tag>`,
    /// e.g. `30023:<hex>:<slug>`) emitted as an `a` tag.
    pub source_address: Option<String>,
    pub source_author_hex: Option<String>,
    pub source_url: Option<String>,
    pub comment: Option<String>,
}

fn is_valid_addressable_coord(coord: &str) -> bool {
    let mut parts = coord.splitn(3, ':');
    let (Some(kind_str), Some(pubkey), Some(d_tag)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(kind) = kind_str.parse::<u16>() else {
        return false;
    };
    if !(30_000..=39_999).contains(&kind) {
        return false;
    }
    if !is_lower_sha256_hex(pubkey) {
        return false;
    }
    !d_tag.is_empty() && d_tag.chars().count() <= 256 && !d_tag.chars().any(char::is_control)
}

/// Sign a NIP-84 `kind: 9802` highlight event carrying a quoted passage and
/// optional source event (`e`), addressable coordinate (`a`), source author
/// (`p`), source URL (`r`), and commentary (`comment`).
pub fn sign_highlight(
    key: &SecretKey,
    created_at: u64,
    quoted_text: &str,
    draft: &HighlightDraft,
    disclosure: Option<DelegationDisclosure>,
) -> Result<Event, SignError> {
    let trimmed = quoted_text.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 4_000 {
        return Err(SignError::InvalidHighlight {
            reason: "highlight quoted text must be non-empty and at most 4000 characters",
        });
    }
    let mut tags: Vec<Vec<String>> = Vec::new();
    if let Some(ev_id) = draft
        .source_event_id_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_lower_sha256_hex(ev_id) {
            return Err(SignError::InvalidHighlight {
                reason: "source_event_id_hex must be 64 lowercase hex characters",
            });
        }
        tags.push(vec!["e".to_string(), ev_id.to_string()]);
    }
    if let Some(addr) = draft
        .source_address
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_valid_addressable_coord(addr) {
            return Err(SignError::InvalidHighlight {
                reason: "source_address must be <kind(30000-39999)>:<64-char-lower-hex-pubkey>:<d-tag>",
            });
        }
        tags.push(vec!["a".to_string(), addr.to_string()]);
    }
    if let Some(author) = draft
        .source_author_hex
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !is_lower_sha256_hex(author) {
            return Err(SignError::InvalidHighlight {
                reason: "source_author_hex must be 64 lowercase hex characters",
            });
        }
        tags.push(vec![
            "p".to_string(),
            author.to_string(),
            String::new(),
            "author".to_string(),
        ]);
    }
    if let Some(url) = draft
        .source_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !url.starts_with("https://") || url.chars().any(char::is_whitespace) || url.len() > 1_000
        {
            return Err(SignError::InvalidHighlight {
                reason: "source_url must be a clean https:// URL (<=1000 chars)",
            });
        }
        tags.push(vec!["r".to_string(), url.to_string()]);
    }
    if let Some(comment) = draft
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if comment.chars().count() > 2_000 {
            return Err(SignError::InvalidHighlight {
                reason: "highlight comment must be at most 2000 characters",
            });
        }
        tags.push(vec!["comment".to_string(), comment.to_string()]);
    }
    push_delegation_disclosure(&mut tags, disclosure);
    sign_verified_parts(key, HIGHLIGHT_KIND, created_at, tags, trimmed)
}

/// Sign one NIP-34 Git-on-Nostr event (`30617`, `30618`, `1617`, `1618`,
/// `1619`, or the optional `10317` Git service list). Refuses any other kind
/// and checks required tags/size bounds before touching the signing key.
pub fn sign_nip34_git(
    key: &SecretKey,
    kind: u16,
    created_at: u64,
    tags: Vec<Vec<String>>,
    content: &str,
) -> Result<Event, SignError> {
    let has_tag = |name: &str| {
        tags.iter()
            .any(|t| t.len() >= 2 && t[0] == name && !t[1].trim().is_empty())
    };
    match kind {
        GIT_REPO_ANNOUNCEMENT_KIND => {
            if !has_tag("d") || !has_tag("clone") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 30617 repo announcement requires non-empty d and clone tags",
                });
            }
        }
        GIT_REPO_STATE_KIND => {
            if !has_tag("d") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 30618 repo state requires non-empty d tag",
                });
            }
        }
        GIT_PATCH_KIND => {
            if content.trim().is_empty() || content.len() > MAX_GIT_PATCH_BYTES {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1617 patch content must be non-empty and at most 60 KiB",
                });
            }
            if !has_tag("a") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1617 patch requires an a tag referencing the target repository",
                });
            }
        }
        GIT_PULL_REQUEST_KIND | GIT_PULL_REQUEST_UPDATE_KIND => {
            if !has_tag("a") || !has_tag("c") || !has_tag("clone") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1618/1619 pull request requires a, c, and clone tags",
                });
            }
        }
        GIT_ISSUE_KIND => {
            if content.trim().is_empty() {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1621 issue content must be non-empty",
                });
            }
            if !has_tag("a") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1621 issue requires an a tag referencing the target repository",
                });
            }
        }
        GIT_STATUS_OPEN_KIND
        | GIT_STATUS_APPLIED_KIND
        | GIT_STATUS_CLOSED_KIND
        | GIT_STATUS_DRAFT_KIND => {
            if !has_tag("e") {
                return Err(SignError::InvalidNip34 {
                    reason: "kind 1630-1633 status event requires an e tag referencing the target event",
                });
            }
        }
        GIT_SERVICE_LIST_KIND => {}
        other => return Err(SignError::KindNotAllowed { kind: other }),
    }
    sign_verified_parts(key, kind, created_at, tags, content)
}

/// Sign one NIP-100 Kanban-on-Nostr event (`30301` Board or `30302` Card).
///
/// Refuses any other kind, enforces required tags (`d`, `title`, and `a` for
/// cards), enforces the 32 KiB content cap, and refuses `Gemba walk` board
/// titles (including the retired legacy name) as defense-in-depth before
/// touching the signing key.
pub fn sign_nip100_kanban(
    key: &SecretKey,
    kind: u16,
    created_at: u64,
    tags: Vec<Vec<String>>,
    content: &str,
) -> Result<Event, SignError> {
    if content.len() > MAX_KANBAN_CONTENT_BYTES {
        return Err(SignError::InvalidNip100 {
            reason: "NIP-100 content exceeds 32 KiB limit",
        });
    }
    let first_tag = |name: &str| {
        tags.iter()
            .find(|t| t.len() >= 2 && t[0] == name && !t[1].trim().is_empty())
            .map(|t| t[1].trim())
    };
    match kind {
        KANBAN_BOARD_KIND => {
            if first_tag("d").is_none() {
                return Err(SignError::InvalidNip100 {
                    reason: "kind 30301 kanban board requires a non-empty d tag",
                });
            }
            let Some(title) = first_tag("title") else {
                return Err(SignError::InvalidNip100 {
                    reason: "kind 30301 kanban board requires a non-empty title tag",
                });
            };
            if ["Gemba walk", "Algedonic review"]
                .iter()
                .any(|name| title.eq_ignore_ascii_case(name))
            {
                return Err(SignError::InvalidNip100 {
                    reason: "Gemba walk boards (including legacy-named records) are permanently local-only",
                });
            }
        }
        KANBAN_CARD_KIND => {
            if first_tag("d").is_none() || first_tag("title").is_none() {
                return Err(SignError::InvalidNip100 {
                    reason: "kind 30302 kanban card requires non-empty d and title tags",
                });
            }
            let Some(a_tag) = first_tag("a") else {
                return Err(SignError::InvalidNip100 {
                    reason: "kind 30302 kanban card requires an a tag referencing kind 30301",
                });
            };
            if !a_tag.starts_with("30301:") {
                return Err(SignError::InvalidNip100 {
                    reason: "kind 30302 card a tag must reference a 30301 board coordinate",
                });
            }
        }
        other => return Err(SignError::KindNotAllowed { kind: other }),
    }
    sign_verified_parts(key, kind, created_at, tags, content)
}

/// Sign one WoN event (Condition, Offer, Commit, Submission, Rubric Result,
/// or Escalation). Refuses any other kind, requires the matching `t` tag and,
/// for addressable kinds, a non-empty `d` tag, and enforces the WoN content
/// bound before touching the signing key.
pub fn sign_won_event(
    key: &SecretKey,
    kind: u16,
    created_at: u64,
    tags: Vec<Vec<String>>,
    content: &str,
) -> Result<Event, SignError> {
    let (expected_tag, addressable) = match kind {
        WON_CONDITION_KIND => ("won-condition", true),
        WON_OFFER_KIND => ("won-offer", true),
        WON_COMMIT_KIND => ("won-commit", false),
        WON_SUBMISSION_KIND => ("won-submission", true),
        WON_RUBRIC_RESULT_KIND => ("won-rubric-result", false),
        WON_ESCALATION_KIND => ("won-escalation", false),
        other => return Err(SignError::KindNotAllowed { kind: other }),
    };
    if content.len() > MAX_WON_CONTENT_BYTES {
        return Err(SignError::InvalidWon {
            reason: "WoN content exceeds 64 KiB limit",
        });
    }
    let has_tag = |name: &str, value: &str| {
        tags.iter()
            .any(|tag| tag.len() >= 2 && tag[0] == name && tag[1] == value)
    };
    if addressable
        && !tags
            .iter()
            .any(|tag| tag.len() >= 2 && tag[0] == "d" && !tag[1].trim().is_empty())
    {
        return Err(SignError::InvalidWon {
            reason: "addressable WoN event requires a non-empty d tag",
        });
    }
    if !has_tag("t", expected_tag) {
        return Err(SignError::InvalidWon {
            reason: "WoN event is missing its protocol t tag",
        });
    }
    sign_verified_parts(key, kind, created_at, tags, content)
}

/// Sign one untagged event with `key` and return it verified.
///
/// Only `kind` 1 is accepted. The event carries no tags, so a reply, a
/// mention or any other tagged note cannot be produced here.
pub fn sign_event(
    key: &SecretKey,
    kind: u16,
    created_at: u64,
    content: &str,
) -> Result<Event, SignError> {
    if kind != NOTE_KIND {
        return Err(SignError::KindNotAllowed { kind });
    }
    sign_verified_parts(key, NOTE_KIND, created_at, Vec::new(), content)
}

/// Target metadata for a NIP-10 quote note (`["q", event_id, relay_hint, pubkey]` + `["p", pubkey]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteTarget {
    pub event_id_hex: String,
    pub author_pubkey_hex: String,
    pub relay_hint: Option<String>,
}

/// Sign one kind 1 note with zero or more validated NIP-92 `imeta` media tags
/// Sign one kind 1 note with optional NIP-92 `imeta` attachments, optional
/// NIP-10 quote target (`q` + `p` tags), optional NIP-13 PoW (`nonce` tag),
/// and optional decoupled hashtags (`t` tags).
pub fn sign_note_with_imeta_quote_pow_and_hashtags(
    key: &SecretKey,
    created_at: u64,
    content: &str,
    attachments: &[ImetaAttachment],
    quote: Option<&QuoteTarget>,
    pow_bits: Option<u8>,
    hashtags: &[String],
    disclosure: Option<DelegationDisclosure>,
) -> Result<Event, SignError> {
    if attachments.len() > MAX_IMETA_ATTACHMENTS {
        return Err(SignError::InvalidAttachment {
            reason: "at most 4 media attachments may be signed onto one note",
        });
    }
    if hashtags.len() > 16 {
        return Err(SignError::InvalidReply {
            reason: "at most 16 hashtags may be signed onto one note",
        });
    }
    let mut tags = Vec::with_capacity(
        attachments.len()
            + hashtags.len()
            + if quote.is_some() { 2 } else { 0 }
            + if pow_bits.is_some() { 1 } else { 0 },
    );
    for attachment in attachments {
        tags.push(build_imeta_tag(attachment)?);
    }
    for raw in hashtags {
        let tag = raw.trim().trim_start_matches('#').to_ascii_lowercase();
        if tag.is_empty()
            || tag.chars().count() > 64
            || tag.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SignError::InvalidReply {
                reason: "hashtags must be 1..=64 non-whitespace characters",
            });
        }
        tags.push(vec!["t".to_string(), tag]);
    }
    if let Some(quote) = quote {
        if !is_lower_sha256_hex(&quote.event_id_hex) {
            return Err(SignError::InvalidReply {
                reason: "quote event_id_hex must be 64 lowercase hex characters",
            });
        }
        if !is_lower_sha256_hex(&quote.author_pubkey_hex) {
            return Err(SignError::InvalidReply {
                reason: "quote author_pubkey_hex must be 64 lowercase hex characters",
            });
        }
        let relay_hint = quote.relay_hint.as_deref().unwrap_or("").trim();
        if !relay_hint.is_empty() && !relay_hint.starts_with("wss://") {
            return Err(SignError::InvalidReply {
                reason: "quote relay_hint must be empty or start with wss://",
            });
        }
        tags.push(vec![
            "q".to_string(),
            quote.event_id_hex.clone(),
            relay_hint.to_string(),
            quote.author_pubkey_hex.clone(),
        ]);
        tags.push(vec!["p".to_string(), quote.author_pubkey_hex.clone()]);
    }
    push_delegation_disclosure(&mut tags, disclosure);
    if let Some(bits) = pow_bits {
        let pubkey = key.x_only_public_key();
        let nonce_tag = hkask_nostr_core::mine_nip13_nonce(
            &pubkey, created_at, NOTE_KIND, &tags, content, bits,
        )
        .ok_or(SignError::InvalidReply {
            reason: "pow_bits must be between 1 and 24",
        })?;
        tags.push(nonce_tag);
    }
    sign_verified_parts(key, NOTE_KIND, created_at, tags, content)
}

/// NIP-10 quote target (`q` + `p` tags), and optional NIP-13 PoW (`nonce` tag).
pub fn sign_note_with_imeta_quote_and_pow(
    key: &SecretKey,
    created_at: u64,
    content: &str,
    attachments: &[ImetaAttachment],
    quote: Option<&QuoteTarget>,
    pow_bits: Option<u8>,
) -> Result<Event, SignError> {
    sign_note_with_imeta_quote_pow_and_hashtags(
        key,
        created_at,
        content,
        attachments,
        quote,
        pow_bits,
        &[],
        None,
    )
}

/// Sign a NIP-25 `kind: 7` reaction (<https://nostr-nips.com/nip-25>) targeting
/// a specific event and its author.
pub fn sign_reaction(
    key: &SecretKey,
    created_at: u64,
    target_event_id_hex: &str,
    target_pubkey_hex: &str,
    content: &str,
    disclosure: Option<DelegationDisclosure>,
) -> Result<Event, SignError> {
    if !is_lower_sha256_hex(target_event_id_hex) {
        return Err(SignError::InvalidReaction {
            reason: "target_event_id_hex must be 64 lowercase hex characters",
        });
    }
    if !is_lower_sha256_hex(target_pubkey_hex) {
        return Err(SignError::InvalidReaction {
            reason: "target_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    let reaction = content.trim();
    if reaction.is_empty() || reaction.chars().count() > 32 {
        return Err(SignError::InvalidReaction {
            reason: "reaction content must be 1..=32 characters (e.g. '+' or an emoji)",
        });
    }
    let mut tags = vec![
        vec!["e".to_string(), target_event_id_hex.to_string()],
        vec!["p".to_string(), target_pubkey_hex.to_string()],
    ];
    push_delegation_disclosure(&mut tags, disclosure);
    sign_verified_parts(key, REACTION_KIND, created_at, tags, reaction)
}

/// Target metadata for a NIP-10 (`kind: 1`, <https://nostr-nips.com/nip-10>) or
/// NIP-22 (`kind: 1111`, <https://nostr-nips.com/nip-22>) reply/comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyTarget {
    pub root_event_id_hex: String,
    pub reply_to_event_id_hex: Option<String>,
    /// Author of the thread root (NIP-22 `P` and the `E` author hint).
    pub root_author_pubkey_hex: String,
    /// Author of the event being replied to (NIP-10 `p`; NIP-22 `p` and the
    /// parent `e` author hint). Equal to the root author for a top-level
    /// reply.
    pub parent_author_pubkey_hex: String,
    pub root_kind: u16,
}

/// Sign a NIP-10 (`kind: 1`) or NIP-22 (`kind: 1111`) reply with optional
/// NIP-13 PoW (`nonce` tag).
pub fn sign_reply_with_pow(
    key: &SecretKey,
    created_at: u64,
    content: &str,
    target: &ReplyTarget,
    pow_bits: Option<u8>,
    disclosure: Option<DelegationDisclosure>,
) -> Result<Event, SignError> {
    if content.trim().is_empty() {
        return Err(SignError::InvalidReply {
            reason: "reply content cannot be empty",
        });
    }
    if !is_lower_sha256_hex(&target.root_event_id_hex) {
        return Err(SignError::InvalidReply {
            reason: "root_event_id_hex must be 64 lowercase hex characters",
        });
    }
    if !is_lower_sha256_hex(&target.root_author_pubkey_hex) {
        return Err(SignError::InvalidReply {
            reason: "root_author_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    if !is_lower_sha256_hex(&target.parent_author_pubkey_hex) {
        return Err(SignError::InvalidReply {
            reason: "parent_author_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    if let Some(reply_to) = &target.reply_to_event_id_hex {
        if !is_lower_sha256_hex(reply_to) {
            return Err(SignError::InvalidReply {
                reason: "reply_to_event_id_hex must be 64 lowercase hex characters",
            });
        }
    }

    let (kind, mut tags) = if target.root_kind == NOTE_KIND {
        let mut tags = vec![vec![
            "e".to_string(),
            target.root_event_id_hex.clone(),
            String::new(),
            "root".to_string(),
        ]];
        if let Some(reply_to) = target
            .reply_to_event_id_hex
            .as_deref()
            .filter(|id| *id != target.root_event_id_hex)
        {
            tags.push(vec![
                "e".to_string(),
                reply_to.to_string(),
                String::new(),
                "reply".to_string(),
            ]);
        }
        tags.push(vec![
            "p".to_string(),
            target.parent_author_pubkey_hex.clone(),
        ]);
        (NOTE_KIND, tags)
    } else {
        let parent_id = target
            .reply_to_event_id_hex
            .as_deref()
            .unwrap_or(&target.root_event_id_hex);
        let parent_kind = if target
            .reply_to_event_id_hex
            .as_deref()
            .is_some_and(|id| id != target.root_event_id_hex)
        {
            COMMENT_KIND
        } else {
            target.root_kind
        };
        let tags = vec![
            vec![
                "E".to_string(),
                target.root_event_id_hex.clone(),
                String::new(),
                target.root_author_pubkey_hex.clone(),
            ],
            vec!["K".to_string(), target.root_kind.to_string()],
            vec!["P".to_string(), target.root_author_pubkey_hex.clone()],
            vec![
                "e".to_string(),
                parent_id.to_string(),
                String::new(),
                target.parent_author_pubkey_hex.clone(),
            ],
            vec!["k".to_string(), parent_kind.to_string()],
            vec!["p".to_string(), target.parent_author_pubkey_hex.clone()],
        ];
        (COMMENT_KIND, tags)
    };
    push_delegation_disclosure(&mut tags, disclosure);
    if let Some(bits) = pow_bits {
        let pubkey = key.x_only_public_key();
        let nonce_tag =
            hkask_nostr_core::mine_nip13_nonce(&pubkey, created_at, kind, &tags, content, bits)
                .ok_or(SignError::InvalidReply {
                    reason: "pow_bits must be between 1 and 24",
                })?;
        tags.push(nonce_tag);
    }
    sign_verified_parts(key, kind, created_at, tags, content)
}

/// Validated metadata for a NIP-23 `kind: 30023` long-form Markdown article
/// (<https://nostr-nips.com/nip-23>).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleDraft {
    pub slug: String,
    pub title: String,
    pub summary: Option<String>,
    pub published_at: u64,
    pub hashtags: Vec<String>,
}

/// Sign a NIP-23 `kind: 30023` long-form Markdown article.
pub fn sign_article(
    key: &SecretKey,
    created_at: u64,
    content_markdown: &str,
    draft: &ArticleDraft,
) -> Result<Event, SignError> {
    let slug = draft.slug.trim();
    if slug.is_empty()
        || slug.len() > 128
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(SignError::InvalidArticle {
            reason: "article slug must be 1..=128 ASCII [a-zA-Z0-9._-] characters",
        });
    }
    let title = draft.title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(SignError::InvalidArticle {
            reason: "article title must be 1..=200 characters",
        });
    }
    let chars = content_markdown.chars().count();
    if content_markdown.trim().is_empty() || chars > MAX_ARTICLE_CHARS {
        return Err(SignError::InvalidArticle {
            reason: "article markdown body must be non-empty and at most 64000 characters",
        });
    }
    if draft.hashtags.len() > 16 {
        return Err(SignError::InvalidArticle {
            reason: "at most 16 hashtags are allowed per article",
        });
    }
    let mut tags = vec![
        vec!["d".to_string(), slug.to_string()],
        vec!["title".to_string(), title.to_string()],
        vec!["published_at".to_string(), draft.published_at.to_string()],
    ];
    if let Some(summary) = draft.summary.as_deref().map(str::trim)
        && !summary.is_empty()
    {
        if summary.chars().count() > 500 {
            return Err(SignError::InvalidArticle {
                reason: "article summary must be at most 500 characters",
            });
        }
        tags.push(vec!["summary".to_string(), summary.to_string()]);
    }
    let mut seen_tags = std::collections::HashSet::new();
    for raw in &draft.hashtags {
        let tag = raw.trim().trim_start_matches('#').to_ascii_lowercase();
        if tag.is_empty() || tag.len() > 64 {
            return Err(SignError::InvalidArticle {
                reason: "each hashtag must be 1..=64 characters",
            });
        }
        if seen_tags.insert(tag.clone()) {
            tags.push(vec!["t".to_string(), tag]);
        }
    }
    sign_verified_parts(key, ARTICLE_KIND, created_at, tags, content_markdown)
}

/// Sign a NIP-51 replaceable list (`kind: 10000` or `kind: 10003`) while
/// preserving non-`e`/`p` tags (such as `a`, `t`, `word`, `r`) and any
/// encrypted private list `content` from the operator's prior list event.
pub fn sign_list_with_preserved(
    key: &SecretKey,
    created_at: u64,
    kind: u16,
    event_ids_hex: &[String],
    pubkeys_hex: &[String],
    preserved_tags: &[Vec<String>],
    preserved_content: &str,
) -> Result<Event, SignError> {
    if kind != MUTE_LIST_KIND && kind != BOOKMARK_LIST_KIND {
        return Err(SignError::InvalidList {
            reason: "only NIP-51 mute lists (kind 10000) and bookmark lists (kind 10003) are signed here",
        });
    }
    if event_ids_hex.len() + pubkeys_hex.len() + preserved_tags.len() > MAX_LIST_ITEMS {
        return Err(SignError::InvalidList {
            reason: "list exceeds maximum of 500 entries",
        });
    }
    if preserved_content.len() > 32_768 {
        return Err(SignError::InvalidList {
            reason: "preserved private list content exceeds 32 KiB",
        });
    }
    let mut tags =
        Vec::with_capacity(event_ids_hex.len() + pubkeys_hex.len() + preserved_tags.len());
    let mut seen_e = std::collections::HashSet::new();
    for id in event_ids_hex {
        if !is_lower_sha256_hex(id) {
            return Err(SignError::InvalidList {
                reason: "each event id must be 64 lowercase hex characters",
            });
        }
        if seen_e.insert(id.as_str()) {
            tags.push(vec!["e".to_string(), id.clone()]);
        }
    }
    let mut seen_p = std::collections::HashSet::new();
    for pk in pubkeys_hex {
        if !is_lower_sha256_hex(pk) {
            return Err(SignError::InvalidList {
                reason: "each pubkey must be 64 lowercase hex characters",
            });
        }
        if seen_p.insert(pk.as_str()) {
            tags.push(vec!["p".to_string(), pk.clone()]);
        }
    }
    for tag in preserved_tags {
        let Some(name) = tag.first().map(String::as_str) else {
            continue;
        };
        if name == "e" || name == "p" || name.is_empty() || tag.len() > 8 {
            continue;
        }
        tags.push(tag.clone());
    }
    sign_verified_parts(key, kind, created_at, tags, preserved_content)
}

/// Sign a NIP-17 `kind: 10050` DM inbox relay list (<https://nostr-nips.com/nip-17>).
/// Sign a NIP-65 `kind: 10002` replaceable relay list event.
///
/// Each entry in `relay_urls` is either a bare `wss://...` URL (read+write) or
/// `wss://...|read` / `wss://...|write` to carry an explicit NIP-65 marker.
/// NC-3: a public relay/mint URL must be credential-free and name a
/// publicly routable host. Single-label names are rejected because they
/// resolve through local search domains.
/// Dedup key for a relay URL: scheme and host are case-insensitive, path and
/// query are case-sensitive. Lowercasing the whole URL would merge distinct
/// endpoints such as `/Inbox` and `/inbox`.
fn relay_dedup_key(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(parsed) => {
            let scheme = parsed.scheme().to_ascii_lowercase();
            let host = parsed.host_str().unwrap_or_default().to_ascii_lowercase();
            let port = parsed
                .port()
                .map(|port| format!(":{port}"))
                .unwrap_or_default();
            let path = parsed.path();
            let query = parsed
                .query()
                .map(|query| format!("?{query}"))
                .unwrap_or_default();
            format!("{scheme}://{host}{port}{path}{query}")
        }
        Err(_) => url.to_string(),
    }
}

fn is_public_wss_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "wss" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed
        .host()
        .is_some_and(hkask_types::net_guard::is_public_host)
}

fn is_public_https_url(raw: &str) -> bool {
    let Ok(parsed) = url::Url::parse(raw) else {
        return false;
    };
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    parsed
        .host()
        .is_some_and(hkask_types::net_guard::is_public_host)
}

pub fn sign_relay_list(
    key: &SecretKey,
    created_at: u64,
    relay_urls: &[String],
) -> Result<Event, SignError> {
    if relay_urls.is_empty() || relay_urls.len() > 16 {
        return Err(SignError::InvalidList {
            reason: "kind 10002 relay list must name between 1 and 16 wss:// relays",
        });
    }
    let mut tags: Vec<Vec<String>> = Vec::with_capacity(relay_urls.len());
    // URL (case-insensitive) -> index of its emitted tag, so a duplicate
    // carrying the other NIP-65 role merges into one unmarked read+write
    // entry instead of silently dropping the second marker.
    let mut seen: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(relay_urls.len());
    for raw in relay_urls {
        let trimmed = raw.trim();
        let (url, marker) = match trimmed.rsplit_once('|') {
            Some((u, "read")) => (u.trim(), Some("read")),
            Some((u, "write")) => (u.trim(), Some("write")),
            Some(_) => {
                return Err(SignError::InvalidList {
                    reason: "kind 10002 relay marker after '|' must be 'read' or 'write'",
                });
            }
            None => (trimmed, None),
        };
        if !is_public_wss_url(url) || url.chars().any(char::is_whitespace) || url.len() > 512 {
            return Err(SignError::InvalidList {
                reason: "kind 10002 relays must be public wss:// URLs without whitespace",
            });
        }
        let key = relay_dedup_key(url);
        if let Some(&index) = seen.get(&key) {
            let existing = &mut tags[index];
            let merged_marker = match (existing.get(2).map(String::as_str), marker) {
                (Some("read"), Some("read")) => Some("read"),
                (Some("write"), Some("write")) => Some("write"),
                // Unmarked means read+write, and read+write are
                // complementary roles: either one absorbs the other.
                _ => None,
            };
            existing.truncate(2);
            if let Some(m) = merged_marker {
                existing.push(m.to_string());
            }
        } else {
            seen.insert(key, tags.len());
            let mut tag = vec!["r".to_string(), url.to_string()];
            if let Some(m) = marker {
                tag.push(m.to_string());
            }
            tags.push(tag);
        }
    }
    sign_verified_parts(key, RELAY_LIST_KIND, created_at, tags, "")
}

/// Sign a NIP-17 `kind: 10050` DM inbox relay list event.
pub fn sign_dm_relays(
    key: &SecretKey,
    created_at: u64,
    relay_urls: &[String],
) -> Result<Event, SignError> {
    if relay_urls.is_empty() || relay_urls.len() > 16 {
        return Err(SignError::InvalidList {
            reason: "kind 10050 DM relay list must name between 1 and 16 wss:// relays",
        });
    }
    let mut tags = Vec::with_capacity(relay_urls.len());
    let mut seen = std::collections::HashSet::new();
    for raw in relay_urls {
        let url = raw.trim();
        if !is_public_wss_url(url) || url.len() > 256 {
            return Err(SignError::InvalidList {
                reason: "every DM relay URL must be a public wss:// URL",
            });
        }
        if seen.insert(url.to_string()) {
            tags.push(vec!["relay".to_string(), url.to_string()]);
        }
    }
    sign_verified_parts(key, DM_RELAYS_KIND, created_at, tags, "")
}

/// Sign a NIP-61 `kind: 10019` nutzap info event (<https://nostr-nips.com/nip-61>).
pub fn sign_nutzap_info(
    key: &SecretKey,
    created_at: u64,
    relay_urls: &[String],
    mint_urls: &[String],
    p2pk_pubkey_hex: &str,
) -> Result<Event, SignError> {
    if relay_urls.is_empty() || relay_urls.len() > 16 {
        return Err(SignError::InvalidList {
            reason: "kind 10019 nutzap info must name between 1 and 16 wss:// relays",
        });
    }
    if mint_urls.is_empty() || mint_urls.len() > 8 {
        return Err(SignError::InvalidList {
            reason: "kind 10019 nutzap info must name between 1 and 8 https:// mints",
        });
    }
    let normalized_p2pk = hkask_nostr_core::validate_nip61_p2pk_pubkey(p2pk_pubkey_hex).map_err(
        |_| SignError::InvalidList {
            reason: "kind 10019 p2pk_pubkey_hex must be a 66-char 02-prefixed compressed hex key",
        },
    )?;
    let mut tags = Vec::with_capacity(relay_urls.len() + mint_urls.len() + 1);
    let mut seen_relays = std::collections::HashSet::new();
    for raw in relay_urls {
        let url = raw.trim();
        if !is_public_wss_url(url) || url.len() > 256 {
            return Err(SignError::InvalidList {
                reason: "every nutzap relay URL must be a public wss:// URL",
            });
        }
        if seen_relays.insert(url.to_string()) {
            tags.push(vec!["relay".to_string(), url.to_string()]);
        }
    }
    let mut seen_mints = std::collections::HashSet::new();
    for raw in mint_urls {
        let url = raw.trim();
        if !is_public_https_url(url) || url.len() > 256 {
            return Err(SignError::InvalidList {
                reason: "every nutzap mint URL must be a public https:// URL",
            });
        }
        if seen_mints.insert(url.to_string()) {
            tags.push(vec!["mint".to_string(), url.to_string()]);
        }
    }
    tags.push(vec!["pubkey".to_string(), normalized_p2pk]);
    sign_verified_parts(key, NUTZAP_INFO_KIND, created_at, tags, "")
}

/// Sign a NIP-09 `kind: 5` event deletion request (<https://nostr-nips.com/nip-09>)
/// targeting one or more event IDs authored by the same key.
///
/// Always requires explicit operator confirmation in the editor (never bypassed
/// by `autopublish`), because NIP-09 deletion requests cannot be undone.
pub fn sign_deletion(
    key: &SecretKey,
    created_at: u64,
    target_event_ids: &[String],
    target_kind: Option<u16>,
    reason: &str,
) -> Result<Event, SignError> {
    if target_event_ids.is_empty() || target_event_ids.len() > MAX_DELETION_TARGETS {
        return Err(SignError::InvalidDeletion {
            reason: "target_event_ids must name between 1 and 20 events",
        });
    }
    let mut tags = Vec::with_capacity(target_event_ids.len() + usize::from(target_kind.is_some()));
    for id in target_event_ids {
        if !is_lower_sha256_hex(id) {
            return Err(SignError::InvalidDeletion {
                reason: "each target event id must be 64 lowercase hex characters",
            });
        }
        tags.push(vec!["e".to_string(), id.clone()]);
    }
    if let Some(kind) = target_kind {
        tags.push(vec!["k".to_string(), kind.to_string()]);
    }
    sign_verified_parts(key, DELETION_KIND, created_at, tags, reason.trim())
}

/// Sign a NIP-18 repost (<https://nostr-nips.com/nip-18>): `kind: 6` when
/// `target_kind == 1`, or `kind: 16` generic repost with a `["k", kind]` tag
/// for any other kind (e.g. `kind: 30023` articles).
pub fn sign_repost(
    key: &SecretKey,
    created_at: u64,
    target_event_id_hex: &str,
    target_pubkey_hex: &str,
    target_kind: u16,
    relay_hint: Option<&str>,
    disclosure: Option<DelegationDisclosure>,
) -> Result<Event, SignError> {
    if !is_lower_sha256_hex(target_event_id_hex) {
        return Err(SignError::InvalidRepost {
            reason: "target_event_id_hex must be 64 lowercase hex characters",
        });
    }
    if !is_lower_sha256_hex(target_pubkey_hex) {
        return Err(SignError::InvalidRepost {
            reason: "target_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    let hint = relay_hint.map(str::trim).unwrap_or("");
    let mut e_tag = vec!["e".to_string(), target_event_id_hex.to_string()];
    if !hint.is_empty() {
        e_tag.push(hint.to_string());
    }
    let mut tags = vec![e_tag, vec!["p".to_string(), target_pubkey_hex.to_string()]];
    let kind = if target_kind == NOTE_KIND {
        REPOST_KIND
    } else {
        tags.push(vec!["k".to_string(), target_kind.to_string()]);
        GENERIC_REPOST_KIND
    };
    push_delegation_disclosure(&mut tags, disclosure);
    sign_verified_parts(key, kind, created_at, tags, "")
}

/// Sign a NIP-02 `kind: 3` follow list (<https://nostr-nips.com/nip-02>).
/// Each pubkey must be 64 lowercase hex characters; duplicates are dropped in
/// order and capped at [`MAX_FOLLOWS`].
pub fn sign_follows(
    key: &SecretKey,
    created_at: u64,
    followed_pubkeys_hex: &[String],
) -> Result<Event, SignError> {
    if followed_pubkeys_hex.len() > MAX_FOLLOWS {
        return Err(SignError::InvalidFollows {
            reason: "follow list exceeds maximum of 2000 pubkeys",
        });
    }
    let mut seen = std::collections::HashSet::with_capacity(followed_pubkeys_hex.len());
    let mut tags = Vec::with_capacity(followed_pubkeys_hex.len());
    for pk in followed_pubkeys_hex {
        if !is_lower_sha256_hex(pk) {
            return Err(SignError::InvalidFollows {
                reason: "each followed pubkey must be 64 lowercase hex characters",
            });
        }
        if seen.insert(pk.as_str()) {
            tags.push(vec!["p".to_string(), pk.clone()]);
        }
    }
    sign_verified_parts(key, FOLLOWS_KIND, created_at, tags, "")
}

/// Sign a short-lived BUD-11 `kind: 24242` Blossom upload authorization token
/// scoped to `server_domains` and `sha256_hashes`.
pub fn sign_blossom_upload_auth(
    key: &SecretKey,
    created_at: u64,
    expiration: u64,
    server_domains: &[String],
    sha256_hashes: &[String],
) -> Result<Event, SignError> {
    if expiration <= created_at {
        return Err(SignError::InvalidBlossomAuth {
            reason: "expiration must be strictly after created_at",
        });
    }
    if server_domains.is_empty() || server_domains.len() > MAX_BLOSSOM_SERVERS {
        return Err(SignError::InvalidBlossomAuth {
            reason: "server_domains must name between 1 and 8 Blossom servers",
        });
    }
    for domain in server_domains {
        if !is_clean_server_domain(domain) {
            return Err(SignError::InvalidBlossomAuth {
                reason: "server domain must be lowercase host[:port] without scheme or path",
            });
        }
    }
    if sha256_hashes.is_empty() || sha256_hashes.len() > MAX_IMETA_ATTACHMENTS {
        return Err(SignError::InvalidBlossomAuth {
            reason: "sha256_hashes must name between 1 and 4 blobs",
        });
    }
    for hash in sha256_hashes {
        if !is_lower_sha256_hex(hash) {
            return Err(SignError::InvalidBlossomAuth {
                reason: "each blob hash must be 64 lowercase hex characters",
            });
        }
    }

    let mut tags = Vec::with_capacity(2 + server_domains.len() + sha256_hashes.len());
    tags.push(vec!["t".to_string(), "upload".to_string()]);
    for domain in server_domains {
        tags.push(vec!["server".to_string(), domain.clone()]);
    }
    tags.push(vec!["expiration".to_string(), expiration.to_string()]);
    for hash in sha256_hashes {
        tags.push(vec!["x".to_string(), hash.clone()]);
    }

    sign_verified_parts(
        key,
        BLOSSOM_AUTH_KIND,
        created_at,
        tags,
        "Upload media blob",
    )
}

/// Sign a NIP-57 `kind: 9734` zap request event.
///
/// Only admitted via `host/sign_nostr_zap` in the editor — never `autopublish`.
pub fn sign_zap_request(
    key: &SecretKey,
    created_at: u64,
    recipient_pubkey_hex: &str,
    amount_msat: u64,
    relays: &[String],
    lnurl: Option<&str>,
    event_id_hex: Option<&str>,
    content: &str,
) -> Result<Event, SignError> {
    if !is_lower_sha256_hex(recipient_pubkey_hex) {
        return Err(SignError::InvalidZap {
            reason: "recipient_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    if amount_msat == 0 {
        return Err(SignError::InvalidZap {
            reason: "zap amount_msat must be greater than zero",
        });
    }
    if relays.is_empty() {
        return Err(SignError::InvalidZap {
            reason: "zap request must list at least one relay",
        });
    }
    if let Some(eid) = event_id_hex {
        if !is_lower_sha256_hex(eid) {
            return Err(SignError::InvalidZap {
                reason: "event_id_hex must be 64 lowercase hex characters",
            });
        }
    }

    let mut relay_tag = Vec::with_capacity(1 + relays.len());
    relay_tag.push("relays".to_string());
    for raw in relays {
        let url = raw.trim();
        if !is_public_wss_url(url) || url.len() > 256 {
            return Err(SignError::InvalidZap {
                reason: "every zap request relay URL must be a public wss:// URL",
            });
        }
        relay_tag.push(url.to_string());
    }

    let mut tags = vec![
        relay_tag,
        vec!["amount".to_string(), amount_msat.to_string()],
        vec!["p".to_string(), recipient_pubkey_hex.to_string()],
    ];
    if let Some(eid) = event_id_hex {
        tags.push(vec!["e".to_string(), eid.to_string()]);
    }
    if let Some(lnurl_str) = lnurl.filter(|s| !s.trim().is_empty()) {
        tags.push(vec!["lnurl".to_string(), lnurl_str.trim().to_string()]);
    }

    sign_verified_parts(key, ZAP_REQUEST_KIND, created_at, tags, content)
}

/// Sign a NIP-61 `kind: 9321` nutzap event carrying P2PK-locked Cashu proofs.
///
/// Only admitted via `host/sign_nostr_zap` in the editor — never `autopublish`.
pub fn sign_nutzap(
    key: &SecretKey,
    created_at: u64,
    recipient_pubkey_hex: &str,
    mint_url: &str,
    proofs_json: &[String],
    event_id_hex: Option<&str>,
    content: &str,
) -> Result<Event, SignError> {
    if !is_lower_sha256_hex(recipient_pubkey_hex) {
        return Err(SignError::InvalidZap {
            reason: "recipient_pubkey_hex must be 64 lowercase hex characters",
        });
    }
    let mint_url = mint_url.trim();
    if !is_public_https_url(mint_url) || mint_url.len() > 256 {
        return Err(SignError::InvalidZap {
            reason: "mint_url must be a public https:// URL",
        });
    }
    if proofs_json.is_empty() {
        return Err(SignError::InvalidZap {
            reason: "nutzap must include at least one Cashu proof JSON entry",
        });
    }
    if let Some(eid) = event_id_hex {
        if !is_lower_sha256_hex(eid) {
            return Err(SignError::InvalidZap {
                reason: "event_id_hex must be 64 lowercase hex characters",
            });
        }
    }

    let mut tags = Vec::with_capacity(3 + proofs_json.len());
    for proof in proofs_json {
        tags.push(vec!["proof".to_string(), proof.clone()]);
    }
    tags.push(vec!["u".to_string(), mint_url.to_string()]);
    tags.push(vec!["p".to_string(), recipient_pubkey_hex.to_string()]);
    if let Some(eid) = event_id_hex {
        tags.push(vec!["e".to_string(), eid.to_string()]);
    }

    sign_verified_parts(key, NUTZAP_KIND, created_at, tags, content)
}

/// BIP-340 signature of `message` under `key` with the given auxiliary
/// randomness. [`sign_event`] supplies fresh randomness; tests supply the
/// published values.
fn sign_with_aux(
    key: &SecretKey,
    message: &[u8],
    aux_rand: &[u8; 32],
) -> Result<[u8; 64], SignError> {
    key.sign_raw(message, aux_rand).ok_or(SignError::Signature)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BIP-340's test vectors: the same unmodified file the core crate's
    /// verification test reads.
    const BIP340_VECTORS: &str =
        include_str!("../../hkask-nostr-core/tests/fixtures/bip340-test-vectors.csv");

    /// NIP-19's published `nsec` example and the public key NIP-19 lists for
    /// it. A throwaway key from the specification.
    const NIP19_NSEC: &str = "nsec1vl029mgpspedva04g90vltkh6fvh240zqtv9k0t9af8935ke9laqsnlfe5";
    const NIP19_PUBKEY_HEX: &str =
        "7e7e9c42a91bfef19fa929e5fda1b72e0ebc1a4c1141673e2794234d86addf4e";

    fn bytes<const N: usize>(text: &str, what: &str, index: &str) -> [u8; N] {
        hex::decode(text)
            .unwrap_or_else(|error| panic!("vector {index}: {what}: {error}"))
            .try_into()
            .unwrap_or_else(|_| panic!("vector {index}: {what} is not {N} bytes"))
    }

    /// expect: this crate signs exactly as BIP-340 specifies, and derives the
    /// public key BIP-340 states for each secret key.
    /// pre: every published vector that carries a secret key (0 to 3 and 15 to
    /// 18; message sizes 32, 0, 1, 17 and 100 bytes).
    /// post: the derived public key and the signature equal the published
    /// "public key" and "signature" columns.
    #[test]
    fn bip340_published_signing_vectors_produce_published_signatures() {
        let mut signed = 0;
        for line in BIP340_VECTORS.lines().skip(1) {
            let fields: Vec<&str> = line.splitn(8, ',').collect();
            assert_eq!(fields.len(), 8, "malformed vector line: {line}");
            let index = fields[0];
            if fields[1].is_empty() {
                continue;
            }
            let key = SecretKey::from_bytes(&bytes::<32>(fields[1], "secret key", index))
                .unwrap_or_else(|error| panic!("vector {index}: secret key: {error}"));
            assert_eq!(
                hex::encode_upper(key.x_only_public_key()),
                fields[2],
                "vector {index}: public key"
            );
            let aux_rand = bytes::<32>(fields[3], "aux_rand", index);
            let message = hex::decode(fields[4])
                .unwrap_or_else(|error| panic!("vector {index}: message: {error}"));
            let signature = sign_with_aux(&key, &message, &aux_rand)
                .unwrap_or_else(|error| panic!("vector {index}: {error}"));
            assert_eq!(
                hex::encode_upper(signature),
                fields[5],
                "vector {index}: signature"
            );
            signed += 1;
        }
        assert_eq!(signed, 8, "the fixture holds 8 vectors with a secret key");
    }

    /// expect: a kind 1 note is signed into an event any client can verify.
    /// pre: NIP-19's example key, time 1700000000, content `hello nostr`.
    /// post: the event's id is the SHA-256 (coreutils `sha256sum`) of
    /// `[0,"7e7e…df4e",1700000000,1,[],"hello nostr"]`; author, kind, time and
    /// content are as given; it has no tags; and its JSON form verifies when
    /// read back through the core crate.
    #[test]
    fn a_kind_1_note_is_signed_into_a_verifiable_event() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let event = sign_event(&key, 1, 1_700_000_000, "hello nostr")
            .unwrap_or_else(|error| panic!("a kind 1 note must sign: {error}"));
        assert_eq!(
            hex::encode(event.id()),
            "03b64435a898c62cf0cd7e19eb48af2b6ae2787457a1e1f475f8f0368907fade"
        );
        assert_eq!(hex::encode(event.pubkey()), NIP19_PUBKEY_HEX);
        assert_eq!(event.kind(), 1);
        assert_eq!(event.created_at(), 1_700_000_000);
        assert_eq!(event.content(), "hello nostr");
        assert!(event.tags().is_empty());
        let read_back = Event::from_json(&event.to_json())
            .unwrap_or_else(|error| panic!("the signed event must verify: {error}"));
        assert_eq!(read_back, event);
    }

    #[test]
    fn sign_reaction_emits_verified_nip25_kind_7() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let target_id = "a".repeat(64);
        let target_pk = "b".repeat(64);
        let event = sign_reaction(&key, 1_700_000_000, &target_id, &target_pk, "+", None)
            .expect("valid NIP-25 reaction signs");
        assert_eq!(event.kind(), REACTION_KIND);
        assert_eq!(event.content(), "+");
        assert_eq!(
            event.tags(),
            &[
                vec!["e".to_string(), target_id],
                vec!["p".to_string(), target_pk]
            ]
        );
        assert_eq!(Event::from_json(&event.to_json()).expect("verifies"), event);
    }

    #[test]
    fn sign_nip100_kanban_signs_board_and_card_and_refuses_gemba_walk() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let board = sign_nip100_kanban(
            &key,
            KANBAN_BOARD_KIND,
            1_700_000_000,
            vec![
                vec!["d".into(), "board-1".into()],
                vec!["title".into(), "Public Roadmap".into()],
                vec!["col".into(), "c1".into(), "Backlog".into(), "0".into()],
            ],
            "",
        )
        .expect("valid 30301 board signs");
        assert_eq!(board.kind(), KANBAN_BOARD_KIND);
        assert_eq!(Event::from_json(&board.to_json()).expect("verifies"), board);

        let card = sign_nip100_kanban(
            &key,
            KANBAN_CARD_KIND,
            1_700_000_001,
            vec![
                vec!["d".into(), "card-1".into()],
                vec!["title".into(), "Task A".into()],
                vec!["a".into(), format!("30301:{NIP19_PUBKEY_HEX}:board-1")],
            ],
            "details",
        )
        .expect("valid 30302 card signs");
        assert_eq!(card.kind(), KANBAN_CARD_KIND);
        assert_eq!(Event::from_json(&card.to_json()).expect("verifies"), card);

        // Defense-in-depth: canonical and legacy review-board names refused.
        for title in ["Gemba walk", "Algedonic review"] {
            assert!(
                matches!(
                    sign_nip100_kanban(
                        &key,
                        KANBAN_BOARD_KIND,
                        1_700_000_002,
                        vec![
                            vec!["d".into(), "protected".into()],
                            vec!["title".into(), title.into()],
                        ],
                        "",
                    ),
                    Err(SignError::InvalidNip100 { .. })
                ),
                "reserved title must be refused: {title}"
            );
        }

        // Card missing 30301: a-tag refused.
        assert!(matches!(
            sign_nip100_kanban(
                &key,
                KANBAN_CARD_KIND,
                1_700_000_003,
                vec![
                    vec!["d".into(), "c2".into()],
                    vec!["title".into(), "Bad card".into()],
                    vec!["a".into(), "30023:abc:slug".into()],
                ],
                "",
            ),
            Err(SignError::InvalidNip100 { .. })
        ));

        // Wrong kind refused.
        assert_eq!(
            sign_nip100_kanban(&key, NOTE_KIND, 1_700_000_004, vec![], "hi"),
            Err(SignError::KindNotAllowed { kind: NOTE_KIND })
        );
    }

    #[test]
    fn sign_reply_emits_nip10_for_kind_1_and_nip22_for_articles() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let root = "1".repeat(64);
        let parent = "2".repeat(64);
        let author = "3".repeat(64);

        let nip10 = sign_reply_with_pow(
            &key,
            1_700_000_001,
            "great point",
            &ReplyTarget {
                root_event_id_hex: root.clone(),
                reply_to_event_id_hex: Some(parent.clone()),
                root_author_pubkey_hex: author.clone(),
                parent_author_pubkey_hex: author.clone(),
                root_kind: 1,
            },
            None,
            None,
        )
        .expect("NIP-10 reply signs");
        assert_eq!(nip10.kind(), NOTE_KIND);
        assert_eq!(
            nip10.tags(),
            &[
                vec!["e".into(), root.clone(), String::new(), "root".into()],
                vec!["e".into(), parent, String::new(), "reply".into()],
                vec!["p".into(), author.clone()],
            ]
        );

        let nip22 = sign_reply_with_pow(
            &key,
            1_700_000_002,
            "nice article",
            &ReplyTarget {
                root_event_id_hex: root.clone(),
                reply_to_event_id_hex: None,
                root_author_pubkey_hex: author.clone(),
                parent_author_pubkey_hex: author.clone(),
                root_kind: 30023,
            },
            None,
            None,
        )
        .expect("NIP-22 comment signs");
        assert_eq!(nip22.kind(), COMMENT_KIND);
        assert_eq!(nip22.tags()[0], vec!["E", &root, "", &author]);
        assert_eq!(nip22.tags()[1], vec!["K", "30023"]);
    }

    #[test]
    fn sign_reply_uses_distinct_root_and_parent_authors_for_nip22() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let root = "1".repeat(64);
        let parent = "2".repeat(64);
        let root_author = "4".repeat(64);
        let parent_author = "5".repeat(64);

        let comment = sign_reply_with_pow(
            &key,
            1_700_000_003,
            "reply to a comment on an article",
            &ReplyTarget {
                root_event_id_hex: root.clone(),
                reply_to_event_id_hex: Some(parent.clone()),
                root_author_pubkey_hex: root_author.clone(),
                parent_author_pubkey_hex: parent_author.clone(),
                root_kind: 30023,
            },
            None,
            None,
        )
        .expect("NIP-22 nested comment signs");

        assert_eq!(comment.kind(), COMMENT_KIND);
        assert_eq!(
            comment.tags(),
            &[
                vec!["E".into(), root, String::new(), root_author.clone()],
                vec!["K".into(), "30023".into()],
                vec!["P".into(), root_author],
                vec!["e".into(), parent, String::new(), parent_author.clone()],
                vec!["k".into(), "1111".into()],
                vec!["p".into(), parent_author],
            ]
        );
    }

    #[test]
    fn sign_repost_emits_kind_6_for_notes_and_kind_16_for_other_kinds() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let target_id = "a".repeat(64);
        let target_pk = "b".repeat(64);

        let r6 = sign_repost(&key, 1_700_000_000, &target_id, &target_pk, 1, None, None)
            .expect("kind:6 repost signs");
        assert_eq!(r6.kind(), REPOST_KIND);
        assert_eq!(r6.content(), "");
        assert_eq!(
            r6.tags(),
            &[
                vec!["e".to_string(), target_id.clone()],
                vec!["p".to_string(), target_pk.clone()],
            ]
        );
        assert_eq!(Event::from_json(&r6.to_json()).expect("verifies"), r6);

        let r16 = sign_repost(
            &key,
            1_700_000_001,
            &target_id,
            &target_pk,
            30023,
            Some("wss://nos.lol"),
            None,
        )
        .expect("kind:16 generic repost signs");
        assert_eq!(r16.kind(), GENERIC_REPOST_KIND);
        assert_eq!(
            r16.tags(),
            &[
                vec!["e".to_string(), target_id, "wss://nos.lol".to_string()],
                vec!["p".to_string(), target_pk],
                vec!["k".to_string(), "30023".to_string()],
            ]
        );
        assert_eq!(Event::from_json(&r16.to_json()).expect("verifies"), r16);
    }

    #[test]
    fn sign_follows_deduplicates_and_rejects_invalid_hex() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let event = sign_follows(&key, 1_700_000_002, &[a.clone(), b.clone(), a.clone()])
            .expect("kind:3 follows signs");
        assert_eq!(event.kind(), FOLLOWS_KIND);
        assert_eq!(event.tags(), &[vec!["p", &a], vec!["p", &b]]);
        assert_eq!(Event::from_json(&event.to_json()).expect("verifies"), event);

        assert!(sign_follows(&key, 1_700_000_003, &["not-hex".to_string()]).is_err());
    }

    /// expect: nothing but a kind 1 note is signed.
    /// pre: metadata (0), contacts (3), an encrypted DM (4), a deletion (5), a
    /// repost (6), a reaction (7), a seal (13), a gift wrap (1059), a comment
    /// (1111), a relay list (10002), an article (30023), and the edges 2 and
    /// 65535.
    /// post: `KindNotAllowed` naming the kind, for each. The refusal is the
    /// whole result: there is no event and no signature in it.
    #[test]
    fn any_kind_other_than_1_is_refused_without_a_signature() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        for kind in [0u16, 2, 3, 4, 5, 6, 7, 13, 1059, 1111, 10002, 30023, 65535] {
            assert_eq!(
                sign_event(&key, kind, 1_700_000_000, "hello nostr"),
                Err(SignError::KindNotAllowed { kind })
            );
        }
    }

    /// expect: each signature uses fresh auxiliary randomness, as BIP-340
    /// recommends.
    /// pre: the same key, time and content signed twice.
    /// post: the two events have the same id and different signatures; both
    /// verified when they were built.
    #[test]
    fn signing_the_same_note_twice_gives_two_signatures() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let first = sign_event(&key, 1, 1_700_000_000, "hello nostr").expect("signs");
        let second = sign_event(&key, 1, 1_700_000_000, "hello nostr").expect("signs again");
        assert_eq!(first.id(), second.id());
        assert_ne!(first.sig(), second.sig());
    }

    #[test]
    fn note_with_imeta_builds_nip92_tag_and_rejects_malformed_fields() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let sha = "b1674191a88ec5cdd733e4240a81803105dc412d6c6708d53ab94fc248f4f553".to_string();
        let valid = ImetaAttachment {
            url: format!("https://cdn.example.com/{sha}.mp4"),
            mime_type: "video/mp4".to_string(),
            sha256: sha.clone(),
            size: 29_028_878,
            dimensions: Some((1920, 1080)),
            fallback_urls: vec![format!("https://mirror.example.com/{sha}.mp4")],
        };
        let event = sign_note_with_imeta_quote_and_pow(
            &key,
            1_700_000_000,
            "clip",
            std::slice::from_ref(&valid),
            None,
            None,
        )
        .expect("valid imeta signs");
        assert_eq!(event.kind(), 1);
        assert_eq!(
            event.tags(),
            &[vec![
                "imeta".to_string(),
                format!("url https://cdn.example.com/{sha}.mp4"),
                "m video/mp4".to_string(),
                format!("x {sha}"),
                "size 29028878".to_string(),
                "dim 1920x1080".to_string(),
                format!("fallback https://mirror.example.com/{sha}.mp4"),
            ]]
        );
        Event::from_json(&event.to_json()).expect("round-trip verifies");

        let mut bad_hash = valid;
        bad_hash.sha256 = "NOT_HEX".to_string();
        assert!(matches!(
            sign_note_with_imeta_quote_and_pow(
                &key,
                1_700_000_000,
                "clip",
                &[bad_hash],
                None,
                None,
            ),
            Err(SignError::InvalidAttachment { .. })
        ));
    }

    #[test]
    fn note_with_quote_builds_nip10_q_and_p_tags_and_rejects_bad_ids() {
        let key = SecretKey::from_bytes(&[7u8; 32]).expect("valid test key");
        let quote = QuoteTarget {
            event_id_hex: "11".repeat(32),
            author_pubkey_hex: "22".repeat(32),
            relay_hint: Some("wss://nos.lol".to_string()),
        };
        let event = sign_note_with_imeta_quote_and_pow(
            &key,
            1_700_000_000,
            "Great point! nostr:note1...",
            &[],
            Some(&quote),
            None,
        )
        .expect("valid quote signs");
        assert_eq!(event.kind(), NOTE_KIND);
        assert_eq!(
            event.tags(),
            &[
                vec![
                    "q".to_string(),
                    "11".repeat(32),
                    "wss://nos.lol".to_string(),
                    "22".repeat(32),
                ],
                vec!["p".to_string(), "22".repeat(32)],
            ]
        );
        Event::from_json(&event.to_json()).expect("round-trip verifies");

        let bad_quote = QuoteTarget {
            event_id_hex: "not-hex".to_string(),
            author_pubkey_hex: "22".repeat(32),
            relay_hint: None,
        };
        assert!(
            sign_note_with_imeta_quote_and_pow(
                &key,
                1_700_000_000,
                "hi",
                &[],
                Some(&bad_quote),
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn note_with_decoupled_hashtags_emits_normalized_t_tags() {
        let key = SecretKey::from_bytes(&[9u8; 32]).expect("valid test key");
        let event = sign_note_with_imeta_quote_pow_and_hashtags(
            &key,
            1_700_000_000,
            "Clean prose without inline hash clutter.",
            &[],
            None,
            None,
            &["#Nostr".to_string(), "jumble".to_string()],
            None,
        )
        .expect("note with decoupled hashtags signs");
        assert_eq!(
            event.tags(),
            &[
                vec!["t".to_string(), "nostr".to_string()],
                vec!["t".to_string(), "jumble".to_string()],
            ]
        );
        assert!(
            sign_note_with_imeta_quote_pow_and_hashtags(
                &key,
                1_700_000_000,
                "bad tag",
                &[],
                None,
                None,
                &["two words".to_string()],
                None,
            )
            .is_err()
        );
    }

    #[test]
    fn sign_article_emits_nip23_kind_30023_and_validates_slug_and_title() {
        let key = SecretKey::from_bytes(&[9u8; 32]).expect("valid test key");
        let draft = ArticleDraft {
            slug: "co-research-notes-2026".to_string(),
            title: "Co-Research Notes".to_string(),
            summary: Some("A short abstract".to_string()),
            published_at: 1_700_000_000,
            hashtags: vec!["#nostr".to_string(), "research".to_string()],
        };
        let event = sign_article(&key, 1_700_000_000, "# Heading\n\nBody.", &draft)
            .expect("valid article signs");
        assert_eq!(event.kind(), ARTICLE_KIND);
        Event::from_json(&event.to_json()).expect("round-trip verifies");
        assert!(
            event
                .tags()
                .iter()
                .any(|t| t == &["d", "co-research-notes-2026"])
        );
        assert!(
            event
                .tags()
                .iter()
                .any(|t| t == &["title", "Co-Research Notes"])
        );
        assert!(event.tags().iter().any(|t| t == &["t", "nostr"]));

        let bad_slug = ArticleDraft {
            slug: "bad slug!".to_string(),
            ..draft
        };
        assert!(matches!(
            sign_article(&key, 1_700_000_000, "body", &bad_slug),
            Err(SignError::InvalidArticle { .. })
        ));
    }

    #[test]
    fn sign_list_allows_only_nip51_mute_and_bookmark_kinds() {
        let key = SecretKey::from_bytes(&[10u8; 32]).expect("valid test key");
        let ev = sign_list_with_preserved(
            &key,
            1_700_000_000,
            BOOKMARK_LIST_KIND,
            &["aa".repeat(32), "aa".repeat(32)],
            &[],
            &[],
            "",
        )
        .expect("bookmark list signs");
        assert_eq!(ev.kind(), BOOKMARK_LIST_KIND);
        assert_eq!(ev.tags(), &[vec!["e".to_string(), "aa".repeat(32)]]);
        Event::from_json(&ev.to_json()).expect("round-trip verifies");

        let mute = sign_list_with_preserved(
            &key,
            1_700_000_000,
            MUTE_LIST_KIND,
            &[],
            &["bb".repeat(32)],
            &[],
            "",
        )
        .expect("mute list signs");
        assert_eq!(mute.kind(), MUTE_LIST_KIND);
        assert_eq!(mute.tags(), &[vec!["p".to_string(), "bb".repeat(32)]]);

        assert!(matches!(
            sign_list_with_preserved(&key, 1_700_000_000, 10_001, &[], &[], &[], ""),
            Err(SignError::InvalidList { .. })
        ));
    }

    #[test]
    fn sign_profile_emits_verified_nip01_kind_0_and_validates_fields() {
        let key = SecretKey::from_bytes(&[12u8; 32]).expect("valid test key");
        // Empty profile rejected
        assert!(matches!(
            sign_profile(&key, 1_700_000_000, &ProfileMetadata::default()),
            Err(SignError::InvalidProfile { .. })
        ));
        // Non-https website rejected
        assert!(matches!(
            sign_profile(
                &key,
                1_700_000_000,
                &ProfileMetadata {
                    website: Some("http://insecure.example".into()),
                    ..Default::default()
                }
            ),
            Err(SignError::InvalidProfile { .. })
        ));
        // Bad NIP-05 rejected
        assert!(matches!(
            sign_profile(
                &key,
                1_700_000_000,
                &ProfileMetadata {
                    nip05: Some("not-an-address".into()),
                    ..Default::default()
                }
            ),
            Err(SignError::InvalidProfile { .. })
        ));
        // Valid profile signs and verifies
        let ev = sign_profile(
            &key,
            1_700_000_000,
            &ProfileMetadata {
                name: Some("alice".into()),
                about: Some("Researcher\n\"quoted\"".into()),
                nip05: Some("alice@example.com".into()),
                lud16: Some("alice@getalby.com".into()),
                ..Default::default()
            },
        )
        .expect("kind 0 signs");
        assert_eq!(ev.kind(), PROFILE_KIND);
        Event::from_json(&ev.to_json()).expect("kind 0 verifies");
        assert!(ev.content().contains("\"name\":\"alice\""));
        assert!(ev.content().contains("\"nip05\":\"alice@example.com\""));
    }

    #[test]
    fn sign_highlight_emits_verified_nip84_kind_9802() {
        let key = SecretKey::from_bytes(&[14u8; 32]).expect("valid test key");
        let ev_id = "aa".repeat(32);
        let author = "bb".repeat(32);
        let addr = format!("30023:{author}:cybernetics-essay");
        let ev = sign_highlight(
            &key,
            1_700_000_000,
            "Every good regulator of a system must be a model of that system.",
            &HighlightDraft {
                source_event_id_hex: Some(ev_id.clone()),
                source_address: Some(addr.clone()),
                source_author_hex: Some(author.clone()),
                source_url: Some("https://example.com/conant-ashby".into()),
                comment: Some("Core cybernetics axiom".into()),
            },
            None,
        )
        .expect("9802 signs");
        assert_eq!(ev.kind(), HIGHLIGHT_KIND);
        Event::from_json(&ev.to_json()).expect("9802 verifies");
        assert!(ev.tags().contains(&vec!["e".to_string(), ev_id]));
        assert!(ev.tags().contains(&vec!["a".to_string(), addr]));
        assert!(ev.tags().contains(&vec![
            "p".to_string(),
            author.clone(),
            String::new(),
            "author".to_string(),
        ]));
        assert!(ev.tags().contains(&vec![
            "comment".to_string(),
            "Core cybernetics axiom".to_string()
        ]));
        assert!(matches!(
            sign_highlight(&key, 1_700_000_000, "   ", &HighlightDraft::default(), None),
            Err(SignError::InvalidHighlight { .. })
        ));
        // Reject malformed addressable coordinates (non-addressable kind, bad pubkey, empty d-tag)
        for bad_addr in [
            format!("1:{author}:slug"),
            "30023:nothex:slug".to_string(),
            format!("30023:{author}:"),
        ] {
            assert!(matches!(
                sign_highlight(
                    &key,
                    1_700_000_000,
                    "Quoted excerpt",
                    &HighlightDraft {
                        source_address: Some(bad_addr),
                        ..HighlightDraft::default()
                    },
                    None,
                ),
                Err(SignError::InvalidHighlight { .. })
            ));
        }
    }

    #[test]
    fn delegation_disclosure_emits_nip32_tags_before_nip13_pow() {
        let key = SecretKey::from_bytes(&[23u8; 32]).expect("valid test key");
        let disclosure = Some(DelegationDisclosure::Autopublish);
        let expected_ns = vec!["L".to_string(), "kask.delegation".to_string()];
        let expected_label = vec![
            "l".to_string(),
            "autopublish".to_string(),
            "kask.delegation".to_string(),
        ];

        let note = sign_note_with_imeta_quote_pow_and_hashtags(
            &key,
            1_700_000_000,
            "Autopublished note with PoW",
            &[],
            None,
            Some(4),
            &[],
            disclosure,
        )
        .expect("note with disclosure + PoW signs");
        let verified = Event::from_json(&note.to_json()).expect("signature verifies");
        assert_eq!(verified.tags()[0], expected_ns);
        assert_eq!(verified.tags()[1], expected_label);
        assert_eq!(verified.tags()[2][0], "nonce");

        let target_id = "a".repeat(64);
        let target_pk = "b".repeat(64);
        let reply = sign_reply_with_pow(
            &key,
            1_700_000_001,
            "Autopublished reply with PoW",
            &ReplyTarget {
                root_event_id_hex: target_id.clone(),
                reply_to_event_id_hex: None,
                root_author_pubkey_hex: target_pk.clone(),
                parent_author_pubkey_hex: target_pk.clone(),
                root_kind: 1,
            },
            Some(4),
            disclosure,
        )
        .expect("reply with disclosure + PoW signs");
        let verified_reply = Event::from_json(&reply.to_json()).expect("reply verifies");
        assert!(verified_reply.tags().contains(&expected_ns));
        assert!(verified_reply.tags().contains(&expected_label));
        assert_eq!(
            verified_reply.tags().last().map(|t| t[0].as_str()),
            Some("nonce")
        );

        let rx = sign_reaction(&key, 1_700_000_002, &target_id, &target_pk, "+", disclosure)
            .expect("reaction signs");
        assert!(rx.tags().contains(&expected_ns));
        assert!(rx.tags().contains(&expected_label));

        let rp = sign_repost(
            &key,
            1_700_000_003,
            &target_id,
            &target_pk,
            1,
            None,
            disclosure,
        )
        .expect("repost signs");
        assert!(rp.tags().contains(&expected_ns));
        assert!(rp.tags().contains(&expected_label));

        let hl = sign_highlight(
            &key,
            1_700_000_004,
            "Highlighted text",
            &HighlightDraft::default(),
            disclosure,
        )
        .expect("highlight signs");
        assert!(hl.tags().contains(&expected_ns));
        assert!(hl.tags().contains(&expected_label));
    }

    #[test]
    fn sign_nip34_git_signs_valid_kinds_and_rejects_disallowed_or_oversized() {
        let key = SecretKey::from_bytes(&[19u8; 32]).expect("valid test key");
        let announcement = sign_nip34_git(
            &key,
            GIT_REPO_ANNOUNCEMENT_KIND,
            1_700_000_000,
            vec![
                vec!["d".to_string(), "zed-kask".to_string()],
                vec![
                    "clone".to_string(),
                    "https://github.com/org/zed-kask.git".to_string(),
                ],
            ],
            "",
        )
        .expect("30617 signs");
        assert_eq!(announcement.kind(), GIT_REPO_ANNOUNCEMENT_KIND);
        Event::from_json(&announcement.to_json()).expect("30617 verifies");

        let issue = sign_nip34_git(
            &key,
            GIT_ISSUE_KIND,
            1_700_000_001,
            vec![vec!["a".to_string(), "30617:abc:zed-kask".to_string()]],
            "Relay routing bug",
        )
        .expect("1621 issue signs");
        assert_eq!(issue.kind(), GIT_ISSUE_KIND);
        Event::from_json(&issue.to_json()).expect("1621 verifies");

        let issue_id_hex: String = issue.id().iter().map(|b| format!("{b:02x}")).collect();
        let status = sign_nip34_git(
            &key,
            GIT_STATUS_APPLIED_KIND,
            1_700_000_002,
            vec![vec!["e".to_string(), issue_id_hex]],
            "Applied on main",
        )
        .expect("1631 status signs");
        assert_eq!(status.kind(), GIT_STATUS_APPLIED_KIND);
        Event::from_json(&status.to_json()).expect("1631 verifies");

        assert!(matches!(
            sign_nip34_git(
                &key,
                GIT_STATUS_CLOSED_KIND,
                1_700_000_003,
                vec![],
                "missing e"
            ),
            Err(SignError::InvalidNip34 { .. })
        ));

        assert!(matches!(
            sign_nip34_git(&key, 4, 1_700_000_000, vec![], "dm"),
            Err(SignError::KindNotAllowed { kind: 4 })
        ));
        assert!(matches!(
            sign_nip34_git(
                &key,
                GIT_PATCH_KIND,
                1_700_000_000,
                vec![vec!["a".to_string(), "30617:abc:repo".to_string()]],
                &"x".repeat(MAX_GIT_PATCH_BYTES + 1),
            ),
            Err(SignError::InvalidNip34 { .. })
        ));
    }

    #[test]
    fn sign_relay_list_emits_verified_nip65_kind_10002() {
        let key = SecretKey::from_bytes(&[13u8; 32]).expect("valid test key");
        let ev = sign_relay_list(
            &key,
            1_700_000_000,
            &[
                "wss://nos.lol".into(),
                "wss://nostr.mom|write".into(),
                "wss://relay.damus.io|read".into(),
            ],
        )
        .expect("10002 signs");
        assert_eq!(ev.kind(), RELAY_LIST_KIND);
        Event::from_json(&ev.to_json()).expect("10002 verifies");
        assert_eq!(
            ev.tags(),
            &[
                vec!["r".to_string(), "wss://nos.lol".to_string()],
                vec![
                    "r".to_string(),
                    "wss://nostr.mom".to_string(),
                    "write".to_string()
                ],
                vec![
                    "r".to_string(),
                    "wss://relay.damus.io".to_string(),
                    "read".to_string()
                ],
            ]
        );
        assert!(matches!(
            sign_relay_list(&key, 1_700_000_000, &["ws://insecure.local".into()]),
            Err(SignError::InvalidList { .. })
        ));
        assert!(matches!(
            sign_relay_list(&key, 1_700_000_000, &["wss://nos.lol|bogus".into()]),
            Err(SignError::InvalidList { .. })
        ));
    }

    #[test]
    fn list_urls_reject_single_label_and_loopback_hosts() {
        let key = SecretKey::from_bytes(&[13u8; 32]).expect("valid test key");
        for bad in ["wss://intranet", "wss://127.0.0.1", "wss://localhost"] {
            assert!(
                matches!(
                    sign_relay_list(&key, 1_700_000_000, &[bad.to_string()]),
                    Err(SignError::InvalidList { .. })
                ),
                "{bad} must be refused as a relay"
            );
            assert!(
                matches!(
                    sign_dm_relays(&key, 1_700_000_000, &[bad.to_string()]),
                    Err(SignError::InvalidList { .. })
                ),
                "{bad} must be refused as a DM relay"
            );
        }
        assert!(matches!(
            sign_nutzap_info(
                &key,
                1_700_000_000,
                &["wss://nos.lol".into()],
                &["https://intranet".into()],
                &format!("02{}", "a".repeat(64)),
            ),
            Err(SignError::InvalidList { .. })
        ));
        assert!(
            sign_relay_list(&key, 1_700_000_000, &["wss://nos.lol".into()]).is_ok(),
            "a public relay is admitted"
        );
    }

    #[test]
    fn sign_relay_list_merges_duplicate_url_roles_into_one_tag() {
        let key = SecretKey::from_bytes(&[13u8; 32]).expect("valid test key");

        // read + write for the same URL is one unmarked read+write entry.
        let ev = sign_relay_list(
            &key,
            1_700_000_000,
            &[
                "wss://relay.example|read".into(),
                "wss://relay.example|write".into(),
            ],
        )
        .expect("10002 signs");
        assert_eq!(
            ev.tags(),
            &[vec!["r".to_string(), "wss://relay.example".to_string()]]
        );

        // Identical duplicates stay idempotent.
        let ev = sign_relay_list(
            &key,
            1_700_000_000,
            &[
                "wss://relay.example|read".into(),
                "wss://relay.example|read".into(),
            ],
        )
        .expect("10002 signs");
        assert_eq!(
            ev.tags(),
            &[vec![
                "r".to_string(),
                "wss://relay.example".to_string(),
                "read".to_string()
            ]]
        );

        // An unmarked (read+write) entry absorbs a later single-role marker,
        // and URL matching is case-insensitive.
        let ev = sign_relay_list(
            &key,
            1_700_000_000,
            &[
                "wss://Relay.Example".into(),
                "wss://relay.example|write".into(),
            ],
        )
        .expect("10002 signs");
        assert_eq!(
            ev.tags(),
            &[vec!["r".to_string(), "wss://Relay.Example".to_string()]]
        );

        // Scheme and host are case-insensitive, but path case is not: two
        // distinct endpoints must not merge.
        let ev = sign_relay_list(
            &key,
            1_700_000_000,
            &[
                "wss://relay.example/Inbox|read".into(),
                "wss://relay.example/inbox|write".into(),
            ],
        )
        .expect("10002 signs");
        assert_eq!(
            ev.tags(),
            &[
                vec![
                    "r".to_string(),
                    "wss://relay.example/Inbox".to_string(),
                    "read".to_string()
                ],
                vec![
                    "r".to_string(),
                    "wss://relay.example/inbox".to_string(),
                    "write".to_string()
                ],
            ]
        );
    }

    #[test]
    fn sign_dm_relays_and_nutzap_info_emit_verified_kinds_10050_and_10019() {
        let key = SecretKey::from_bytes(&[11u8; 32]).expect("valid test key");
        let dm = sign_dm_relays(
            &key,
            1_700_000_000,
            &["wss://nos.lol".into(), "wss://nostr.mom".into()],
        )
        .expect("10050 signs");
        assert_eq!(dm.kind(), DM_RELAYS_KIND);
        Event::from_json(&dm.to_json()).expect("10050 verifies");
        assert_eq!(
            dm.tags(),
            &[
                vec!["relay".to_string(), "wss://nos.lol".to_string()],
                vec!["relay".to_string(), "wss://nostr.mom".to_string()],
            ]
        );

        let p2pk = format!("02{}", "cc".repeat(32));
        // Bare 64-hex x-only key must be refused per NIP-61.
        assert!(matches!(
            sign_nutzap_info(
                &key,
                1_700_000_000,
                &["wss://nos.lol".into()],
                &["https://mint.example.com".into()],
                &"cc".repeat(32),
            ),
            Err(SignError::InvalidList { .. })
        ));

        let nz = sign_nutzap_info(
            &key,
            1_700_000_000,
            &["wss://nos.lol".into()],
            &["https://mint.example.com".into()],
            &p2pk,
        )
        .expect("10019 signs");
        assert_eq!(nz.kind(), NUTZAP_INFO_KIND);
        Event::from_json(&nz.to_json()).expect("10019 verifies");
        assert!(
            nz.tags()
                .iter()
                .any(|t| t == &["mint", "https://mint.example.com"])
        );
        assert!(nz.tags().iter().any(|t| t == &["pubkey", p2pk.as_str()]));
        let parsed = hkask_nostr_core::parse_nutzap_info_tags(
            &hex::encode(nz.pubkey()),
            nz.kind(),
            nz.tags(),
        )
        .expect("signed 10019 round-trips through hkask_nostr_core");
        assert_eq!(parsed.p2pk_pubkey, p2pk);
    }

    #[test]
    fn blossom_upload_auth_signs_scoped_kind_24242_event_and_rejects_unscoped_inputs() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let sha = "b1674191a88ec5cdd733e4240a81803105dc412d6c6708d53ab94fc248f4f553".to_string();
        let event = sign_blossom_upload_auth(
            &key,
            1_700_000_000,
            1_700_000_300,
            &["blossom.example.com".to_string()],
            std::slice::from_ref(&sha),
        )
        .expect("scoped BUD-11 auth signs");
        assert_eq!(event.kind(), BLOSSOM_AUTH_KIND);
        assert_eq!(event.content(), "Upload media blob");
        assert_eq!(
            event.tags(),
            &[
                vec!["t".to_string(), "upload".to_string()],
                vec!["server".to_string(), "blossom.example.com".to_string()],
                vec!["expiration".to_string(), "1700000300".to_string()],
                vec!["x".to_string(), sha.clone()],
            ]
        );
        Event::from_json(&event.to_json()).expect("round-trip verifies");

        assert!(matches!(
            sign_blossom_upload_auth(
                &key,
                100,
                100,
                &["blossom.example.com".into()],
                std::slice::from_ref(&sha)
            ),
            Err(SignError::InvalidBlossomAuth { .. })
        ));
        assert!(matches!(
            sign_blossom_upload_auth(&key, 100, 200, &[], std::slice::from_ref(&sha)),
            Err(SignError::InvalidBlossomAuth { .. })
        ));
        assert!(matches!(
            sign_blossom_upload_auth(
                &key,
                100,
                200,
                &["https://blossom.example.com".into()],
                &[sha]
            ),
            Err(SignError::InvalidBlossomAuth { .. })
        ));
    }

    #[test]
    fn sign_deletion_emits_verified_nip09_kind_5_and_rejects_empty_targets() {
        let key = SecretKey::from_nsec(NIP19_NSEC).expect("published nsec parses");
        let target = "ab".repeat(32);
        let event = sign_deletion(
            &key,
            1_700_000_200,
            std::slice::from_ref(&target),
            Some(NOTE_KIND),
            "published by accident",
        )
        .expect("NIP-09 deletion signs");
        assert_eq!(event.kind(), DELETION_KIND);
        assert_eq!(event.content(), "published by accident");
        assert_eq!(
            event.tags(),
            &[
                vec!["e".to_string(), target],
                vec!["k".to_string(), "1".to_string()],
            ]
        );
        Event::from_json(&event.to_json()).expect("round-trip verifies");

        assert!(matches!(
            sign_deletion(&key, 1_700_000_200, &[], Some(NOTE_KIND), ""),
            Err(SignError::InvalidDeletion { .. })
        ));
        assert!(matches!(
            sign_deletion(&key, 1_700_000_200, &["not-hex".to_string()], None, ""),
            Err(SignError::InvalidDeletion { .. })
        ));
    }
}
