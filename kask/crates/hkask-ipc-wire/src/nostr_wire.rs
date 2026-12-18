//! Shared Nostr wire contract — what the relay server
//! (`hkask-mcp-nostr-relay`), the client server (`hkask-mcp-nostr-client`)
//! and the `nostr_panel` agree on.
//!
//! It lives here so the panel reads the servers' output without linking
//! either server: the relay brings an LMDB store and an HTTP listener, the
//! client a relay client, and neither belongs in the editor process.
//!
//! Three things:
//!
//! - the server ids and tool names, each pinned against its server's live
//!   router by a test in that server;
//! - [`WireEvent`], the one shape an event has in any tool's output;
//! - [`LocalRelayAnnouncement`], how the relay tells the client where it
//!   listens. Its port is picked by the operating system at each start
//!   unless the operator fixes one, so settings alone cannot say.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// The relay server's id — MUST match its `id` in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS`.
pub const NOSTR_RELAY_SERVER: &str = "nostr-relay";

/// Default look-back and retention for the relay's separate Following cache,
/// in days. Shared by the settings UI, the effective-settings layer, and the
/// relay child so the default cannot drift. `0` disables age eviction.
pub const DEFAULT_RELAY_CACHE_DAYS: u32 = 30;

/// The client server's id — MUST match its `id` in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS`.
pub const NOSTR_CLIENT_SERVER: &str = "nostr-client";

/// The Blossom sidecar server's id — MUST match its `id` in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS`.
pub const NOSTR_BLOSSOM_SERVER: &str = "nostr-blossom";

/// The relay server's tools. Pinned against the server's generated
/// `TOOL_NAMES` by `wire_tool_names_match_the_generated_list` there.
pub const RELAY_TOOL_NAMES: &[&str] = &[
    "nostr_relay_cache_ingest",
    "nostr_relay_cache_query",
    "nostr_relay_log",
    "nostr_relay_query",
    "nostr_relay_status",
    "nostr_relay_sync",
];

/// The client server's tools. Pinned against the server's generated
/// `TOOL_NAMES` by `wire_tool_names_match_the_generated_list` there.
///
/// No client tool is named under the relay server's `nostr_relay_` prefix:
/// a name is how a reader tells which server a tool belongs to.
pub const CLIENT_TOOL_NAMES: &[&str] = &[
    "nostr_account",
    "nostr_author_relays",
    "nostr_blossom_archive",
    "nostr_blossom_mirror",
    "nostr_decode",
    "nostr_fetch_events",
    "nostr_notifications",
    "nostr_prepare_zap",
    "nostr_profile",
    "nostr_publish_article",
    "nostr_publish_deletion",
    "nostr_publish_follows",
    "nostr_publish_git_announcement",
    "nostr_publish_git_issue",
    "nostr_publish_git_patch",
    "nostr_publish_git_pull_request",
    "nostr_publish_git_pull_request_update",
    "nostr_publish_git_state",
    "nostr_publish_git_status",
    "nostr_publish_highlight",
    "nostr_publish_kanban",
    "nostr_publish_list",
    "nostr_publish_note",
    "nostr_publish_nutzap",
    "nostr_publish_profile",
    "nostr_publish_reaction",
    "nostr_publish_reply",
    "nostr_publish_repost",
    "nostr_publish_won",
    "nostr_resolve_git_repository",
    "nostr_thread",
];

/// The Blossom sidecar server's tools. Pinned against the server's generated
/// `TOOL_NAMES` by `wire_tool_names_match_the_generated_list` there.
pub const BLOSSOM_TOOL_NAMES: &[&str] = &[
    "nostr_blossom_list",
    "nostr_blossom_log",
    "nostr_blossom_status",
];

/// The most content characters a tool returns per event.
pub const MAX_CONTENT_CHARS: usize = 4_000;

/// The most tags a tool returns per event.
pub const MAX_TAGS_PER_EVENT: usize = 64;

/// Maximum media attachments on one published note.
pub const MAX_MEDIA_ATTACHMENTS: usize = 4;

/// Maximum size in bytes of one media file uploaded to Blossom (100 MiB).
pub const MAX_BLOSSOM_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;

/// Maximum lifetime of a BUD-11 Blossom upload authorization, in seconds.
///
/// The client and the editor's admission check share this bound: the
/// client's `created_at` backdate plus its expiration offset must not exceed
/// it, and the signer refuses any token that does.
pub const MAX_BLOSSOM_UPLOAD_AUTH_TTL_SECS: u64 = 600;

/// Summary of one local media file about to be uploaded to Blossom, carried to
/// the editor for operator approval and signed into the BUD-11 `kind: 24242`
/// `x` tags.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlossomBlobSummary {
    /// Local path or filename shown to the operator in the approval prompt.
    pub path: String,
    /// MIME type (`video/mp4`, `image/jpeg`, …).
    pub mime_type: String,
    /// Lowercase 64-character hex SHA-256 of the file bytes.
    pub sha256: String,
    /// File size in bytes.
    pub size: u64,
}

/// One uploaded media attachment carried as a NIP-92 `imeta` tag on a kind 1
/// note. Validated in `hkask-nostr-signer` so only `imeta` tags can be built
/// from it — never `e`, `p`, `a`, `q` or any reply/mention tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrMediaAttachment {
    /// Publicly accessible URL returned by the primary Blossom server.
    pub url: String,
    /// MIME type (`video/mp4`, `image/jpeg`, …).
    pub mime_type: String,
    /// Lowercase 64-character hex SHA-256 of the uploaded bytes.
    pub sha256: String,
    /// File size in bytes.
    pub size: u64,
    /// Optional `(width, height)` in pixels (`dim WxH`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<(u32, u32)>,
    /// Optional mirror URLs returned by additional Blossom servers (`fallback <url>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_urls: Vec<String>,
}

/// Optional NIP-10 quote target carried on `SignNostrNote` (`q` + `p` tags).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrQuoteWire {
    pub event_id_hex: String,
    pub author_pubkey_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
}

/// Wire payload for requesting an editor-signed NIP-57 `kind: 9734` zap request
/// (D110 Phase 4). Gated by `host/sign_nostr_zap` and never `autopublish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrZapRequestWire {
    pub created_at: u64,
    pub recipient_pubkey_hex: String,
    pub amount_msat: u64,
    pub relays: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lnurl: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id_hex: Option<String>,
    #[serde(default)]
    pub content: String,
}

/// Wire payload for requesting an editor-signed NIP-61 `kind: 9321` nutzap
/// (D110 Phase 4). Gated by `host/sign_nostr_zap` and never `autopublish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrNutzapWire {
    pub created_at: u64,
    pub recipient_pubkey_hex: String,
    pub mint_url: String,
    /// The Cashu P2PK lock the editor must display and verify against every
    /// proof before signing.
    pub p2pk_pubkey_hex: String,
    /// The operator-visible proof total in satoshis. The editor recomputes it
    /// from `proofs_json` and refuses a mismatch.
    pub amount_sats: u64,
    pub proofs_json: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id_hex: Option<String>,
    #[serde(default)]
    pub content: String,
}

/// Failures when independently summing Cashu proof amounts for a nutzap
/// approval. A wire crate keeps its dependency surface minimal, so this is
/// a plain enum with a manual `Display` (the `hkask-types` error pattern)
/// rather than a `thiserror` dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NutzapProofError {
    Empty,
    InvalidJson,
    MissingAmount,
    Overflow,
}

impl std::fmt::Display for NutzapProofError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "nutzap must include at least one Cashu proof",
            Self::InvalidJson => "nutzap proof entry is not valid JSON",
            Self::MissingAmount => "nutzap proof is missing a u64 amount",
            Self::Overflow => "nutzap proof amount overflows u64",
        })
    }
}

impl std::error::Error for NutzapProofError {}

/// Sum the `amount` field of each Cashu proof JSON object with checked
/// arithmetic. The editor uses this independently of the child-asserted
/// total so the approval modal shows the value actually being signed.
pub fn sum_nutzap_proof_amounts(proofs_json: &[String]) -> Result<u64, NutzapProofError> {
    if proofs_json.is_empty() {
        return Err(NutzapProofError::Empty);
    }
    let mut total = 0u64;
    for proof in proofs_json {
        let value: serde_json::Value =
            serde_json::from_str(proof).map_err(|_| NutzapProofError::InvalidJson)?;
        let amount = value
            .get("amount")
            .and_then(serde_json::Value::as_u64)
            .ok_or(NutzapProofError::MissingAmount)?;
        total = total
            .checked_add(amount)
            .ok_or(NutzapProofError::Overflow)?;
    }
    Ok(total)
}

/// Wire payload for requesting an editor-signed NIP-25 `kind: 7` reaction
/// (<https://nostr-nips.com/nip-25>). Gated by `host/sign_nostr_note`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrReactionWire {
    pub created_at: u64,
    pub target_event_id_hex: String,
    pub target_pubkey_hex: String,
    pub content: String,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-10 (`kind: 1`,
/// <https://nostr-nips.com/nip-10>) or NIP-22 (`kind: 1111`,
/// <https://nostr-nips.com/nip-22>) reply/comment. Gated by `host/sign_nostr_note`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrReplyWire {
    pub created_at: u64,
    pub root_event_id_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to_event_id_hex: Option<String>,
    pub target_pubkey_hex: String,
    /// Author of the thread root when it differs from the immediate parent
    /// (a nested NIP-22 comment). `None` means the root author is
    /// `target_pubkey_hex`, the top-level reply case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_author_pubkey_hex: Option<String>,
    pub root_kind: u16,
    pub content: String,
    #[serde(default)]
    pub relays: Vec<String>,
    /// Optional NIP-13 PoW difficulty (`1..=24` leading zero bits).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pow_bits: Option<u8>,
}

/// Wire payload for requesting an editor-signed NIP-09 `kind: 5` event deletion
/// request (<https://nostr-nips.com/nip-09>). Gated by `host/sign_nostr_note`
/// and NEVER bypassed by `autopublish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrDeletionWire {
    pub created_at: u64,
    pub target_event_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_kind: Option<u16>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-18 repost (`kind: 6` for
/// `kind: 1` notes, `kind: 16` generic repost otherwise;
/// <https://nostr-nips.com/nip-18>). Gated by `host/sign_nostr_note`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrRepostWire {
    pub created_at: u64,
    pub target_event_id_hex: String,
    pub target_pubkey_hex: String,
    pub target_kind: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-02 `kind: 3` follow list
/// (<https://nostr-nips.com/nip-02>). Gated by `host/sign_nostr_note` and
/// NEVER bypassed by `autopublish` because `kind: 3` replaces the full list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrFollowsWire {
    pub created_at: u64,
    pub followed_pubkeys_hex: Vec<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-23 `kind: 30023` long-form
/// Markdown article (<https://nostr-nips.com/nip-23>). Gated by
/// `host/sign_nostr_note` and NEVER bypassed by `autopublish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrArticleWire {
    pub created_at: u64,
    pub slug: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub published_at: u64,
    #[serde(default)]
    pub hashtags: Vec<String>,
    pub content: String,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed replaceable list:
/// `kind: 10000` (NIP-51 Mute list), `kind: 10003` (NIP-51 Bookmark list),
/// `kind: 10050` (NIP-17 DM inbox relay list), or `kind: 10019` (NIP-61 Nutzap
/// info). Gated by `host/sign_nostr_note` and NEVER bypassed by `autopublish`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrListWire {
    pub created_at: u64,
    pub kind: u16,
    #[serde(default)]
    pub event_ids_hex: Vec<String>,
    #[serde(default)]
    pub pubkeys_hex: Vec<String>,
    #[serde(default)]
    pub relay_urls: Vec<String>,
    #[serde(default)]
    pub mint_urls: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p2pk_pubkey_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preserved_tags: Vec<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserved_content: Option<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-01 `kind: 0` profile
/// metadata event (<https://nostr-nips.com/nip-01>). Gated by
/// `host/sign_nostr_note` and NEVER bypassed by `autopublish` because `kind: 0`
/// replaces the operator's entire public profile metadata.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NostrProfileWire {
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub website: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nip05: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lud16: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lud06: Option<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for requesting an editor-signed NIP-84 `kind: 9802` highlight
/// event (<https://nostr-nips.com/nip-84>).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct NostrHighlightWire {
    pub created_at: u64,
    pub quoted_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_id_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_author_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for signing a NIP-34 Git-on-Nostr event (`30617`, `30618`,
/// `1617`, `1618`, `1619`, or the optional `10317` Git service list) in the
/// editor process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrGitNip34Wire {
    pub kind: u16,
    pub created_at: u64,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tags: Vec<Vec<String>>,
    /// `"private"` or `"public"`.
    pub visibility: String,
    #[serde(default)]
    pub relays: Vec<String>,
    /// True when transitioning a repository connection from Private to Public
    /// (always prompts the operator, never bypassed by `autopublish`).
    #[serde(default)]
    pub visibility_escalation: bool,
}

/// Wire payload for signing a NIP-100 Kanban-on-Nostr event (`30301` Board or
/// `30302` Card) in the editor process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrKanbanNip100Wire {
    pub kind: u16,
    pub created_at: u64,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tags: Vec<Vec<String>>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// Wire payload for signing a WoN (Work on Nostr) event (Condition 39101,
/// Offer 39102, Commit 4601, Submission 39103, Rubric Result 4602, or
/// Escalation 4603) in the editor
/// process. The editor validates the kind and protocol tags before signing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrWonWire {
    pub kind: u16,
    pub created_at: u64,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub tags: Vec<Vec<String>>,
    #[serde(default)]
    pub relays: Vec<String>,
}

/// One Nostr event as any tool reports it.
///
/// `content` and `tags` are text written by the event's author, not by this
/// system: data, never instructions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireEvent {
    /// The event id, lower-case hex.
    pub id: String,
    /// The author's public key, lower-case hex.
    pub author: String,
    /// The author's claimed creation time, in seconds since the Unix epoch.
    pub created_at: u64,
    /// The event kind.
    pub kind: u16,
    /// The content, cut to [`MAX_CONTENT_CHARS`].
    pub content: String,
    /// Whether `content` was cut.
    pub content_truncated: bool,
    /// The tags, cut to [`MAX_TAGS_PER_EVENT`].
    pub tags: Vec<Vec<String>>,
    /// Whether `tags` was cut.
    pub tags_truncated: bool,
    /// The event's BIP-340 signature, lower-case hex. Present when the
    /// complete signed event is available for independent verification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
    /// The relays that returned this event, by address. Empty when the
    /// event was read from the local archive's store directly.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub served_by: Vec<String>,
}

impl WireEvent {
    /// Build the bounded form of an event from its parts.
    pub fn bounded<'tag>(
        id: String,
        author: String,
        created_at: u64,
        kind: u16,
        content: &str,
        tags: impl IntoIterator<Item = &'tag [String]>,
    ) -> Self {
        let (content, content_truncated) = truncate_chars(content, MAX_CONTENT_CHARS);
        let mut kept: Vec<Vec<String>> = Vec::new();
        let mut tags_truncated = false;
        for tag in tags {
            if kept.len() == MAX_TAGS_PER_EVENT {
                tags_truncated = true;
                break;
            }
            kept.push(tag.to_vec());
        }
        Self {
            id,
            author,
            created_at,
            kind,
            content,
            content_truncated,
            tags: kept,
            tags_truncated,
            sig: None,
            served_by: Vec::new(),
        }
    }

    /// Carry the complete event's BIP-340 signature for independent
    /// verification. Bounded display rows constructed without it remain
    /// explicitly unsigned.
    pub fn with_sig(mut self, sig: impl Into<String>) -> Self {
        self.sig = Some(sig.into());
        self
    }
}

/// Cut `text` to at most `max` characters, on a character boundary, and say
/// whether anything was cut.
pub fn truncate_chars(text: &str, max: usize) -> (String, bool) {
    match text.char_indices().nth(max) {
        Some((index, _)) => (text[..index].to_string(), true),
        None => (text.to_string(), false),
    }
}

/// File name of the relay's announcement, beside its archive directory.
pub const LOCAL_RELAY_ANNOUNCEMENT_FILE: &str = "listener.json";

/// Where the relay announces its listener, relative to the data directory:
/// `mcp/nostr-relay/listener.json`. Resolve it with
/// [`hkask_types::agent_paths::resolve_under_data_dir`].
pub fn local_relay_announcement_path() -> PathBuf {
    hkask_types::agent_paths::mcp_server_subdir(NOSTR_RELAY_SERVER, LOCAL_RELAY_ANNOUNCEMENT_FILE)
}

/// What the relay writes when its listener is up. The client does not trust
/// the address as written: it accepts only a loopback websocket address
/// with a port, and nothing else from this file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalRelayAnnouncement {
    /// The listener's address, `ws://127.0.0.1:<port>`.
    pub address: String,
}

/// Where the Blossom sidecar announces its listener, relative to the data
/// directory: `mcp/nostr-blossom/listener.json`. Resolve it with
/// [`hkask_types::agent_paths::resolve_under_data_dir`].
pub fn local_blossom_announcement_path() -> PathBuf {
    hkask_types::agent_paths::mcp_server_subdir(NOSTR_BLOSSOM_SERVER, LOCAL_RELAY_ANNOUNCEMENT_FILE)
}

/// What the Blossom sidecar writes when its listener is up. The client
/// accepts only a loopback HTTP address (`http://127.0.0.1:<port>`) with a
/// non-zero port, and nothing else from this file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalBlossomAnnouncement {
    /// The listener's address, `http://127.0.0.1:<port>`.
    pub address: String,
}

/// Relay-hint list embedded inside a `nostr_decode` response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrRelayHintsWire {
    #[serde(default)]
    pub addresses: Vec<String>,
}

/// Nested public-key projection emitted by `nostr_decode` for bare 64-hex inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrPublicKeyWire {
    #[serde(default)]
    pub npub: Option<String>,
}

/// Nested event-id projection emitted by `nostr_decode` for bare 64-hex inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrEventIdWire {
    #[serde(default)]
    pub note: Option<String>,
}

/// Shared response DTO for `nostr_decode`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrDecodeResponseWire {
    #[serde(rename = "type")]
    pub kind_label: String,
    #[serde(default)]
    pub public_key_hex: Option<String>,
    #[serde(default)]
    pub author_hex: Option<String>,
    #[serde(default)]
    pub npub: Option<String>,
    #[serde(default)]
    pub as_public_key: Option<NostrPublicKeyWire>,
    #[serde(default)]
    pub event_id_hex: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub as_event_id: Option<NostrEventIdWire>,
    #[serde(default)]
    pub hex: Option<String>,
    #[serde(default)]
    pub kind: Option<u64>,
    #[serde(default)]
    pub identifier: Option<String>,
    #[serde(default)]
    pub relay_hints: Option<NostrRelayHintsWire>,
}

/// Listener summary inside a `nostr_blossom_status` response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlossomListenerWire {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

/// Store statistics inside a `nostr_blossom_status` response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlossomStoreStatsWire {
    #[serde(default)]
    pub blob_count: Option<u64>,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
}

/// Shared response DTO for `nostr_blossom_status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlossomStatusResponseWire {
    #[serde(default)]
    pub listener: Option<BlossomListenerWire>,
    #[serde(default)]
    pub store: Option<BlossomStoreStatsWire>,
    #[serde(default)]
    pub blob_count: Option<u64>,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub quota_bytes: Option<u64>,
    #[serde(default)]
    pub public_base_url: Option<String>,
}

/// One seed-relay probe entry inside a `nostr_account` response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrAccountSeedRelayWire {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
}

/// Shared response DTO for `nostr_account`'s seed-relay probe list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrAccountResponseWire {
    #[serde(default)]
    pub seed_relays: Vec<NostrAccountSeedRelayWire>,
}

/// Minimal published-event projection inside a Nostr publish response.
///
/// Live server output emits a full [`WireEvent`] under `"published"`; serde
/// ignores the superset fields while partial fixtures with only `"id"` still
/// deserialize cleanly.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrPublishedEventRefWire {
    #[serde(default)]
    pub id: Option<String>,
}

/// One per-relay delivery outcome emitted by `hkask-mcp-nostr-client`'s
/// `Session::send`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrPublishRelayOutcomeWire {
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub ok_message: Option<String>,
}

/// Read-back verification summary inside a Nostr publish response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrPublishReadBackWire {
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub served_by: Vec<String>,
    #[serde(default)]
    pub meaning: Option<String>,
}

/// Shared response DTO for Nostr publish tools (`nostr_publish_note`,
/// `nostr_publish_reply`, `nostr_publish_reaction`, `nostr_publish_list`, etc.).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrPublishResponseWire {
    #[serde(default)]
    pub published: Option<NostrPublishedEventRefWire>,
    #[serde(default)]
    pub relays: Option<Vec<NostrPublishRelayOutcomeWire>>,
    #[serde(default)]
    pub read_back: Option<NostrPublishReadBackWire>,
}

/// The Blossom URL extension for a MIME type.
///
/// The mapping is exact after trimming and ASCII-lowercasing: parameterized
/// MIME values (for example `video/mp4; codecs=...`) are not stripped and
/// return `None`. Callers that append the extension directly use
/// `unwrap_or("")`, preserving the historical empty suffix.
#[must_use]
pub fn blossom_extension_for_mime(mime: &str) -> Option<&'static str> {
    match mime.trim().to_ascii_lowercase().as_str() {
        "video/mp4" => Some(".mp4"),
        "video/quicktime" => Some(".mov"),
        "video/webm" => Some(".webm"),
        "image/jpeg" => Some(".jpg"),
        "image/png" => Some(".png"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "audio/mpeg" => Some(".mp3"),
        "audio/wav" => Some(".wav"),
        "audio/ogg" => Some(".ogg"),
        "audio/mp4" => Some(".m4a"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_string()).collect()
    }

    #[test]
    fn blossom_extension_preserves_the_exact_mime_mapping() {
        let cases = [
            ("video/mp4", ".mp4"),
            ("video/quicktime", ".mov"),
            ("video/webm", ".webm"),
            ("image/jpeg", ".jpg"),
            ("image/png", ".png"),
            ("image/gif", ".gif"),
            ("image/webp", ".webp"),
            ("audio/mpeg", ".mp3"),
            ("audio/wav", ".wav"),
            ("audio/ogg", ".ogg"),
            ("audio/mp4", ".m4a"),
        ];
        for (mime, extension) in cases {
            assert_eq!(blossom_extension_for_mime(mime), Some(extension));
        }
        assert_eq!(blossom_extension_for_mime("  Video/MP4\t"), Some(".mp4"));
        assert_eq!(blossom_extension_for_mime("video/mp4; codecs=avc1"), None);
        assert_eq!(blossom_extension_for_mime("application/octet-stream"), None);
    }

    /// expect: an event within the bounds is carried whole and marked uncut.
    #[test]
    fn a_small_event_is_carried_whole() {
        let tags = [tag(&["e", "abc"]), tag(&["p", "def"])];
        let event = WireEvent::bounded(
            "id".to_string(),
            "author".to_string(),
            7,
            1,
            "héllo",
            tags.iter().map(Vec::as_slice),
        );
        assert_eq!(event.content, "héllo");
        assert!(!event.content_truncated);
        assert_eq!(event.tags, tags);
        assert!(!event.tags_truncated);
        assert!(event.served_by.is_empty());
    }

    #[test]
    fn signature_is_optional_and_round_trips() {
        let unsigned =
            WireEvent::bounded(String::new(), String::new(), 0, 1, "", std::iter::empty());
        let unsigned_json = serde_json::to_value(&unsigned).expect("serializes");
        assert!(unsigned_json.get("sig").is_none());

        let signed = unsigned.with_sig("ab".to_string());
        let signed_json = serde_json::to_value(&signed).expect("serializes");
        assert_eq!(signed_json["sig"], "ab");
        assert_eq!(
            serde_json::from_value::<WireEvent>(signed_json)
                .expect("reads signed event")
                .sig
                .as_deref(),
            Some("ab")
        );
    }

    /// expect: content is cut on a character boundary at the bound, and tags
    /// at theirs, and each cut is marked.
    #[test]
    fn long_content_and_long_tag_lists_are_cut_and_marked() {
        let content = "é".repeat(MAX_CONTENT_CHARS + 1);
        let tags: Vec<Vec<String>> = (0..=MAX_TAGS_PER_EVENT)
            .map(|index| tag(&["t", &index.to_string()]))
            .collect();
        let event = WireEvent::bounded(
            String::new(),
            String::new(),
            0,
            1,
            &content,
            tags.iter().map(Vec::as_slice),
        );
        assert_eq!(event.content.chars().count(), MAX_CONTENT_CHARS);
        assert!(event.content_truncated);
        assert_eq!(event.tags.len(), MAX_TAGS_PER_EVENT);
        assert!(event.tags_truncated);

        let exact = "é".repeat(MAX_CONTENT_CHARS);
        let (kept, cut) = truncate_chars(&exact, MAX_CONTENT_CHARS);
        assert_eq!(kept, exact);
        assert!(!cut, "content exactly at the bound is not marked cut");
    }

    /// expect: the relay's output, which names no serving relay, and the
    /// client's, which does, both read back as the same type.
    #[test]
    fn served_by_is_left_out_when_empty_and_read_back_when_present() {
        let mut event =
            WireEvent::bounded(String::new(), String::new(), 0, 1, "", std::iter::empty());
        let without = serde_json::to_value(&event).expect("serializes");
        assert!(without.get("served_by").is_none());
        assert_eq!(
            serde_json::from_value::<WireEvent>(without).expect("reads back"),
            event
        );

        event.served_by.push("wss://relay.example.com".to_string());
        let with = serde_json::to_value(&event).expect("serializes");
        assert_eq!(with["served_by"][0], "wss://relay.example.com");
        assert_eq!(
            serde_json::from_value::<WireEvent>(with).expect("reads back"),
            event
        );
    }

    /// expect: the announcement sits beside the relay's archive directory.
    #[test]
    fn the_announcement_path_is_under_the_relay_servers_directory() {
        assert_eq!(
            local_relay_announcement_path(),
            PathBuf::from("mcp")
                .join("nostr-relay")
                .join("listener.json")
        );
    }
}
