//! The Nostr panel's upper region: what the Nostr tools returned, as events.
//!
//! The concept model, pinned. Every view shows one of these and nothing
//! else:
//!
//! - **Event** — a verified NIP-01 object: id, author, claimed time, kind,
//!   tags, content, and where it came from.
//! - **Timeline** — a named query and the events it returned, newest
//!   first. It is never a ranking: the For reading/Everything switch
//!   changes which events are shown and how records collapse, never the
//!   order. The word is the operator's ruling of 2026-11-14 ("please
//!   proceed", keeping "Timeline"; core rung), recorded in
//!   `hkask-bridge-ontology`'s derived registry. The first timeline is the
//!   local relay's archive.
//! - **Conversation** — a root note and its replies in reading order, with
//!   the notes it refers to that were not found. A reply names the note it
//!   answers; the name opens that note's thread, and Back returns to the
//!   thread left behind.
//! - **Relay** — the local relay's state and its admission decisions.
//!
//! Two derived views over Event, decided by NIP-01 kind range:
//!
//! - **Note** — a regular text-bearing event, and an article (kind 30023):
//!   rendered as its text with its reference. A follows update (kind 3)
//!   renders as its own row.
//! - **Record** — a client's own state: a profile (kind 0), a replaceable
//!   (10000–19999) or an addressable (30000–39999) event. Rendered as a
//!   one-line summary from its tags, never its payload; in For reading,
//!   one author's records of one minute collapse under one exact-count
//!   row.
//!
//! The viewer renders what the Nostr tools return and hosts the panel's
//! interactive surfaces: the collapsible `kind: 1` / NIP-10 / NIP-22 note and
//! reply composer (with optional Blossom `media_paths`), inline NIP-25
//! reactions & NIP-09 deletion/unreact, NIP-18 reposts, NIP-02 follow/unfollow,
//! NIP-57 Lightning zaps & NIP-61 Cashu nutzaps, a Notifications tab, and the
//! editor-only NIP-17 DM tab. All signing stays in the editor process behind
//! operator approval.
//!
//! Three rules:
//!
//! - **Everything shown traces to a tool result.** The viewer holds no
//!   Nostr state of its own. It reads the archive through the governed
//!   tool invoker and it ingests the conversation's tool results by their
//!   shape, so it shows what the tools produced, not what the model said.
//! - **Third-party text is shown as text.** Content, tags and relay
//!   messages are drawn as plain characters, with control characters made
//!   visible. Links (`http(s)://`, Markdown `[label](url)`, and `<iframe>`
//!   embeds) are extracted into clickable link rows that name their host
//!   and open on click.
//! - **Followed authors auto-fetch; strangers stay click-to-load.** The
//!   Following feed fetches notes and articles (`kind: 1`, `kind: 30023`)
//!   from the seed relays for your kind-3 contact list, and automatically
//!   fetches their images and loads their videos into `MediaWidget`. Media
//!   from non-followed authors stays at its placeholder until clicked.

mod detail;
mod timeline;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use crate::nostr_composer::{
    AutoZapTracker, HighlightContext, PUBLISH_DELETION_TOOL, PUBLISH_FOLLOWS_TOOL,
    PUBLISH_LIST_TOOL, PUBLISH_REACTION_TOOL, PUBLISH_REPOST_TOOL, QUICK_REACTIONS, QuoteContext,
    ReplyContext, WALLET_RECEIVE_ECASH_TOOL, sanitize_untrusted_text,
};
use crate::nostr_composer_view::{NostrComposerView, NotePublished};
use crate::nostr_dm_view::NostrDmView;
use crate::nostr_relay_view::{NostrRelayView, RelaySynced};
use crate::nostr_zap_view::{NostrZapView, ZapSettled};
use acp_thread::AgentThreadEntry;
use agent_client_protocol::v2::schema::ToolCallId;
use gpui::{
    Context, DefiniteLength, Entity, EventEmitter, Focusable as _, Render, ScrollHandle,
    SharedString, Task, WeakEntity, Window, px,
};
use gpui::{ImageSource, ObjectFit, RenderImage, img};
use hkask_ipc_wire::media_wire::{MEDIA_FETCH_IMAGE_TOOL, MEDIA_SERVER, MEDIA_VIDEO_FETCH_TOOL};
use hkask_ipc_wire::nostr_wire::{NOSTR_CLIENT_SERVER, NOSTR_RELAY_SERVER};
use hkask_ipc_wire::wallet_wire::WALLET_SERVER_ID;
use hkask_media_widget::{MediaKind, MediaRef, MediaWidget, approve_gallery_media_path};
use hkask_tool_invoker::InvokeError;
use kask_bridge::KaskSettings;
use kask_bridge::nostr_dm;
use markdown::{Markdown, MarkdownElement, MarkdownFont, MarkdownStyle};
use serde_json::{Value, json};
use settings::Settings as _;
use time::{OffsetDateTime, UtcOffset};
use time_format::TimestampFormat;
use ui::{ContextMenu, Label, LabelSize, PopoverMenu, WithScrollbar as _, prelude::*};
use util::ResultExt as _;

/// The tools the viewer dispatches itself. Pinned against the servers'
/// lists by `dispatched_tools_are_the_servers_own`.
const ARCHIVE_TOOL: &str = "nostr_relay_query";
pub(crate) const STATUS_TOOL: &str = "nostr_relay_status";
pub(crate) const LOG_TOOL: &str = "nostr_relay_log";
pub(crate) const SYNC_TOOL: &str = "nostr_relay_sync";
const THREAD_TOOL: &str = "nostr_thread";
pub(crate) const FETCH_TOOL: &str = "nostr_fetch_events";
const NOTIFICATIONS_TOOL: &str = "nostr_notifications";
pub(crate) const ACCOUNT_TOOL: &str = "nostr_account";
pub(crate) const DECODE_TOOL: &str = "nostr_decode";
pub(crate) const BLOSSOM_ARCHIVE_TOOL: &str = "nostr_blossom_archive";
pub(crate) const BLOSSOM_MIRROR_TOOL: &str = "nostr_blossom_mirror";
pub(crate) const BLOSSOM_STATUS_TOOL: &str = "nostr_blossom_status";
/// A labelled click in the detail pane: the network is contacted only
/// there.
pub(crate) const PROFILE_TOOL: &str = "nostr_profile";
// The one fetch a labelled click offers: MEDIA_FETCH_IMAGE_TOOL on
// MEDIA_SERVER, both imported above. The tool name is pinned against that
// server's own generated list by `wire_tool_name_is_the_servers_own` in
// hkask-mcp-media — the same pin chain the relay and client lists carry,
// one link shorter.
use crate::nostr_event_model::*;

/// Emitted when the operator sends a Nostr event or reference into the
/// Steer co-research pane below (`NostrPanel` inserts & focuses, never auto-sends).
pub(crate) struct SendToSteer {
    pub(crate) prompt: String,
}

impl EventEmitter<SendToSteer> for NostrViewer {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewerTab {
    Timeline,
    Notifications,
    Conversation,
    Relay,
    Messages,
}

/// Decoded output of `nostr_decode` (pure local, zero network).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DecodedIdentifier {
    pub(crate) kind_label: String,
    pub(crate) public_key_hex: Option<String>,
    pub(crate) npub: Option<String>,
    pub(crate) event_id_hex: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) hex: Option<String>,
    pub(crate) event_kind: Option<u64>,
    pub(crate) identifier: Option<String>,
    pub(crate) relay_hints: Vec<String>,
}

pub(crate) fn parse_decode_result(content: &Value) -> Result<DecodedIdentifier, String> {
    let wire: hkask_ipc_wire::nostr_wire::NostrDecodeResponseWire =
        serde_json::from_value(content.clone())
            .map_err(|_| "nostr_decode returned no type field".to_string())?;
    let non_empty = |value: Option<String>| value.filter(|s| !s.is_empty());
    Ok(DecodedIdentifier {
        kind_label: wire.kind_label,
        public_key_hex: non_empty(wire.public_key_hex).or_else(|| non_empty(wire.author_hex)),
        npub: non_empty(wire.npub).or_else(|| wire.as_public_key.and_then(|v| v.npub)),
        event_id_hex: non_empty(wire.event_id_hex),
        note: non_empty(wire.note).or_else(|| wire.as_event_id.and_then(|v| v.note)),
        hex: non_empty(wire.hex),
        event_kind: wire.kind,
        identifier: non_empty(wire.identifier),
        relay_hints: wire
            .relay_hints
            .map(|hints| hints.addresses)
            .unwrap_or_default(),
    })
}

pub struct NostrViewer {
    tab: ViewerTab,
    feed: Option<Feed>,
    following_feed: Option<Feed>,
    notifications_feed: Option<Feed>,
    conversation: Option<Conversation>,
    /// The selected event's id, in the view it was selected in.
    selected: Option<String>,
    archive_request: Request,
    following_request: Request,
    notifications_request: Request,
    thread_request: Request,
    started: bool,
    /// The conversation whose tool results are ingested.
    thread: Option<WeakEntity<acp_thread::AcpThread>>,
    processed_tool_results: HashSet<ToolCallId>,
    /// The Timeline's named feed (operator ruling 2026-11-14: For reading
    /// is the default).
    timeline_filter: TimelineFilter,
    /// The record groups whose collapsed row is expanded, by author and
    /// local minute.
    expanded_records: HashSet<(String, i64)>,
    /// Reaction counts by the note they answer and the emoji each
    /// carries.
    reactions: BTreeMap<String, BTreeMap<String, u64>>,
    /// Operator's own `kind: 7` reactions keyed by `(target_event_id, emoji) -> reaction_event_id`.
    own_reactions: BTreeMap<(String, String), String>,
    /// NIP-57 `kind: 9735` zap totals `(count, total_sats)` keyed by note id.
    zap_totals: BTreeMap<String, (u64, u64)>,
    /// The reactions read hit its limit, so every count is a floor.
    reactions_clipped: bool,
    /// The reactions read's own epoch and failure, so a stale answer is
    /// not applied and a failed read is visible.
    reactions_request: Request,
    /// What the reader's own follows are, once the local reads answer.
    follows: Option<Follows>,
    /// The follows read's own epoch and failure, so a stale answer is
    /// not applied and a failed read is visible.
    follows_request: Request,
    /// Authoritative sync state for NIP-02 `kind: 3` follow list mutations.
    follows_state: ReplaceableListState,
    /// Operator's NIP-51 bookmarked event IDs (`kind: 10003`, `e` tags).
    bookmarks_state: ReplaceableListState,
    /// Non-`e`/`p` tags and encrypted private `content` preserved from the operator's `kind: 10003`.
    bookmarks_preserved: (Vec<Vec<String>>, Option<String>),
    /// Operator's NIP-51 muted author pubkeys (`kind: 10000`, `p` tags).
    mutes_state: ReplaceableListState,
    /// Non-`e`/`p` tags and encrypted private `content` preserved from the operator's `kind: 10000`.
    mutes_preserved: (Vec<Vec<String>>, Option<String>),
    /// Active type filter on the Alerts (`nostr_notifications`) tab.
    alert_filter: AlertFilter,
    /// Newest notification `created_at` seen by the operator (unread watermark).
    last_seen_alert_at: u64,
    /// Opt-in NIP-05 verification results keyed by author hex pubkey: `(verified, reason)`.
    nip05_verified: BTreeMap<String, (bool, String)>,
    /// Collapsible NIP-50 / local search bar state in Timeline.
    search_open: bool,
    search_editor: Option<Entity<editor::Editor>>,
    search_feed: Option<Feed>,
    search_request: Request,
    /// Collapsible local `nostr_decode` identifier inspector drawer.
    decode_open: bool,
    decode_editor: Option<Entity<editor::Editor>>,
    decode_result: Option<Result<DecodedIdentifier, String>>,
    decode_in_flight: bool,
    /// Latest assistant reply text from the Steer pane for one-click draft handoff.
    latest_steer_reply: Option<String>,
    /// Each note's resolved media attachment, keyed by note id.
    media_attachments: BTreeMap<String, MediaAttachment>,
    /// Each note's own blurhash decoded to a small preview, keyed by
    /// note id. Local computation on the note's own tags; nothing is
    /// fetched.
    media_previews: BTreeMap<String, Arc<RenderImage>>,
    /// Images a labelled fetch click asked for, decoded, keyed by note id.
    /// Each is a tool result: the media server's fetch returned the local
    /// path this decoded from.
    fetched_images: BTreeMap<String, Arc<RenderImage>>,
    /// Each fetched image's own request, so a stale answer is not applied
    /// and a failed fetch is visible with its retry offered.
    image_requests: BTreeMap<String, Request>,
    /// Embedded MediaWidget views for video attachments, keyed by note id.
    video_widgets: BTreeMap<String, Entity<MediaWidget>>,
    /// Cached Markdown entities for selected `kind: 30023` articles.
    article_markdowns: BTreeMap<String, Entity<Markdown>>,
    /// Embedded MediaWidget views for platform video links fetched via `video_fetch`.
    link_video_widgets: BTreeMap<String, Entity<MediaWidget>>,
    /// In-flight / failed state for `video_fetch` requests, keyed by link URL.
    link_video_requests: BTreeMap<String, Request>,
    /// Names asked for through the detail pane's labelled Look up
    /// profile: an author's name, or `None` when the profile carried no
    /// readable name. The network was asked only on the labelled click.
    profile_lookups: BTreeMap<String, Option<String>>,
    /// The threads a reply chip's jump left behind, oldest first, so
    /// Back can return to them.
    conversation_back: Vec<String>,
    timeline_scroll_handle: ScrollHandle,
    notifications_scroll_handle: ScrollHandle,
    conversation_scroll_handle: ScrollHandle,
    detail_scroll_handle: ScrollHandle,
    composer_view: Option<Entity<NostrComposerView>>,
    _composer_subscription: Option<gpui::Subscription>,
    /// Self-contained Relay / Blossom / Probe / Profile tab view.
    relay_view: Option<Entity<NostrRelayView>>,
    _relay_subscription: Option<gpui::Subscription>,
    /// Whether raw protocol metadata (hex id/author/kind/source) is expanded in `detail()`.
    detail_meta_expanded: bool,
    /// Self-contained NIP-57 Lightning zap & NIP-61 Cashu nutzap strip view.
    zap_view: Option<Entity<NostrZapView>>,
    _zap_subscription: Option<gpui::Subscription>,
    /// Event id currently sending a NIP-25 `kind: 7` reaction, plus last inline feedback.
    reaction_in_flight: Option<String>,
    reaction_feedback: Option<(String, bool, String)>,
    _reaction_task: Option<Task<()>>,
    /// Opt-in 15s auto-refresh timer over the local loopback relay only (off by default).
    auto_refresh_enabled: bool,
    _auto_refresh_task: Option<Task<()>>,
    /// Fail-closed daily budget tracker for opt-in Like (`+`) auto-zaps.
    auto_zap_tracker: AutoZapTracker,
    /// Editor-only NIP-17 encrypted DMs view (SQLCipher-backed, never in Steer/MCP).
    dm_view: Option<Entity<NostrDmView>>,
}

// ── Reading tool results ────────────────────────────────────────────

/// Text a third party wrote, made safe to draw: control characters other
/// than line breaks and tabs are shown as U+FFFD, so a note cannot hide or
/// reorder what is on screen.
pub(crate) fn display_text(text: &str) -> SharedString {
    let shown: String = text
        .chars()
        .map(|character| match character {
            '\n' | '\t' => character,
            // Controls, and the bidirectional overrides and isolates.
            c if c.is_control() => '\u{FFFD}',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' => {
                '\u{FFFD}'
            }
            c => c,
        })
        .collect();
    shown.into()
}

/// The first and last characters of a hex id or key.
pub(crate) fn short_hex(hex: &str) -> String {
    if hex.len() <= 16 || !hex.is_ascii() {
        return hex.to_string();
    }
    format!("{}…{}", &hex[..8], &hex[hex.len() - 4..])
}

/// An author's face when no picture is fetched: a color drawn from the
/// pubkey itself, so one author is always the same color. Nothing is
/// fetched — the viewer's third rule.
fn identicon_color(author: &str) -> gpui::Hsla {
    // One face per author needs two things the obvious code gets wrong:
    // a hash that separates keys differing only in repeated bytes — the
    // FNV-1a fold alone is linear in the bytes, so it gets a
    // splitmix-style finalizer — and a hue written as a fraction of a
    // turn, as `Hsla::h` defines: a degree value clamps to 1.0 and every
    // author gets the same face.
    let mut hash = author.as_bytes().iter().fold(0x811c_9dc5_u32, |acc, byte| {
        (acc ^ *byte as u32).wrapping_mul(0x0100_0193)
    });
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7feb_352d);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x846c_a68b);
    hash ^= hash >> 16;
    gpui::hsla((hash % 360) as f32 / 360.0, 0.55, 0.5, 1.0)
}

/// The avatar a row's header carries.
fn avatar(author: &str) -> impl IntoElement + use<> {
    div()
        .flex_shrink_0()
        .size(px(14.))
        .rounded_full()
        .bg(identicon_color(author))
}

/// A Unix time as UTC text. An event's time is what its author claimed;
/// the exact UTC reading and the raw seconds stay in the detail pane.
pub(crate) fn utc_text(seconds: u64) -> String {
    let Some(timestamp) = i64::try_from(seconds)
        .ok()
        .and_then(|seconds| OffsetDateTime::from_unix_timestamp(seconds).ok())
    else {
        return format!("{seconds} (not a date)");
    };
    format!(
        "{} UTC",
        time_format::format_localized_timestamp(
            timestamp,
            OffsetDateTime::now_utc(),
            UtcOffset::UTC,
            TimestampFormat::Absolute,
        )
    )
}

fn rows_at(content: &Value, key: &str) -> Option<Result<Vec<Row>, String>> {
    let list = content.get(key)?.as_array()?;
    Some(
        list.iter()
            .map(|item| serde_json::from_value::<Row>(item.clone()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("a tool returned {key} that are not events: {error}")),
    )
}

/// What a read said about itself: how each relay answered, and whether more
/// may exist.
fn remarks_of(content: &Value) -> Vec<Remark> {
    let mut remarks = Vec::new();
    if let Some(relays) = content.get("relays").and_then(Value::as_array) {
        let mut states: Vec<(String, usize)> = Vec::new();
        for relay in relays {
            let state = relay
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            match states.iter_mut().find(|(seen, _)| *seen == state) {
                Some((_, count)) => *count += 1,
                None => states.push((state, 1)),
            }
        }
        let summary = states
            .iter()
            .map(|(state, count)| format!("{count} {state}"))
            .collect::<Vec<_>>()
            .join(", ");
        remarks.push(Remark {
            text: format!("{} relays asked: {summary}", relays.len()).into(),
            caveat: content.get("every_relay_finished") == Some(&Value::Bool(false)),
        });
    }
    if content.get("more_may_exist") == Some(&Value::Bool(true)) {
        remarks.push(Remark {
            text: "More may exist than is shown.".into(),
            caveat: true,
        });
    }
    if let Some(scope) = content.get("relay_scope").and_then(Value::as_str) {
        remarks.push(Remark {
            text: display_text(scope),
            caveat: false,
        });
    }
    remarks
}

/// Read a tool's result as events, by its shape. `None` when the result is
/// not a list of events: most tool results are not.
pub(crate) fn parse_surfaced(
    content: &Value,
    origin: FeedOrigin,
) -> Option<Result<Surfaced, String>> {
    if let Some(rows) = rows_at(content, "notes") {
        return Some(rows.map(|rows| {
            Surfaced::Conversation(Conversation {
                root: content
                    .get("root")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                rows,
                missing: content
                    .get("missing")
                    .and_then(Value::as_array)
                    .map(|missing| {
                        missing
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default(),
                remarks: remarks_of(content),
            })
        }));
    }
    let (rows, name) = if let Some(rows) = rows_at(content, "notifications") {
        (rows, "Notifications")
    } else if let Some(rows) = rows_at(content, "events") {
        // Only a read of relays reports how each relay answered.
        let name = if content.get("relays").is_some() {
            "Read from relays"
        } else {
            "Local archive"
        };
        (rows, name)
    } else {
        return None;
    };
    Some(rows.map(|rows| {
        Surfaced::Feed(Feed {
            name: name.into(),
            origin,
            rows,
            remarks: remarks_of(content),
        })
    }))
}

/// A sync result that stored something, or a published note — the archive
/// on screen is stale either way, and a publish asks the local relay to
/// hold a new event.
fn archive_changed(content: &Value) -> bool {
    (content.get("fetched").is_some()
        && content.get("stored").and_then(Value::as_u64).unwrap_or(0) > 0)
        || content.get("published").is_some()
}

/// The payload of a tool call made through the invoker, or why there is
/// none.
pub(crate) fn content_of(
    tool: &str,
    outcome: Result<String, InvokeError>,
) -> Result<Value, String> {
    let text = outcome.map_err(|error| format!("{tool} failed: {}", error.message()))?;
    let content = hkask_types::tool_response::parse_tool_response(&text)
        .ok_or_else(|| format!("{tool} returned text that is not JSON"))?;
    let error = hkask_types::tool_response::parse_tool_error(&text)
        .or_else(|| hkask_types::tool_response::parse_tool_error_value(&content));
    match error {
        Some(error) => Err(format!("{tool} failed: {}", error.message)),
        None => Ok(content),
    }
}

pub(crate) fn invoke(
    server: &'static str,
    tool: &'static str,
    arguments: Value,
) -> Result<Task<Result<String, InvokeError>>, String> {
    let invoker = hkask_tool_invoker::shared_tool_invoker()
        .ok_or_else(|| hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string())?;
    Ok(invoker.invoke_tool(server, tool, arguments))
}

impl Default for NostrViewer {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SearchMode {
    Local,
    Nip50,
    Nip50Wot,
    ScopedRelay,
}

impl NostrViewer {
    pub fn new() -> Self {
        Self {
            tab: ViewerTab::Timeline,
            feed: None,
            following_feed: None,
            notifications_feed: None,
            conversation: None,
            selected: None,
            archive_request: Request::new(),
            following_request: Request::new(),
            notifications_request: Request::new(),
            thread_request: Request::new(),
            started: false,
            thread: None,
            processed_tool_results: HashSet::new(),
            timeline_filter: TimelineFilter::default(),
            expanded_records: HashSet::new(),
            reactions: BTreeMap::new(),
            own_reactions: BTreeMap::new(),
            zap_totals: BTreeMap::new(),
            reactions_clipped: false,
            reactions_request: Request::new(),
            follows: None,
            follows_request: Request::new(),
            follows_state: ReplaceableListState::Unloaded,
            bookmarks_state: ReplaceableListState::Unloaded,
            bookmarks_preserved: (Vec::new(), None),
            mutes_state: ReplaceableListState::Unloaded,
            mutes_preserved: (Vec::new(), None),
            alert_filter: AlertFilter::default(),
            last_seen_alert_at: 0,
            nip05_verified: BTreeMap::new(),
            search_open: false,
            search_editor: None,
            search_feed: None,
            search_request: Request::new(),
            decode_open: false,
            decode_editor: None,
            decode_result: None,
            decode_in_flight: false,
            latest_steer_reply: None,
            media_attachments: BTreeMap::new(),
            media_previews: BTreeMap::new(),
            fetched_images: BTreeMap::new(),
            image_requests: BTreeMap::new(),
            video_widgets: BTreeMap::new(),
            article_markdowns: BTreeMap::new(),
            link_video_widgets: BTreeMap::new(),
            link_video_requests: BTreeMap::new(),
            profile_lookups: BTreeMap::new(),
            conversation_back: Vec::new(),
            timeline_scroll_handle: ScrollHandle::new(),
            notifications_scroll_handle: ScrollHandle::new(),
            conversation_scroll_handle: ScrollHandle::new(),
            detail_scroll_handle: ScrollHandle::new(),
            composer_view: None,
            _composer_subscription: None,
            relay_view: None,
            _relay_subscription: None,
            detail_meta_expanded: false,
            zap_view: None,
            _zap_subscription: None,
            reaction_in_flight: None,
            reaction_feedback: None,
            _reaction_task: None,
            auto_refresh_enabled: false,
            _auto_refresh_task: None,
            auto_zap_tracker: AutoZapTracker::new(),
            dm_view: None,
        }
    }

    /// Load the archive the first time the panel draws.
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if !self.started {
            self.started = true;
            self.load_archive(cx);
            self.load_nip51_lists(cx);
        }
    }

    /// Load the operator's newest NIP-51 bookmark (`kind: 10003`) and mute
    /// (`kind: 10000`) lists from the local archive, falling back to seed
    /// relays whenever either list is absent locally so toggling cannot
    /// clobber a remote replaceable list.
    fn load_nip51_lists(&mut self, cx: &mut Context<Self>) {
        let Some(mine) = self.my_pubkey_hex(cx) else {
            return;
        };
        let Ok(task) = invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "authors": [mine], "kinds": [10_000, 10_003], "limit": 10 }),
        ) else {
            self.load_nip51_lists_from_relays(mine, true, true, cx);
            return;
        };
        cx.spawn(async move |this, cx| {
            let local_result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                    Some(Err(err)) => Err(err),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            let (newest_mute, newest_bookmarks) = match local_result {
                Ok(feed) => Self::extract_nip51_from_rows(&feed.rows),
                Err(_) => (None, None),
            };
            this.update(cx, |this, cx| {
                let need_mute = newest_mute.is_none();
                let need_bookmarks = newest_bookmarks.is_none();
                if let Some((_, muted, m_tags, m_content)) = newest_mute {
                    this.mutes_state = ReplaceableListState::Confirmed(muted);
                    this.mutes_preserved = (m_tags, m_content);
                } else {
                    this.mutes_state = ReplaceableListState::LoadingRelays;
                }
                if let Some((_, bookmarked, b_tags, b_content)) = newest_bookmarks {
                    this.bookmarks_state = ReplaceableListState::Confirmed(bookmarked);
                    this.bookmarks_preserved = (b_tags, b_content);
                } else {
                    this.bookmarks_state = ReplaceableListState::LoadingRelays;
                }
                if need_mute || need_bookmarks {
                    this.load_nip51_lists_from_relays(mine, need_mute, need_bookmarks, cx);
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    #[allow(clippy::type_complexity)]
    fn extract_nip51_from_rows(
        rows: &[Row],
    ) -> (
        Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)>,
        Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)>,
    ) {
        let mut newest_mute: Option<(u64, BTreeSet<String>, Vec<Vec<String>>, Option<String>)> =
            None;
        let mut newest_bookmarks: Option<(
            u64,
            BTreeSet<String>,
            Vec<Vec<String>>,
            Option<String>,
        )> = None;
        for row in rows {
            let preserved_tags = |tags: &[Vec<String>]| -> Vec<Vec<String>> {
                tags.iter()
                    .filter(|t| {
                        t.first()
                            .map(String::as_str)
                            .is_some_and(|n| !n.is_empty() && n != "e" && n != "p")
                    })
                    .cloned()
                    .collect()
            };
            let preserved_content =
                (!row.event.content.is_empty()).then(|| row.event.content.clone());
            match row.event.kind {
                10_000 => {
                    if newest_mute
                        .as_ref()
                        .is_none_or(|(at, _, _, _)| row.event.created_at >= *at)
                    {
                        newest_mute = Some((
                            row.event.created_at,
                            follows_of(&row.event),
                            preserved_tags(&row.event.tags),
                            preserved_content,
                        ));
                    }
                }
                10_003 => {
                    if newest_bookmarks
                        .as_ref()
                        .is_none_or(|(at, _, _, _)| row.event.created_at >= *at)
                    {
                        let ids = row
                            .event
                            .tags
                            .iter()
                            .filter_map(|tag| {
                                (tag.first().map(String::as_str) == Some("e"))
                                    .then(|| tag.get(1).filter(|v| !v.is_empty()).cloned())
                                    .flatten()
                            })
                            .collect();
                        newest_bookmarks = Some((
                            row.event.created_at,
                            ids,
                            preserved_tags(&row.event.tags),
                            preserved_content,
                        ));
                    }
                }
                _ => {}
            }
        }
        (newest_mute, newest_bookmarks)
    }

    fn load_nip51_lists_from_relays(
        &mut self,
        mine: String,
        need_mute: bool,
        need_bookmarks: bool,
        cx: &mut Context<Self>,
    ) {
        let mut kinds = Vec::new();
        if need_mute {
            kinds.push(10_000_u16);
            self.mutes_state = ReplaceableListState::LoadingRelays;
        }
        if need_bookmarks {
            kinds.push(10_003_u16);
            self.bookmarks_state = ReplaceableListState::LoadingRelays;
        }
        if kinds.is_empty() {
            return;
        }
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({ "authors": [mine], "kinds": kinds, "limit": 10 }),
        ) {
            Ok(task) => task,
            Err(err) => {
                if need_mute {
                    self.mutes_state = ReplaceableListState::RelayError(err.clone());
                }
                if need_bookmarks {
                    self.bookmarks_state = ReplaceableListState::RelayError(err);
                }
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(err)) => Err(err),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| {
                match result {
                    Ok(feed) => {
                        let (newest_mute, newest_bookmarks) =
                            Self::extract_nip51_from_rows(&feed.rows);
                        if need_mute {
                            this.mutes_state = match newest_mute {
                                Some((_, set, m_tags, m_content)) => {
                                    this.mutes_preserved = (m_tags, m_content);
                                    ReplaceableListState::Confirmed(set)
                                }
                                None => ReplaceableListState::ConfirmedEmpty,
                            };
                        }
                        if need_bookmarks {
                            this.bookmarks_state = match newest_bookmarks {
                                Some((_, set, b_tags, b_content)) => {
                                    this.bookmarks_preserved = (b_tags, b_content);
                                    ReplaceableListState::Confirmed(set)
                                }
                                None => ReplaceableListState::ConfirmedEmpty,
                            };
                        }
                    }
                    Err(err) => {
                        if need_mute {
                            this.mutes_state = ReplaceableListState::RelayError(err.clone());
                        }
                        if need_bookmarks {
                            this.bookmarks_state = ReplaceableListState::RelayError(err);
                        }
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn toggle_bookmark(&mut self, event_id: String, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let mut next = match self
            .bookmarks_state
            .clone_for_mutation("bookmarks (kind:10003)")
        {
            Ok(set) => set,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        let adding = if next.contains(&event_id) {
            next.remove(&event_id);
            false
        } else {
            next.insert(event_id.clone());
            true
        };
        let ids: Vec<String> = next.iter().cloned().collect();
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();
        let mut args = json!({ "kind": 10_003, "event_ids": ids });
        if !self.bookmarks_preserved.0.is_empty() {
            args["preserved_tags"] = json!(self.bookmarks_preserved.0);
        }
        if let Some(content) = &self.bookmarks_preserved.1 {
            args["preserved_content"] = json!(content);
        }
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_LIST_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            this.bookmarks_state = ReplaceableListState::Confirmed(next);
                            this.reaction_feedback = Some((
                                event_id,
                                true,
                                if adding {
                                    "Bookmarked (NIP-51 kind:10003)".to_string()
                                } else {
                                    "Removed bookmark (NIP-51 kind:10003)".to_string()
                                },
                            ));
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Bookmark update failed: no relay accepted.".to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn toggle_mute(&mut self, event_id: String, author_hex: String, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let mut next = match self
            .mutes_state
            .clone_for_mutation("mute list (kind:10000)")
        {
            Ok(set) => set,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        let muting = if next.contains(&author_hex) {
            next.remove(&author_hex);
            false
        } else {
            next.insert(author_hex.clone());
            true
        };
        let pubkeys: Vec<String> = next.iter().cloned().collect();
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();
        let mut args = json!({ "kind": 10_000, "pubkeys": pubkeys });
        if !self.mutes_preserved.0.is_empty() {
            args["preserved_tags"] = json!(self.mutes_preserved.0);
        }
        if let Some(content) = &self.mutes_preserved.1 {
            args["preserved_content"] = json!(content);
        }
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_LIST_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            this.mutes_state = ReplaceableListState::Confirmed(next);
                            this.reaction_feedback = Some((
                                event_id,
                                true,
                                if muting {
                                    "Muted author (NIP-51 kind:10000)".to_string()
                                } else {
                                    "Unmuted author (NIP-51 kind:10000)".to_string()
                                },
                            ));
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Mute list update failed: no relay accepted.".to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn ensure_relay_view(&mut self, cx: &mut Context<Self>) -> Entity<NostrRelayView> {
        if let Some(existing) = &self.relay_view {
            return existing.clone();
        }
        let view = cx.new(|_| NostrRelayView::new());
        let sub = cx.subscribe(&view, |this, _view, _: &RelaySynced, cx| {
            this.load_archive(cx);
            cx.notify();
        });
        self.relay_view = Some(view.clone());
        self._relay_subscription = Some(sub);
        view
    }

    fn activate_tab(&mut self, tab: ViewerTab, cx: &mut Context<Self>) {
        if self.tab != tab {
            self.tab = tab;
            self.selected = None;
        }
        if tab == ViewerTab::Relay {
            let relay_view = self.ensure_relay_view(cx);
            if !relay_view.read(cx).has_reading() {
                relay_view.update(cx, |view, cx| view.load_relay(cx));
            }
        }
        if tab == ViewerTab::Notifications {
            if self.notifications_feed.is_none() {
                self.load_notifications(cx);
            } else {
                self.mark_alerts_read();
            }
        }
        cx.notify();
    }

    /// Toggle opt-in 15s auto-refresh over the local loopback relay only.
    /// Contacts no public relay; dropping or toggling off cancels immediately.
    fn toggle_auto_refresh(&mut self, cx: &mut Context<Self>) {
        self.auto_refresh_enabled = !self.auto_refresh_enabled;
        if !self.auto_refresh_enabled {
            self._auto_refresh_task = None;
            cx.notify();
            return;
        }
        self._auto_refresh_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(15))
                    .await;
                let keep_going = this
                    .update(cx, |this, cx| {
                        if !this.auto_refresh_enabled {
                            return false;
                        }
                        match this.tab {
                            ViewerTab::Timeline
                                if this.timeline_filter != TimelineFilter::Following =>
                            {
                                this.load_archive(cx);
                            }
                            ViewerTab::Relay => {
                                let relay_view = this.ensure_relay_view(cx);
                                relay_view.update(cx, |view, cx| view.load_relay(cx));
                            }
                            _ => {}
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// Reload what the current view shows.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        match self.tab {
            ViewerTab::Relay => {
                let relay_view = self.ensure_relay_view(cx);
                relay_view.update(cx, |view, cx| view.load_relay(cx));
            }
            ViewerTab::Notifications => self.load_notifications(cx),
            ViewerTab::Messages => {
                let dm = self.ensure_dm_view(cx);
                dm.update(cx, |view, cx| view.sync_dms(cx));
            }
            ViewerTab::Timeline if self.timeline_filter == TimelineFilter::Following => {
                self.search_feed = None;
                if !matches!(self.follows, Some(Follows::Authors(_))) {
                    self.load_follows(cx);
                } else {
                    self.load_following_feed(cx);
                }
            }
            ViewerTab::Timeline | ViewerTab::Conversation => {
                self.search_feed = None;
                self.load_archive(cx);
            }
        }
    }

    // ── The archive feed ────────────────────────────────────────────

    /// Load notifications tagging the configured identity (`nostr_notifications`).
    fn load_notifications(&mut self, cx: &mut Context<Self>) {
        let epoch = self.notifications_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            NOTIFICATIONS_TOOL,
            json!({ "limit": 50 }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_notifications(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(NOTIFICATIONS_TOOL, task.await).and_then(
                    |content| match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{NOTIFICATIONS_TOOL} returned no notifications")),
                    },
                );
            this.update(cx, |this, cx| this.apply_notifications(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_notifications(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.notifications_request.finish(epoch, error) {
            return;
        }
        if let Some(feed) = feed {
            self.load_reactions(&feed, cx);
            self.notifications_feed = Some(feed);
        }
        cx.notify();
    }

    /// Read the local relay's archive. Local: the tool contacts no relay.
    pub fn load_archive(&mut self, cx: &mut Context<Self>) {
        let epoch = self.archive_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "limit": ARCHIVE_PAGE }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_archive(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                    Some(Err(error)) => Err(error),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            this.update(cx, |this, cx| this.apply_archive(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_archive(&mut self, epoch: u64, result: Result<Feed, String>, cx: &mut Context<Self>) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.archive_request.finish(epoch, error) {
            return;
        }
        // A failed load keeps the last feed on screen, under the error.
        if let Some(feed) = feed {
            self.load_reactions(&feed, cx);
            self.load_follows(cx);
            self.show_feed(feed, cx);
        }
        cx.notify();
    }

    fn show_feed(&mut self, feed: Feed, cx: &mut Context<Self>) {
        let (attachments, previews) = media_index_of(&feed.rows);
        self.media_attachments = attachments;
        self.media_previews = previews;
        // A fetched image belongs to the page that offered its click; the
        // next page re-offers its own.
        self.fetched_images.clear();
        self.image_requests.clear();
        self.video_widgets.clear();
        self.article_markdowns.clear();
        if self.tab == ViewerTab::Timeline
            && !feed
                .rows
                .iter()
                .any(|row| Some(&row.event.id) == self.selected.as_ref())
        {
            self.selected = None;
        }
        self.feed = Some(feed);
        self.auto_fetch_followed_media(cx);
    }

    /// Refresh whichever view is currently active (Conversation, Following, or
    /// Archive) after a publish, reaction, or zap.
    fn refresh_active_view(&mut self, cx: &mut Context<Self>) {
        self.load_archive(cx);
        match self.tab {
            ViewerTab::Conversation => {
                if let Some(root) = self.conversation.as_ref().map(|c| c.root.clone()) {
                    if !root.is_empty() {
                        self.read_conversation(root, cx);
                    }
                }
            }
            ViewerTab::Timeline if self.timeline_filter == TimelineFilter::Following => {
                if matches!(self.follows, Some(Follows::Authors(_))) {
                    self.load_following_feed(cx);
                }
            }
            _ => {}
        }
    }

    /// Re-load reactions and zap totals for whichever feed/conversation is visible.
    fn refresh_reactions_for_active_view(&mut self, cx: &mut Context<Self>) {
        match self.tab {
            ViewerTab::Conversation => {
                if let Some(rows) = self.conversation.as_ref().map(|c| c.rows.clone()) {
                    self.load_reactions_for_rows(&rows, true, cx);
                }
            }
            ViewerTab::Timeline if self.timeline_filter == TimelineFilter::Following => {
                if let Some(rows) = self.following_feed.as_ref().map(|f| f.rows.clone()) {
                    self.load_reactions_for_rows(&rows, true, cx);
                }
            }
            _ => {
                if let Some(rows) = self.feed.as_ref().map(|f| f.rows.clone()) {
                    self.load_reactions_for_rows(&rows, false, cx);
                }
            }
        }
    }

    fn my_pubkey_hex(&self, cx: &Context<Self>) -> Option<String> {
        nostr_dm::parse_recipient_pubkey(&KaskSettings::get_global(cx).nostr.npub)
            .ok()
            .map(|pk| pk.to_hex())
    }

    /// Read the reactions (`kind: 7`) and zap receipts (`kind: 9735`) for a
    /// Fetch NIP-25 `kind: 7` reactions and NIP-57 `kind: 9735` zap receipts
    /// referencing the displayed notes. Always queries the local archive; when
    /// `include_seed_relays` is true (Following / Conversation), also queries
    /// seed relays by `#e` event references (up to 50) so both third-party
    /// reactions and LNURL-server-signed zap receipts are returned and merged.
    fn load_reactions(&mut self, feed: &Feed, cx: &mut Context<Self>) {
        let include_seed = feed.origin != FeedOrigin::Archive;
        self.load_reactions_for_rows(&feed.rows, include_seed, cx);
    }

    fn load_reactions_for_rows(
        &mut self,
        rows: &[Row],
        include_seed_relays: bool,
        cx: &mut Context<Self>,
    ) {
        self.reactions.clear();
        self.own_reactions.clear();
        self.zap_totals.clear();
        self.reactions_clipped = false;
        let notes: Vec<String> = rows
            .iter()
            .filter(|row| kind_class(row.event.kind) == KindClass::Note)
            .map(|row| row.event.id.clone())
            .collect();
        if notes.is_empty() {
            cx.notify();
            return;
        }
        let epoch = self.reactions_request.begin();
        cx.notify();
        let local_task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "kinds": [7, 9735], "references": notes, "limit": ARCHIVE_PAGE }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_reactions(epoch, Err(error), cx),
        };

        let seed_task = if include_seed_relays {
            let ref_ids: Vec<String> = notes.iter().take(50).cloned().collect();
            invoke(
                NOSTR_CLIENT_SERVER,
                FETCH_TOOL,
                json!({ "references": ref_ids, "kinds": [7, 9735], "limit": ARCHIVE_PAGE }),
            )
            .ok()
        } else {
            None
        };

        cx.spawn(async move |this, cx| {
            let local_result =
                content_of(ARCHIVE_TOOL, local_task.await).and_then(
                    |content| match parse_surfaced(&content, FeedOrigin::Archive) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                    },
                );
            let merged = match local_result {
                Ok(mut feed) => {
                    if let Some(seed_task) = seed_task {
                        if let Ok(content) = content_of(FETCH_TOOL, seed_task.await) {
                            if let Some(Ok(Surfaced::Feed(seed_feed))) =
                                parse_surfaced(&content, FeedOrigin::Conversation)
                            {
                                let mut seen: HashSet<String> =
                                    feed.rows.iter().map(|r| r.event.id.clone()).collect();
                                for row in seed_feed.rows {
                                    if seen.insert(row.event.id.clone()) {
                                        feed.rows.push(row);
                                    }
                                }
                            }
                        }
                    }
                    Ok(feed)
                }
                Err(err) => Err(err),
            };
            this.update(cx, |this, cx| this.apply_reactions(epoch, merged, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_reactions(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.reactions_request.finish(epoch, error) {
            return;
        }
        if let Some(feed) = feed {
            let (counts, clipped) = reaction_counts(&feed.rows);
            let mine = self.my_pubkey_hex(cx);
            self.reactions = counts;
            self.own_reactions = own_reactions_from(&feed.rows, mine.as_deref());
            self.zap_totals = zap_receipt_totals(&feed.rows);
            self.reactions_clipped = clipped;
        }
        cx.notify();
    }

    /// Read the authors your own newest kind 3 names. The identity is the
    /// `kask.nostr.npub` setting — public data, read from the live
    /// settings, no dispatch; the follows list is one local archive read.
    /// No relay is contacted. A setting that is not a shape the archive
    /// accepts is refused here and never sent, so no error can repeat it.
    fn load_follows(&mut self, cx: &mut Context<Self>) {
        let identity = KaskSettings::get_global(cx).nostr.npub.trim().to_string();
        if identity.is_empty() {
            self.follows = Some(Follows::NoIdentity);
            cx.notify();
            return;
        }
        if !identity_is_sendable(&identity) {
            self.follows = Some(Follows::InvalidIdentity);
            cx.notify();
            return;
        }
        let epoch = self.follows_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_RELAY_SERVER,
            ARCHIVE_TOOL,
            json!({ "kinds": [3], "authors": [identity], "limit": 1 }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_follows(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(ARCHIVE_TOOL, task.await).and_then(|content| {
                match parse_surfaced(&content, FeedOrigin::Archive) {
                    Some(Ok(Surfaced::Feed(feed))) => Ok(match feed.rows.first() {
                        Some(row) => Follows::Authors(follows_of(&row.event)),
                        None => Follows::NoList,
                    }),
                    Some(Err(error)) => Err(error),
                    _ => Err(format!("{ARCHIVE_TOOL} returned no list of events")),
                }
            });
            this.update(cx, |this, cx| this.apply_follows(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_follows(
        &mut self,
        epoch: u64,
        result: Result<Follows, String>,
        cx: &mut Context<Self>,
    ) {
        let (follows, error) = match result {
            Ok(follows) => (Some(follows), None),
            Err(error) => (None, Some(error)),
        };
        if !self.follows_request.finish(epoch, error.clone()) {
            return;
        }
        if let Some(follows) = follows {
            match &follows {
                Follows::Authors(set) => {
                    self.follows_state = ReplaceableListState::Confirmed(set.clone());
                }
                Follows::NoList => {
                    // Do not treat local archive absence as confirmed empty;
                    // wait for seed-relay fallback before permitting mutation.
                    self.follows_state = ReplaceableListState::LoadingRelays;
                    self.load_follows_from_relays(cx);
                }
                Follows::NoIdentity | Follows::InvalidIdentity => {
                    self.follows_state = ReplaceableListState::Unloaded;
                }
            }
            self.follows = Some(follows);
            if self.timeline_filter == TimelineFilter::Following
                && matches!(self.follows, Some(Follows::Authors(_)))
            {
                self.load_following_feed(cx);
            }
            self.auto_fetch_followed_media(cx);
        } else if let Some(err) = error {
            self.follows_state = ReplaceableListState::RelayError(err);
        }
        cx.notify();
    }

    /// Fallback when the local archive has no kind 3 for the configured identity:
    /// fetch their kind 3 from the seed relays so Following works without a
    /// prior manual sync.
    fn load_follows_from_relays(&mut self, cx: &mut Context<Self>) {
        let identity = KaskSettings::get_global(cx).nostr.npub.trim().to_string();
        if identity.is_empty() || !identity_is_sendable(&identity) {
            return;
        }
        let epoch = self.follows_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({ "kinds": [3], "authors": [identity], "limit": 1 }),
        ) {
            Ok(task) => task,
            Err(error) => {
                self.follows_state = ReplaceableListState::RelayError(error.clone());
                self.follows_request.finish(epoch, Some(error));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(match feed.rows.first() {
                            Some(row) => Follows::Authors(follows_of(&row.event)),
                            None => Follows::NoList,
                        }),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| {
                let (follows, error) = match result {
                    Ok(follows) => (Some(follows), None),
                    Err(error) => (None, Some(error)),
                };
                if !this.follows_request.finish(epoch, error.clone()) {
                    return;
                }
                if let Some(follows) = follows {
                    this.follows_state = match &follows {
                        Follows::Authors(set) => ReplaceableListState::Confirmed(set.clone()),
                        Follows::NoList => ReplaceableListState::ConfirmedEmpty,
                        Follows::NoIdentity | Follows::InvalidIdentity => {
                            ReplaceableListState::Unloaded
                        }
                    };
                    this.follows = Some(follows);
                    if this.timeline_filter == TimelineFilter::Following
                        && matches!(this.follows, Some(Follows::Authors(_)))
                    {
                        this.load_following_feed(cx);
                    }
                    this.auto_fetch_followed_media(cx);
                } else if let Some(err) = error {
                    this.follows_state = ReplaceableListState::RelayError(err);
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    /// Fetch recent notes, articles (kind 30023), and profiles (kind 0) for the
    /// authors in `Follows::Authors` from the local relay and seed relays.
    pub fn load_following_feed(&mut self, cx: &mut Context<Self>) {
        let Some(Follows::Authors(authors)) = &self.follows else {
            return;
        };
        if authors.is_empty() {
            return;
        }
        let authors_vec: Vec<String> = authors.iter().take(50).cloned().collect();
        let epoch = self.following_request.begin();
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({
                "authors": authors_vec,
                "kinds": [0, 1, 30023],
                "limit": 50,
                "use_outbox": true
            }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_following_feed(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(feed))) => Ok(feed),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| this.apply_following_feed(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_following_feed(
        &mut self,
        epoch: u64,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let (feed, error) = match result {
            Ok(feed) => (Some(feed), None),
            Err(error) => (None, Some(error)),
        };
        if !self.following_request.finish(epoch, error) {
            return;
        }
        if let Some(feed) = feed {
            let (mut attachments, mut previews) = media_index_of(&feed.rows);
            self.media_attachments.append(&mut attachments);
            self.media_previews.append(&mut previews);
            self.load_reactions(&feed, cx);
            self.following_feed = Some(feed);
            self.auto_fetch_followed_media(cx);
        }
        cx.notify();
    }

    fn is_followed_author(&self, author: &str) -> bool {
        matches!(&self.follows, Some(Follows::Authors(authors)) if authors.contains(author))
    }

    fn load_video(&mut self, id: String, url: String, cx: &mut Context<Self>) {
        if self.video_widgets.contains_key(&id) {
            return;
        }
        let widget = cx.new(|cx| {
            let mut widget =
                MediaWidget::new(MediaRef::new(SharedString::from(url), MediaKind::Video), cx);
            widget.load(cx);
            widget
        });
        self.video_widgets.insert(id, widget);
        cx.notify();
    }

    fn ensure_article_markdown(&mut self, id: &str, content: &str, cx: &mut Context<Self>) {
        if self.article_markdowns.contains_key(id) {
            return;
        }
        let text = content.to_string();
        let md = cx.new(|cx| Markdown::new(text.into(), None, None, cx));
        self.article_markdowns.insert(id.to_string(), md);
    }

    fn fetch_platform_video(&mut self, url: String, cx: &mut Context<Self>) {
        let epoch = self
            .link_video_requests
            .entry(url.clone())
            .or_insert_with(Request::new)
            .begin();
        cx.notify();
        let task = match invoke(MEDIA_SERVER, MEDIA_VIDEO_FETCH_TOOL, json!({ "url": url })) {
            Ok(task) => task,
            Err(error) => return self.apply_fetched_platform_video(url, epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = async {
                let content = content_of(MEDIA_VIDEO_FETCH_TOOL, task.await)?;
                let path = content
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("{MEDIA_VIDEO_FETCH_TOOL} returned no path"))?
                    .to_string();
                approve_gallery_media_path(std::path::Path::new(&path))
                    .map_err(|error| format!("approve fetched video {path}: {error}"))?;
                Ok(path)
            }
            .await;
            this.update(cx, |this, cx| {
                this.apply_fetched_platform_video(url, epoch, result, cx)
            })
            .log_err();
        })
        .detach();
    }

    fn apply_fetched_platform_video(
        &mut self,
        url: String,
        epoch: u64,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let (path, error) = match result {
            Ok(path) => (Some(path), None),
            Err(error) => (None, Some(error)),
        };
        let Some(request) = self.link_video_requests.get_mut(&url) else {
            return;
        };
        if !request.finish(epoch, error) {
            return;
        }
        if let Some(path) = path {
            let widget = cx.new(|cx| {
                let mut widget = MediaWidget::new(
                    MediaRef::new(SharedString::from(path), MediaKind::Video),
                    cx,
                );
                widget.load(cx);
                widget
            });
            self.link_video_widgets.insert(url, widget);
        }
        cx.notify();
    }

    fn auto_fetch_followed_media(&mut self, cx: &mut Context<Self>) {
        let mut to_fetch_images = Vec::new();
        let mut to_load_videos = Vec::new();
        for feed in [self.feed.as_ref(), self.following_feed.as_ref()]
            .into_iter()
            .flatten()
        {
            for row in &feed.rows {
                if !self.is_followed_author(&row.event.author) {
                    continue;
                }
                let Some(meta) = self.media_attachments.get(&row.event.id).cloned() else {
                    continue;
                };
                match meta.kind {
                    MediaAttachmentKind::Image => {
                        if !self.fetched_images.contains_key(&row.event.id)
                            && !self.image_requests.contains_key(&row.event.id)
                        {
                            to_fetch_images.push((row.event.id.clone(), meta.url));
                        }
                    }
                    MediaAttachmentKind::Video => {
                        if !self.video_widgets.contains_key(&row.event.id) {
                            to_load_videos.push((row.event.id.clone(), meta.url));
                        }
                    }
                }
            }
        }
        for (id, url) in to_fetch_images {
            self.fetch_image(id, url, cx);
        }
        for (id, url) in to_load_videos {
            self.load_video(id, url, cx);
        }
    }

    // ── A conversation ──────────────────────────────────────────────

    /// Ask the client server for the conversation `event_id` belongs to.
    /// This contacts the local relay and the seed relays. A click made
    /// while a thread is on screen remembers that thread behind the new
    /// one, so the jump a reply chip makes can be walked back.
    fn read_conversation(&mut self, event_id: String, cx: &mut Context<Self>) {
        if let Some(left) = self.thread_left_behind(&event_id) {
            self.conversation_back.push(left);
            let excess = self
                .conversation_back
                .len()
                .saturating_sub(CONVERSATION_BACK_LIMIT);
            self.conversation_back.drain(..excess);
        }
        let epoch = self.thread_request.begin();
        self.tab = ViewerTab::Conversation;
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            THREAD_TOOL,
            json!({ "event": event_id }),
        ) {
            Ok(task) => task,
            Err(error) => return self.apply_conversation(epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(THREAD_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Conversation(conversation))) => Ok(conversation),
                        Some(Err(error)) => Err(error),
                        _ => Err(format!("{THREAD_TOOL} returned no conversation")),
                    }
                });
            this.update(cx, |this, cx| this.apply_conversation(epoch, result, cx))
                .log_err();
        })
        .detach();
    }

    fn apply_conversation(
        &mut self,
        epoch: u64,
        result: Result<Conversation, String>,
        cx: &mut Context<Self>,
    ) {
        let (conversation, error) = match result {
            Ok(conversation) => (Some(conversation), None),
            Err(error) => (None, Some(error)),
        };
        if !self.thread_request.finish(epoch, error) {
            return;
        }
        if let Some(conversation) = conversation {
            self.load_reactions_for_rows(&conversation.rows, true, cx);
            self.show_conversation(conversation);
        }
        cx.notify();
    }

    fn show_conversation(&mut self, conversation: Conversation) {
        self.selected = conversation
            .rows
            .iter()
            .find(|row| row.is_focus)
            .map(|row| row.event.id.clone());
        self.conversation = Some(conversation);
        self.tab = ViewerTab::Conversation;
    }

    /// The thread a refocus of the conversation leaves behind: only a
    /// click made while a conversation is on screen remembers anything,
    /// and never the thread asked for itself.
    fn thread_left_behind(&self, event_id: &str) -> Option<String> {
        if self.tab != ViewerTab::Conversation {
            return None;
        }
        let conversation = self.conversation.as_ref()?;
        (conversation.root != event_id).then(|| conversation.root.clone())
    }

    /// The names a view's rows know: each author's newest kind 0 in the
    /// rows, then any name a labelled profile lookup asked for. A lookup
    /// never overwrites the archive's own record.
    fn names_of(&self, rows: &[Row]) -> BTreeMap<String, AuthorProfile> {
        let mut names = names_from_rows(rows);
        for (author, name) in &self.profile_lookups {
            if let Some(name) = name {
                names
                    .entry(author.clone())
                    .or_default()
                    .name
                    .get_or_insert_with(|| name.clone());
            }
        }
        names
    }

    // ── A labelled profile lookup ──────────────────────────────────

    /// Ask the client server for this author's profile, through the
    /// governed invoker: the name that comes back is tool-traced, not the
    /// viewer's own. Nothing is written; the click is not offered again
    /// once asked.
    fn look_up_profile(&mut self, author: String, cx: &mut Context<Self>) {
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            PROFILE_TOOL,
            json!({ "authors": [&author] }),
        ) {
            Ok(task) => task,
            Err(error) => {
                log::warn!("nostr panel: {error}");
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let asked = match content_of(PROFILE_TOOL, task.await) {
                Ok(content) => profile_name_of(&content),
                Err(error) => {
                    log::warn!("nostr panel: {error}");
                    None
                }
            };
            // A tool error or a non-profile result is not a lookup: the
            // labelled click stays available for a retry.
            if let Some(name) = asked {
                this.update(cx, |this, cx| {
                    this.profile_lookups.insert(author, name);
                    cx.notify();
                })
                .log_err();
            }
        })
        .detach();
    }

    // ── A labelled image fetch ──────────────────────────────────

    /// Ask the media server to fetch this note's image, through the
    /// governed invoker: the decoded image is tool-traced, not the
    /// viewer's own. The click's label names the host; the epoch keeps a
    /// slow answer from overwriting a newer click, and a failure is shown
    /// with the click still offered.
    fn fetch_image(&mut self, id: String, url: String, cx: &mut Context<Self>) {
        let epoch = self
            .image_requests
            .entry(id.clone())
            .or_insert_with(Request::new)
            .begin();
        cx.notify();
        let task = match invoke(MEDIA_SERVER, MEDIA_FETCH_IMAGE_TOOL, json!({ "url": url })) {
            Ok(task) => task,
            Err(error) => return self.apply_fetched_image(id, epoch, Err(error), cx),
        };
        cx.spawn(async move |this, cx| {
            let result = async {
                let content = content_of(MEDIA_FETCH_IMAGE_TOOL, task.await)?;
                let path = content
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("{MEDIA_FETCH_IMAGE_TOOL} returned no path"))?
                    .to_string();
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("read the fetched image {path}: {error}"))?;
                decode_fetched_image(&bytes)
            }
            .await;
            this.update(cx, |this, cx| {
                this.apply_fetched_image(id, epoch, result, cx)
            })
            .log_err();
        })
        .detach();
    }

    /// Record one fetch's outcome: the image is shown only when it answers
    /// the latest click, and a refusal is shown with the click still
    /// offered.
    fn apply_fetched_image(
        &mut self,
        id: String,
        epoch: u64,
        result: Result<Arc<RenderImage>, String>,
        cx: &mut Context<Self>,
    ) {
        let (image, error) = match result {
            Ok(image) => (Some(image), None),
            Err(error) => (None, Some(error)),
        };
        let Some(request) = self.image_requests.get_mut(&id) else {
            return;
        };
        if !request.finish(epoch, error) {
            return;
        }
        if let Some(image) = image {
            self.fetched_images.insert(id, image);
        }
        cx.notify();
    }

    // ── The local relay ─────────────────────────────────────────────

    fn unread_alert_count(&self) -> usize {
        let Some(feed) = &self.notifications_feed else {
            return 0;
        };
        feed.rows
            .iter()
            .filter(|r| r.event.created_at > self.last_seen_alert_at)
            .count()
    }

    fn mark_alerts_read(&mut self) {
        if let Some(newest) = self
            .notifications_feed
            .as_ref()
            .and_then(|feed| feed.rows.iter().map(|r| r.event.created_at).max())
        {
            if newest > self.last_seen_alert_at {
                self.last_seen_alert_at = newest;
            }
        }
    }

    /// Explicitly verify an author's claimed NIP-05 address via
    /// `nostr_profile(verify_nip05: true)` (opt-in HTTPS `/.well-known/nostr.json`).
    fn verify_author_nip05(
        &mut self,
        event_id: String,
        author_hex: String,
        cx: &mut Context<Self>,
    ) {
        self.reaction_feedback = Some((
            event_id.clone(),
            true,
            "Verifying NIP-05 against domain /.well-known/nostr.json…".to_string(),
        ));
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            PROFILE_TOOL,
            json!({ "authors": [author_hex], "verify_nip05": true }),
        ) {
            Ok(t) => t,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(PROFILE_TOOL, task.await);
            this.update(cx, |this, cx| {
                match result {
                    Ok(content) => {
                        let nip05_obj = content
                            .get("profiles")
                            .and_then(Value::as_array)
                            .and_then(|arr| arr.first())
                            .and_then(|p| p.get("nip05"));
                        let verified = nip05_obj
                            .and_then(|n| n.get("verified"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let reason = nip05_obj
                            .and_then(|n| n.get("reason"))
                            .and_then(Value::as_str)
                            .unwrap_or("NIP-05 check returned no result")
                            .to_string();
                        this.nip05_verified
                            .insert(author_hex, (verified, reason.clone()));
                        this.reaction_feedback = Some((
                            event_id,
                            verified,
                            if verified {
                                format!("NIP-05 verified: {reason}")
                            } else {
                                format!("NIP-05 not verified: {reason}")
                            },
                        ));
                    }
                    Err(err) => {
                        this.reaction_feedback = Some((event_id, false, err));
                    }
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    /// Archive NIP-92 `imeta` media blobs referenced by one verified event
    /// into the local Blossom sidecar (`nostr_blossom_archive`).
    fn archive_event_media(&mut self, event_id: String, cx: &mut Context<Self>) {
        self.reaction_feedback = Some((
            event_id.clone(),
            true,
            "Archiving event imeta media to local Blossom sidecar…".to_string(),
        ));
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            BLOSSOM_ARCHIVE_TOOL,
            json!({ "ids": [event_id] }),
        ) {
            Ok(t) => t,
            Err(err) => {
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(BLOSSOM_ARCHIVE_TOOL, task.await);
            this.update(cx, |this, cx| {
                this.reaction_feedback = Some(match result {
                    Ok(content) => {
                        let archived = content.get("archived").and_then(Value::as_u64).unwrap_or(0);
                        (
                            event_id,
                            true,
                            format!("Archived {archived} media blob(s) to local Blossom sidecar."),
                        )
                    }
                    Err(err) => (event_id, false, err),
                });
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn ensure_decode_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<editor::Editor> {
        if let Some(existing) = &self.decode_editor {
            return existing.clone();
        }
        let ed = cx.new(|cx| {
            let mut e = editor::Editor::single_line(window, cx);
            e.set_placeholder_text(
                "Paste npub, nprofile, note, nevent, naddr, or 64-hex (local)…",
                window,
                cx,
            );
            e
        });
        self.decode_editor = Some(ed.clone());
        ed
    }

    fn run_decode(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = &self.decode_editor else {
            return;
        };
        let input = ed.read(cx).text(cx).trim().to_string();
        if input.is_empty() {
            self.decode_result = Some(Err("Paste a Nostr identifier to decode.".to_string()));
            cx.notify();
            return;
        }
        self.decode_in_flight = true;
        cx.notify();
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            DECODE_TOOL,
            json!({ "identifier": input }),
        ) {
            Ok(t) => t,
            Err(err) => {
                self.decode_in_flight = false;
                self.decode_result = Some(Err(err));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(DECODE_TOOL, task.await).and_then(|c| parse_decode_result(&c));
            this.update(cx, |this, cx| {
                this.decode_in_flight = false;
                this.decode_result = Some(result);
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn render_decode_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let editor = self.ensure_decode_editor(window, cx);
        let in_flight = self.decode_in_flight;
        let mut container = v_flex()
            .w_full()
            .px_2()
            .py_1()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(cx.theme().colors().border_variant)
            .bg(cx.theme().colors().elevated_surface_background)
            .child(
                h_flex()
                    .w_full()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .border_1()
                            .border_color(cx.theme().colors().border)
                            .bg(cx.theme().colors().editor_background)
                            .child(editor),
                    )
                    .child(
                        ui::Button::new("nostr-decode-run", if in_flight { "…" } else { "Decode" })
                            .style(ui::ButtonStyle::Filled)
                            .label_size(LabelSize::XSmall)
                            .disabled(in_flight)
                            .tooltip(ui::Tooltip::text(
                                "Decode locally via nostr_decode (contacts no relay; refuses nsec)",
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.run_decode(cx))),
                    )
                    .child(
                        ui::IconButton::new("nostr-decode-close", ui::IconName::Close)
                            .icon_size(ui::IconSize::XSmall)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.decode_open = false;
                                cx.notify();
                            })),
                    ),
            );
        if let Some(res) = self.decode_result.clone() {
            match res {
                Ok(decoded) => {
                    let mut summary_lines: Vec<String> =
                        vec![format!("Type: {}", decoded.kind_label)];
                    if let Some(hex) = &decoded.hex {
                        summary_lines.push(format!("Hex: {hex}"));
                    }
                    if let Some(pk) = &decoded.public_key_hex {
                        summary_lines.push(format!("Pubkey: {pk}"));
                    }
                    if let Some(npub) = &decoded.npub {
                        summary_lines.push(format!("npub: {npub}"));
                    }
                    if let Some(ev) = &decoded.event_id_hex {
                        summary_lines.push(format!("Event ID: {ev}"));
                    }
                    if let Some(note) = &decoded.note {
                        summary_lines.push(format!("note: {note}"));
                    }
                    if let Some(k) = decoded.event_kind {
                        let d = decoded.identifier.as_deref().unwrap_or("");
                        summary_lines.push(format!("Kind: {k} · d: {d}"));
                    }
                    if !decoded.relay_hints.is_empty() {
                        summary_lines.push(format!(
                            "Uncontacted relay hints ({}): {}",
                            decoded.relay_hints.len(),
                            decoded.relay_hints.join(", ")
                        ));
                    }
                    for line in summary_lines {
                        container = container.child(Self::line(display_text(&line), Color::Muted));
                    }
                    let copy_hex = decoded
                        .event_id_hex
                        .clone()
                        .or_else(|| decoded.public_key_hex.clone())
                        .or_else(|| decoded.hex.clone());
                    let thread_id = decoded.event_id_hex.clone().or_else(|| decoded.hex.clone());
                    container = container.child(
                        h_flex()
                            .w_full()
                            .gap_1()
                            .flex_wrap()
                            .when_some(thread_id, |row, id| {
                                row.child(
                                    ui::Button::new("nostr-decode-open-thread", "Open thread")
                                        .label_size(LabelSize::XSmall)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.decode_open = false;
                                            this.read_conversation(id.clone(), cx);
                                        })),
                                )
                            })
                            .when_some(copy_hex, |row, hex| {
                                row.child(
                                    ui::Button::new("nostr-decode-copy-hex", "Copy hex")
                                        .label_size(LabelSize::XSmall)
                                        .on_click(cx.listener(move |_, _, _, cx| {
                                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                                hex.clone(),
                                            ));
                                        })),
                                )
                            }),
                    );
                }
                Err(err) => {
                    container = container.child(Self::line(display_text(&err), Color::Error));
                }
            }
        }
        container.into_any_element()
    }

    /// Redeem an inbound NIP-61 `kind: 9321` nutzap event via `wallet_receive_ecash`.
    fn redeem_nutzap(&mut self, event_id: String, payload: NutzapPayload, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = Some((
            event_id.clone(),
            true,
            "Redeeming NIP-61 Cashu nutzap proofs…".to_string(),
        ));
        cx.notify();
        let task = match invoke(
            WALLET_SERVER_ID,
            WALLET_RECEIVE_ECASH_TOOL,
            json!({
                "mint_url": payload.mint_url,
                "proofs_json": payload.proofs_json,
                "nostr_event_id": event_id,
            }),
        ) {
            Ok(t) => t,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };
        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                this.reaction_feedback = match result {
                    Ok(raw) => {
                        let parsed = serde_json::from_str::<Value>(&raw).ok();
                        let sats = parsed.as_ref().and_then(|v| {
                            let root = v.get("content").unwrap_or(v);
                            root.get("amount_sats").and_then(Value::as_u64)
                        });
                        match sats {
                            Some(sats) if sats > 0 => Some((
                                event_id,
                                true,
                                format!("Redeemed {sats} sats from NIP-61 nutzap"),
                            )),
                            _ => Some((
                                event_id,
                                false,
                                "Nutzap redemption returned no settled sats; check wallet_transactions."
                                    .to_string(),
                            )),
                        }
                    }
                    Err(err) => Some((event_id, false, sanitize_untrusted_text(&err.to_string()))),
                };
                cx.notify();
            })
            .log_err();
        }));
    }
    // ── Tool results from the conversation below ────────────────────

    /// Show the events in the conversation's tool results. Each result is
    /// read once, in order, so the newest result is what is on screen and a
    /// redraw does not undo the operator's selection.
    pub fn ingest_thread(&mut self, thread: Entity<acp_thread::AcpThread>, cx: &mut Context<Self>) {
        if self.thread.as_ref().and_then(|weak| weak.upgrade()) != Some(thread.clone()) {
            self.processed_tool_results.clear();
        }
        self.thread = Some(thread.downgrade());
        let mut outputs = Vec::new();
        let mut latest_assistant_text: Option<String> = None;
        for entry in thread.read(cx).entries() {
            match entry {
                AgentThreadEntry::ToolCall(call) => {
                    let Some(output) = call.raw_output.as_ref() else {
                        continue; // still running
                    };
                    if self.processed_tool_results.insert(call.id.clone()) {
                        outputs.push(output.clone());
                    }
                }
                AgentThreadEntry::AssistantMessage(msg) => {
                    let md = msg.to_markdown(cx);
                    let body = md
                        .strip_prefix("## Assistant\n\n")
                        .unwrap_or(md.as_str())
                        .trim()
                        .to_string();
                    if !body.is_empty() {
                        latest_assistant_text = Some(body);
                    }
                }
                _ => {}
            }
        }
        if latest_assistant_text != self.latest_steer_reply {
            self.latest_steer_reply = latest_assistant_text.clone();
            if let Some(view) = &self.composer_view {
                view.update(cx, |view, cx| {
                    view.set_latest_steer_reply(latest_assistant_text);
                    cx.notify();
                });
            }
        }
        for output in outputs {
            self.ingest_tool_result(&output, cx);
        }
    }

    /// Show one tool result if it is a list of events or a conversation.
    pub fn ingest_tool_result(&mut self, output: &Value, cx: &mut Context<Self>) {
        let content = match output {
            Value::String(text) => match hkask_types::tool_response::parse_tool_response(text) {
                Some(content) => content,
                None => return,
            },
            value => hkask_types::tool_response::unwrap_tool_envelope(value.clone()),
        };
        if archive_changed(&content)
            && self
                .feed
                .as_ref()
                .is_none_or(|feed| feed.origin == FeedOrigin::Archive)
        {
            self.load_archive(cx);
        }
        match parse_surfaced(&content, FeedOrigin::Conversation) {
            Some(Ok(Surfaced::Feed(feed))) => {
                self.show_feed(feed, cx);
                self.tab = ViewerTab::Timeline;
                // The result on screen is the conversation's, whatever an
                // archive load still in flight returns.
                self.archive_request.begin();
                self.archive_request.state = Load::Idle;
            }
            Some(Ok(Surfaced::Conversation(conversation))) => {
                self.show_conversation(conversation);
                self.thread_request.begin();
                self.thread_request.state = Load::Idle;
            }
            Some(Err(error)) => log::warn!("nostr panel: {error}"),
            None => return,
        }
        cx.notify();
    }

    // ── Drawing ─────────────────────────────────────────────────────

    fn active_timeline_feed(&self) -> Option<&Feed> {
        if let Some(feed) = &self.search_feed {
            return Some(feed);
        }
        if self.timeline_filter == TimelineFilter::Following
            && let Some(feed) = &self.following_feed
        {
            return Some(feed);
        }
        self.feed.as_ref()
    }

    fn ensure_search_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<editor::Editor> {
        if let Some(existing) = &self.search_editor {
            return existing.clone();
        }
        let ed = cx.new(|cx| {
            let mut e = editor::Editor::single_line(window, cx);
            e.set_placeholder_text(
                "Search text (Local / NIP-50) or paste wss://relay… to browse",
                window,
                cx,
            );
            e
        });
        self.search_editor = Some(ed.clone());
        ed
    }

    fn run_scoped_relay_url(&mut self, relay_url: String, cx: &mut Context<Self>) {
        let trimmed = relay_url.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let epoch = self.search_request.begin();
        cx.notify();
        let feed_title = format!("Relay: {trimmed}");
        let task = match invoke(
            NOSTR_CLIENT_SERVER,
            FETCH_TOOL,
            json!({ "relays": [trimmed], "kinds": [1, 9802, 30023], "limit": 50 }),
        ) {
            Ok(t) => t,
            Err(err) => {
                self.search_request.finish(epoch, Some(err));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result =
                content_of(FETCH_TOOL, task.await).and_then(|content| {
                    match parse_surfaced(&content, FeedOrigin::Conversation) {
                        Some(Ok(Surfaced::Feed(mut feed))) => {
                            feed.name = feed_title.into();
                            Ok(feed)
                        }
                        Some(Err(err)) => Err(err),
                        _ => Err(format!("{FETCH_TOOL} returned no list of events")),
                    }
                });
            this.update(cx, |this, cx| {
                let (feed, err) = match result {
                    Ok(feed) => (Some(feed), None),
                    Err(err) => (None, Some(err)),
                };
                if !this.search_request.finish(epoch, err) {
                    return;
                }
                if let Some(feed) = feed {
                    this.search_feed = Some(feed);
                    this.selected = None;
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn run_search(&mut self, mode: SearchMode, cx: &mut Context<Self>) {
        let query = self
            .search_editor
            .as_ref()
            .map(|e| e.read(cx).text(cx).trim().to_string())
            .unwrap_or_default();
        if query.is_empty() {
            return;
        }
        let epoch = self.search_request.begin();
        cx.notify();
        let (server, tool, args, origin, feed_title) = match mode {
            SearchMode::Local => (
                NOSTR_RELAY_SERVER,
                ARCHIVE_TOOL,
                json!({ "search": query, "limit": 50 }),
                FeedOrigin::Archive,
                format!("Local search: \"{query}\""),
            ),
            SearchMode::Nip50 => (
                NOSTR_CLIENT_SERVER,
                FETCH_TOOL,
                json!({ "search": query, "kinds": [1, 9802, 30023], "limit": 50 }),
                FeedOrigin::Conversation,
                format!("NIP-50 search: \"{query}\""),
            ),
            SearchMode::Nip50Wot => {
                let wot_query = match self.my_pubkey_hex(cx) {
                    Some(hex) if !query.contains("observer:") => format!("{query} observer:{hex}"),
                    _ => query.clone(),
                };
                (
                    NOSTR_CLIENT_SERVER,
                    FETCH_TOOL,
                    json!({ "search": wot_query, "kinds": [1, 9802, 30023], "limit": 50 }),
                    FeedOrigin::Conversation,
                    format!("WoT search: \"{query}\""),
                )
            }
            SearchMode::ScopedRelay => {
                let relays: Vec<String> = query
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                if relays.is_empty() {
                    self.search_request.finish(epoch, None);
                    cx.notify();
                    return;
                }
                (
                    NOSTR_CLIENT_SERVER,
                    FETCH_TOOL,
                    json!({ "relays": relays, "kinds": [1, 9802, 30023], "limit": 50 }),
                    FeedOrigin::Conversation,
                    format!("Relay: {query}"),
                )
            }
        };
        let task = match invoke(server, tool, args) {
            Ok(t) => t,
            Err(err) => {
                self.search_request.finish(epoch, Some(err));
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let result = content_of(tool, task.await).and_then(|content| {
                match parse_surfaced(&content, origin) {
                    Some(Ok(Surfaced::Feed(mut feed))) => {
                        feed.name = feed_title.into();
                        Ok(feed)
                    }
                    Some(Err(err)) => Err(err),
                    _ => Err(format!("{tool} returned no list of events")),
                }
            });
            this.update(cx, |this, cx| {
                let (feed, err) = match result {
                    Ok(feed) => (Some(feed), None),
                    Err(err) => (None, Some(err)),
                };
                if !this.search_request.finish(epoch, err) {
                    return;
                }
                if let Some(feed) = feed {
                    this.search_feed = Some(feed);
                    this.selected = None;
                }
                cx.notify();
            })
            .log_err();
        })
        .detach();
    }

    fn selected_row(&self) -> Option<&Row> {
        let id = self.selected.as_ref()?;
        let rows = match self.tab {
            ViewerTab::Timeline => &self.active_timeline_feed()?.rows,
            ViewerTab::Notifications => &self.notifications_feed.as_ref()?.rows,
            ViewerTab::Conversation => &self.conversation.as_ref()?.rows,
            ViewerTab::Relay | ViewerTab::Messages => return None,
        };
        rows.iter().find(|row| &row.event.id == id)
    }

    fn tab_button(
        &self,
        tab: ViewerTab,
        label: SharedString,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.tab == tab;
        div()
            .id(SharedString::from(format!("nostr-viewer-tab-{tab:?}")))
            .px_1()
            .h_6()
            .min_w_0()
            .overflow_hidden()
            .rounded_sm()
            .map(|el| {
                if active {
                    el.bg(cx.theme().colors().element_active)
                } else {
                    el.hover(|el| el.bg(cx.theme().colors().element_hover))
                }
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .child(
                Label::new(label)
                    .size(LabelSize::Small)
                    .truncate()
                    .color(if active { Color::Default } else { Color::Muted }),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.activate_tab(tab, cx)))
    }

    /// One named-feed button in the Timeline header. Every named feed
    /// reads the same page; the switch changes what is shown, never the
    /// order.
    fn filter_button(
        &self,
        id: &'static str,
        label: &'static str,
        filter: TimelineFilter,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let active = self.timeline_filter == filter;
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .px_2()
            .h_6()
            .min_w_0()
            .overflow_hidden()
            .rounded_sm()
            .map(|el| {
                if active {
                    el.bg(cx.theme().colors().element_active)
                } else {
                    el.hover(|el| el.bg(cx.theme().colors().element_hover))
                }
            })
            .cursor_pointer()
            .flex()
            .items_center()
            .child(
                Label::new(label)
                    .size(LabelSize::Small)
                    .truncate()
                    .color(if active { Color::Default } else { Color::Muted }),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.search_feed = None;
                if this.timeline_filter != filter {
                    this.timeline_filter = filter;
                    this.selected = None;
                }
                if filter == TimelineFilter::Following
                    && this.following_feed.is_none()
                    && !matches!(this.following_request.state, Load::Loading)
                {
                    this.load_following_feed(cx);
                }
                cx.notify();
            }))
    }

    pub(crate) fn line(text: impl Into<SharedString>, color: Color) -> impl IntoElement {
        // A plain text block that wraps at the pane's width.
        div()
            .w_full()
            .min_w_0()
            .text_xs()
            .child(Label::new(text.into()).size(LabelSize::XSmall).color(color))
    }

    pub(crate) fn request_line(request: &Request, loading: &'static str) -> Option<AnyElement> {
        match &request.state {
            Load::Idle => None,
            Load::Loading => Some(Self::line(loading, Color::Muted).into_any_element()),
            Load::Failed(error) => {
                Some(Self::line(display_text(error), Color::Error).into_any_element())
            }
        }
    }

    /// A request's failure line alone: the reactions read is part of the
    /// page load, so its loading state is the archive's, and only its
    /// failure is new information.
    fn failure_line(request: &Request) -> Option<AnyElement> {
        match &request.state {
            Load::Failed(error) => {
                Some(Self::line(display_text(error), Color::Error).into_any_element())
            }
            _ => None,
        }
    }

    fn remarks(remarks: &[Remark]) -> impl IntoElement + use<> {
        v_flex()
            .w_full()
            .min_w_0()
            .children(remarks.iter().map(|remark| {
                Self::line(
                    remark.text.clone(),
                    if remark.caveat {
                        Color::Warning
                    } else {
                        Color::Hint
                    },
                )
            }))
    }

    pub(crate) fn empty(title: &'static str, hint: &'static str) -> impl IntoElement {
        v_flex()
            .size_full()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_1()
            .px_3()
            .child(Label::new(title).size(LabelSize::Small).color(Color::Muted))
            .child(Self::line(hint, Color::Hint))
    }

    /// A reply's context chip: opens the thread of the note this event
    /// answers, through the same labelled click as the detail pane's
    /// Read conversation button.
    fn reply_chip(
        &self,
        ix: usize,
        reply: &ReplyReference,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let note = reply.note.clone();
        div()
            .id(SharedString::from(format!("nostr-row-{ix}-reply")))
            .min_w_0()
            .flex_shrink(1.)
            .rounded_sm()
            .px_1()
            .cursor_pointer()
            .hover(|el| el.bg(cx.theme().colors().element_hover))
            .child(
                Label::new(display_text(&reply.label))
                    .size(LabelSize::XSmall)
                    .color(Color::Hint)
                    .truncate(),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.read_conversation(note.clone(), cx);
            }))
    }

    fn render_relay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_relay_view(cx).into_any_element()
    }

    fn is_composer_open(&self, cx: &Context<Self>) -> bool {
        self.composer_view
            .as_ref()
            .is_some_and(|view| view.read(cx).is_open())
    }

    fn has_composer_draft(&self, cx: &Context<Self>) -> bool {
        self.composer_view
            .as_ref()
            .is_some_and(|view| view.read(cx).has_draft())
    }

    fn ensure_composer_view(&mut self, cx: &mut Context<Self>) -> Entity<NostrComposerView> {
        if let Some(existing) = &self.composer_view {
            return existing.clone();
        }
        let initial_steer = self.latest_steer_reply.clone();
        let view = cx.new(|_| {
            let mut v = NostrComposerView::new();
            v.set_latest_steer_reply(initial_steer);
            v
        });
        let sub = cx.subscribe(&view, |this, _view, _: &NotePublished, cx| {
            this.refresh_active_view(cx);
            cx.notify();
        });
        self.composer_view = Some(view.clone());
        self._composer_subscription = Some(sub);
        view
    }

    /// Open and focus the collapsible compose drawer (`nostr_panel::Compose`).
    pub(crate) fn open_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.ensure_composer_view(cx);
        view.update(cx, |view, cx| view.open_compose(window, cx));
        cx.notify();
    }

    fn toggle_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.ensure_composer_view(cx);
        view.update(cx, |view, cx| view.toggle(window, cx));
        cx.notify();
    }

    fn open_reply_compose(
        &mut self,
        target: ReplyContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.ensure_composer_view(cx);
        view.update(cx, |view, cx| view.open_reply(target, window, cx));
        cx.notify();
    }

    fn open_quote_compose(
        &mut self,
        target: QuoteContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.ensure_composer_view(cx);
        view.update(cx, |view, cx| view.open_quote(target, window, cx));
        cx.notify();
    }

    fn open_highlight_compose(
        &mut self,
        target: HighlightContext,
        quoted_excerpt: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.ensure_composer_view(cx);
        view.update(cx, |view, cx| {
            view.open_highlight(target, quoted_excerpt, window, cx)
        });
        cx.notify();
    }

    fn is_zap_open_for(&self, event_id: &str, cx: &Context<Self>) -> bool {
        self.zap_view
            .as_ref()
            .is_some_and(|view| view.read(cx).is_open_for(event_id))
    }

    fn ensure_zap_view(&mut self, cx: &mut Context<Self>) -> Entity<NostrZapView> {
        if let Some(existing) = &self.zap_view {
            return existing.clone();
        }
        let view = cx.new(|_| NostrZapView::new());
        let sub = cx.subscribe(&view, |this, _view, settled: &ZapSettled, cx| {
            if settled.optimistic_bump {
                let entry = this
                    .zap_totals
                    .entry(settled.target_event_id.clone())
                    .or_insert((0, 0));
                entry.0 = entry.0.saturating_add(1);
                entry.1 = entry.1.saturating_add(settled.amount_sats);
            }
            this.refresh_reactions_for_active_view(cx);
            cx.notify();
        });
        self.zap_view = Some(view.clone());
        self._zap_subscription = Some(sub);
        view
    }

    fn toggle_zap_strip(
        &mut self,
        event_id: String,
        author: String,
        label: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = self.ensure_zap_view(cx);
        view.update(cx, |view, cx| {
            view.toggle(event_id, author, label, window, cx);
        });
        cx.notify();
    }

    /// If opt-in `kask.nostr.auto_zap_enabled` is turned on, enforce per-zap
    /// and daily satoshi caps and open the zap strip pre-filled with the bounded
    /// amount (preserving wallet-level approval and allowlist enforcement).
    fn maybe_trigger_auto_zap(
        &mut self,
        event_id: String,
        author_hex: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = &KaskSettings::get_global(cx).nostr;
        if !cfg.auto_zap_enabled {
            return;
        }
        let now_day = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() / 86_400)
            .unwrap_or(0);
        match self.auto_zap_tracker.check_and_reserve(
            now_day,
            cfg.auto_zap_enabled,
            cfg.auto_zap_sats,
            cfg.auto_zap_max_sats,
            cfg.auto_zap_daily_cap_sats,
        ) {
            Ok((sats, spent, cap)) => {
                let label = short_hex(&author_hex);
                let zap_view = self.ensure_zap_view(cx);
                zap_view.update(cx, |view, cx| {
                    view.open_with_amount(event_id.clone(), author_hex, label, sats, window, cx);
                });
                self.reaction_feedback = Some((
                    event_id,
                    true,
                    format!("Auto-zap ready: {sats} sats (daily {spent}/{cap} sats)"),
                ));
                cx.notify();
            }
            Err(reason) => {
                self.reaction_feedback =
                    Some((event_id, false, format!("Auto-zap skipped: {reason}")));
                cx.notify();
            }
        }
    }

    /// Dispatch a NIP-25 `kind: 7` reaction (`nostr_publish_reaction`), or
    /// unreact via NIP-09 `kind: 5` deletion if the operator already published
    /// this reaction on `event_id`.
    fn send_reaction(
        &mut self,
        event_id: String,
        author: String,
        content: String,
        cx: &mut Context<Self>,
    ) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let emoji = reaction_emoji(&content);
        if let Some(own_id) = self
            .own_reactions
            .get(&(event_id.clone(), emoji.clone()))
            .cloned()
        {
            self.request_delete(own_id, 7, cx);
            return;
        }

        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();

        let args = json!({
            "target_event_id": event_id,
            "target_pubkey": author,
            "content": content,
        });
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_REACTION_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };

        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            let accepted = outcome.receipt().accepted.len();
                            *this
                                .reactions
                                .entry(event_id.clone())
                                .or_default()
                                .entry(emoji.clone())
                                .or_insert(0) += 1;
                            if let Some(published_id) = outcome.receipt().event_id.clone() {
                                this.own_reactions
                                    .insert((event_id.clone(), emoji.clone()), published_id);
                            }
                            this.reaction_feedback = Some((
                                event_id.clone(),
                                true,
                                format!("Reacted {emoji} (NIP-25 · {accepted} relay(s))"),
                            ));
                            this.refresh_active_view(cx);
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                format!("Reaction {emoji} failed: no relay accepted the event."),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    /// Dispatch a NIP-18 repost (`nostr_publish_repost`, `kind: 6` or `kind: 16`).
    fn send_repost(
        &mut self,
        event_id: String,
        author: String,
        target_kind: u16,
        cx: &mut Context<Self>,
    ) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();

        let args = json!({
            "target_event_id": event_id,
            "target_pubkey": author,
            "target_kind": target_kind,
        });
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_REPOST_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };

        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            let accepted = outcome.receipt().accepted.len();
                            this.reaction_feedback = Some((
                                event_id.clone(),
                                true,
                                format!("Reposted (NIP-18 · {accepted} relay(s))"),
                            ));
                            this.refresh_active_view(cx);
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Repost failed: no relay accepted the event.".to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    /// Follow or unfollow an author by publishing an updated NIP-02 `kind: 3`
    /// contact list (`nostr_publish_follows`). Always prompts in the editor.
    fn toggle_follow(&mut self, author_hex: String, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        let feedback_target = self.selected.clone().unwrap_or_else(|| author_hex.clone());
        let mut updated: Vec<String> = match self
            .follows_state
            .clone_for_mutation("follow list (kind:3)")
        {
            Ok(set) => set.into_iter().collect(),
            Err(err) => {
                self.reaction_feedback = Some((feedback_target, false, err));
                cx.notify();
                return;
            }
        };
        let was_followed = updated
            .iter()
            .any(|pk| pk.eq_ignore_ascii_case(&author_hex));
        if was_followed {
            updated.retain(|pk| !pk.eq_ignore_ascii_case(&author_hex));
        } else {
            updated.push(author_hex.clone());
        }
        self.reaction_in_flight = Some(feedback_target.clone());
        self.reaction_feedback = None;
        cx.notify();

        let args = json!({ "followed_pubkeys": updated });
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_FOLLOWS_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((feedback_target, false, err));
                cx.notify();
                return;
            }
        };

        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            let accepted = outcome.receipt().accepted.len();
                            let verb = if was_followed {
                                "Unfollowed"
                            } else {
                                "Followed"
                            };
                            this.reaction_feedback = Some((
                                feedback_target,
                                true,
                                format!("{verb} (NIP-02 kind:3 · {accepted} relay(s))"),
                            ));
                            this.load_follows(cx);
                            this.refresh_active_view(cx);
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                feedback_target,
                                false,
                                "Follow list update failed: no relay accepted the kind:3 event."
                                    .to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((feedback_target, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback = Some((
                            feedback_target,
                            false,
                            sanitize_untrusted_text(&err.to_string()),
                        ));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    /// Dispatch a NIP-09 `kind: 5` deletion request (`nostr_publish_deletion`)
    /// for one of the operator's own events. Always prompts in the editor.
    fn request_delete(&mut self, event_id: String, target_kind: u16, cx: &mut Context<Self>) {
        if self.reaction_in_flight.is_some() {
            return;
        }
        self.reaction_in_flight = Some(event_id.clone());
        self.reaction_feedback = None;
        cx.notify();

        let args = json!({
            "event_ids": [event_id],
            "target_kind": target_kind,
        });
        let task = match invoke(NOSTR_CLIENT_SERVER, PUBLISH_DELETION_TOOL, args) {
            Ok(task) => task,
            Err(err) => {
                self.reaction_in_flight = None;
                self.reaction_feedback = Some((event_id, false, err));
                cx.notify();
                return;
            }
        };

        self._reaction_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                this.reaction_in_flight = None;
                match result {
                    Ok(raw) => match crate::nostr_composer::parse_publish_receipt(&raw) {
                        Ok(outcome) if outcome.any_accepted() => {
                            let accepted = outcome.receipt().accepted.len();
                            this.reaction_feedback = Some((
                                event_id.clone(),
                                true,
                                format!("Deletion requested (NIP-09 · {accepted} relay(s))"),
                            ));
                            if target_kind == 7 {
                                this.own_reactions.retain(|_, own_id| own_id != &event_id);
                            }
                            this.refresh_active_view(cx);
                        }
                        Ok(_) => {
                            this.reaction_feedback = Some((
                                event_id,
                                false,
                                "Deletion request failed: no relay accepted the kind:5 event."
                                    .to_string(),
                            ));
                        }
                        Err(err) => {
                            this.reaction_feedback = Some((event_id, false, err));
                        }
                    },
                    Err(err) => {
                        this.reaction_feedback =
                            Some((event_id, false, sanitize_untrusted_text(&err.to_string())));
                    }
                }
                cx.notify();
            })
            .log_err();
        }));
    }

    fn collect_known_author_names(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for rows in [
            self.feed.as_ref().map(|f| f.rows.as_slice()),
            self.following_feed.as_ref().map(|f| f.rows.as_slice()),
            self.notifications_feed.as_ref().map(|f| f.rows.as_slice()),
            self.conversation.as_ref().map(|c| c.rows.as_slice()),
        ]
        .into_iter()
        .flatten()
        {
            for (pubkey, profile) in self.names_of(rows) {
                if let Some(name) = profile.name {
                    out.insert(pubkey, name);
                }
            }
        }
        for (pubkey, name) in &self.profile_lookups {
            if let Some(name) = name {
                out.entry(pubkey.clone()).or_insert_with(|| name.clone());
            }
        }
        out
    }

    fn ensure_dm_view(&mut self, cx: &mut Context<Self>) -> Entity<NostrDmView> {
        let names = self.collect_known_author_names();
        let dm_view = if let Some(existing) = &self.dm_view {
            existing.clone()
        } else {
            let entity = cx.new(|_| NostrDmView::new());
            self.dm_view = Some(entity.clone());
            entity
        };
        dm_view.update(cx, |view, _| view.update_known_names(names));
        dm_view
    }

    fn open_dm_with_author(
        &mut self,
        author_hex: String,
        author_name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tab = ViewerTab::Messages;
        let dm_view = self.ensure_dm_view(cx);
        dm_view.update(cx, |view, cx| {
            view.open_peer(author_hex, author_name, window, cx);
        });
        cx.notify();
    }

    fn render_messages(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.ensure_dm_view(cx).into_any_element()
    }
    fn selected_event(&self) -> Option<hkask_ipc_wire::nostr_wire::WireEvent> {
        let id = self.selected.as_deref()?;
        let rows: &[Row] = match self.tab {
            ViewerTab::Timeline => self.active_timeline_feed().map(|f| f.rows.as_slice())?,
            ViewerTab::Notifications => self
                .notifications_feed
                .as_ref()
                .map(|f| f.rows.as_slice())?,
            ViewerTab::Conversation => self.conversation.as_ref().map(|c| c.rows.as_slice())?,
            ViewerTab::Relay | ViewerTab::Messages => return None,
        };
        rows.iter()
            .find(|r| r.event.id == id)
            .map(|r| r.event.clone())
    }

    fn step_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let rows: Vec<String> = match self.tab {
            ViewerTab::Timeline => self
                .active_timeline_feed()
                .map(|f| f.rows.iter().map(|r| r.event.id.clone()).collect())
                .unwrap_or_default(),
            ViewerTab::Notifications => self
                .notifications_feed
                .as_ref()
                .map(|f| f.rows.iter().map(|r| r.event.id.clone()).collect())
                .unwrap_or_default(),
            ViewerTab::Conversation => self
                .conversation
                .as_ref()
                .map(|c| c.rows.iter().map(|r| r.event.id.clone()).collect())
                .unwrap_or_default(),
            ViewerTab::Relay | ViewerTab::Messages => return,
        };
        if rows.is_empty() {
            return;
        }
        let next_ix = match self
            .selected
            .as_ref()
            .and_then(|id| rows.iter().position(|r| r == id))
        {
            Some(cur) => (cur as isize + delta).clamp(0, rows.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected = Some(rows[next_ix].clone());
        self.detail_meta_expanded = false;
        self.detail_scroll_handle
            .set_offset(gpui::point(px(0.), px(0.)));
        cx.notify();
    }
}

impl Render for NostrViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let composer_view = self.composer_view.clone();

        let body = match self.tab {
            ViewerTab::Timeline => self.render_timeline(window, cx),
            ViewerTab::Notifications => self.render_notifications(window, cx),
            ViewerTab::Conversation => self.render_conversation(window, cx),
            ViewerTab::Relay => self.render_relay(cx),
            ViewerTab::Messages => self.render_messages(window, cx),
        };
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if this.is_composer_open(cx) {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => {
                        let dismissed_zap = this.zap_view.as_ref().is_some_and(|view| {
                            view.update(cx, |v, cx| v.dismiss_if_idle(window, cx))
                        });
                        if dismissed_zap {
                            cx.notify();
                            cx.stop_propagation();
                        } else if this.selected.is_some() {
                            this.selected = None;
                            this.detail_meta_expanded = false;
                            cx.notify();
                            cx.stop_propagation();
                        }
                    }
                    "down" => {
                        this.step_selection(1, cx);
                        cx.stop_propagation();
                    }
                    "up" => {
                        this.step_selection(-1, cx);
                        cx.stop_propagation();
                    }
                    "enter" if !event.keystroke.modifiers.modified() => {
                        if let Some(ev) = this.selected_event() {
                            this.read_conversation(ev.id, cx);
                            cx.stop_propagation();
                        }
                    }
                    "r" if !event.keystroke.modifiers.modified() => {
                        if let Some(ev) = this.selected_event() {
                            let label = short_hex(&ev.author);
                            let target = ReplyContext::from_event(&ev, label);
                            this.open_reply_compose(target, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    "l" if !event.keystroke.modifiers.modified() => {
                        if let Some(ev) = this.selected_event() {
                            this.send_reaction(ev.id, ev.author, "+".to_string(), cx);
                            cx.stop_propagation();
                        }
                    }
                    "z" if !event.keystroke.modifiers.modified() => {
                        if let Some(ev) = this.selected_event() {
                            let label = short_hex(&ev.author);
                            this.toggle_zap_strip(ev.id, ev.author, label, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            .child(
                h_flex()
                    .h_8()
                    .gap_1()
                    .px_2()
                    .min_w_0()
                    .overflow_hidden()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(cx.theme().colors().border_variant)
                    .child(self.tab_button(ViewerTab::Timeline, "Timeline".into(), cx))
                    .child(self.tab_button(
                        ViewerTab::Notifications,
                        {
                            let unread = self.unread_alert_count();
                            if unread > 0 {
                                format!("Alerts·{unread}").into()
                            } else {
                                "Alerts".into()
                            }
                        },
                        cx,
                    ))
                    .child(self.tab_button(ViewerTab::Conversation, "Thread".into(), cx))
                    .child(self.tab_button(ViewerTab::Relay, "Relay".into(), cx))
                    .child(self.tab_button(ViewerTab::Messages, "DMs".into(), cx))
                    .child(
                        h_flex()
                            .ml_auto()
                            .gap_1()
                            .flex_shrink_0()
                            .min_w(px(32.))
                            .justify_center()
                            .child(
                                ui::IconButton::new(
                                    "nostr-viewer-live",
                                    if self.auto_refresh_enabled {
                                        ui::IconName::BoltFilled
                                    } else {
                                        ui::IconName::BoltOutlined
                                    },
                                )
                                    .icon_size(ui::IconSize::Small)
                                    .toggle_state(self.auto_refresh_enabled)
                                    .tooltip(ui::Tooltip::text(if self.auto_refresh_enabled {
                                        "Live local auto-refresh ON (polls local relay every 15s; click to stop)."
                                    } else {
                                        "Enable live local auto-refresh (polls local relay every 15s; contacts no public relay)."
                                    }))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_auto_refresh(cx);
                                    })),
                            )
                            .child(
                                ui::IconButton::new("nostr-viewer-decode", ui::IconName::Info)
                                    .icon_size(ui::IconSize::Small)
                                    .toggle_state(self.decode_open)
                                    .tooltip(ui::Tooltip::text(
                                        "Decode a Nostr identifier (npub, nprofile, note, nevent, naddr, hex). Local; contacts no relay.",
                                    ))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.decode_open = !this.decode_open;
                                        if this.decode_open {
                                            let ed = this.ensure_decode_editor(window, cx);
                                            ed.update(cx, |e, cx| {
                                                window.focus(&e.focus_handle(cx), cx);
                                            });
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                ui::IconButton::new("nostr-viewer-refresh", ui::IconName::RotateCw)
                                    .icon_size(ui::IconSize::Small)
                                .tooltip(ui::Tooltip::text(match self.tab {
                                    ViewerTab::Notifications => {
                                        "Reload notifications from the local relay and seed relays."
                                    }
                                    ViewerTab::Messages => {
                                        "Sync encrypted NIP-17 DMs from seed relays."
                                    }
                                    ViewerTab::Timeline
                                        if self.timeline_filter == TimelineFilter::Following =>
                                    {
                                        "Reload followed authors' posts from the local relay and seed relays."
                                    }
                                    ViewerTab::Timeline
                                    | ViewerTab::Conversation
                                    | ViewerTab::Relay => {
                                        "Reload from the local relay. Contacts no other relay."
                                    }
                                }))
                                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                        ),
                    ),
            )
            .when(self.decode_open, |this| {
                this.child(self.render_decode_bar(window, cx))
            })
            .when_some(composer_view, |this, view| this.child(view))
            .child(
                v_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(body),
            )
    }
}

/// Extract a recipient's Lightning Address (`lud16`) from a `nostr_profile`
/// JSON response (`profiles[0].fields.lud16`), with fallbacks for direct or
/// raw `kind: 0` content shapes.
pub(crate) fn extract_lud16_from_profile_response(profile_raw: &str) -> Option<String> {
    serde_json::from_str::<Value>(profile_raw)
        .ok()
        .and_then(|v| {
            let first = v.get("profiles")?.as_array()?.first()?;
            first
                .get("fields")
                .and_then(|fields| fields.get("lud16"))
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| {
                    first
                        .get("lud16")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| {
                    first
                        .get("metadata")?
                        .get("lud16")?
                        .as_str()
                        .map(str::to_string)
                })
                .or_else(|| {
                    first
                        .get("content")?
                        .as_str()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                        .and_then(|m| m.get("lud16")?.as_str().map(str::to_string))
                })
        })
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests;
