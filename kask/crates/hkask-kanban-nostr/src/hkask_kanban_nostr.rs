#![forbid(unsafe_code)]
//! NIP-100 Kanban-on-Nostr pure codec and privacy/path leak gate.
//!
//! Mirroring `hkask-git-nostr` (NIP-34), this crate performs zero network I/O,
//! holds no secret keys, and never depends on `hkask-nostr-signer` or any Zed
//! crate (§13.1). It converts `hkask-kata-kanban` domain types (`Board`, `Task`)
//! into unsigned NIP-100 (`kind: 30301` / `kind: 30302`) events behind a hard
//! privacy/path leak gate, and decodes cryptographically verified
//! `hkask_nostr_core::Event` records back into validated Kanban representations.

use std::collections::HashMap;
use std::str::FromStr;

pub use hkask_git_nostr::RepositoryCoordinate;
use hkask_git_nostr::{KIND_ISSUE, KIND_PATCH, KIND_PULL_REQUEST};
use hkask_ipc_wire::nostr_wire::WireEvent;
use hkask_kata_kanban::kanban::{Board, Task, TaskKataState, TaskStatus};
use hkask_nostr_core::{Event, event_id};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

// NIP-100/NIP-22 kinds are single-sourced in `hkask-nostr-core`;
// re-exported here so existing callers keep their local names.
pub use hkask_nostr_core::{KIND_KANBAN_BOARD, KIND_KANBAN_CARD, KIND_KANBAN_COMMENT};
// The R1 board-name cap and the reserved Algedonic board name are defined
// once in the shared wire crate; re-exported here so existing call sites
// keep their local names.
pub use hkask_ipc_wire::kanban_wire::ALGEDONIC_BOARD_NAME as ALGEDONIC_REVIEW_BOARD_NAME;
pub use hkask_ipc_wire::kanban_wire::KANBAN_BOARD_NAME_MAX_CHARS;

/// Visibility policy for a Kanban board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardVisibility {
    /// Strictly local SQLCipher storage; publishing to Nostr is refused.
    #[default]
    Local,
    /// Explicitly opted-in public Nostr board (`kind: 30301` / `30302`).
    NostrPublic,
}

/// How foreign NIP-100 boards with more than 5 columns are handled on decode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForeignColumnPolicy {
    /// Refuse boards with more than 5 distinct columns (the closed `TaskStatus` bound).
    #[default]
    Strict,
    /// Fold overflow columns into `InProgress` and surface a lossiness warning.
    FoldOverflow,
}

/// Canonical NIP-100 board address (`30301:<creator_pubkey_hex>:<board_d_tag>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardCoordinate {
    pub creator_pubkey_hex: String,
    pub board_d_tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
}

impl BoardCoordinate {
    /// Build and validate a board coordinate.
    pub fn new(
        creator_pubkey_hex: impl Into<String>,
        board_d_tag: impl Into<String>,
        relay_hint: Option<String>,
    ) -> Result<Self, KanbanNostrError> {
        let creator_pubkey_hex = creator_pubkey_hex.into();
        validate_hex_pubkey(&creator_pubkey_hex)?;
        let board_d_tag = board_d_tag.into().trim().to_string();
        if board_d_tag.is_empty() {
            return Err(KanbanNostrError::MissingTag("d"));
        }
        if let Some(ref relay) = relay_hint {
            validate_public_wss_relay(relay)?;
        }
        Ok(Self {
            creator_pubkey_hex,
            board_d_tag,
            relay_hint,
        })
    }

    /// Canonical NIP-01/NIP-100 `#a` tag value.
    pub fn to_a_tag(&self) -> String {
        format!(
            "{}:{}:{}",
            KIND_KANBAN_BOARD, self.creator_pubkey_hex, self.board_d_tag
        )
    }
}

/// Explicit publish policy enforced by the leak gate before any event is built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrBoardPublishPolicy {
    pub visibility: BoardVisibility,
    pub creator_pubkey_hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_hint: Option<String>,
    /// Reserved (`Task::reserved == true`) operator tasks are refused by default.
    #[serde(default)]
    pub allow_reserved_tasks: bool,
}

/// Unsigned NIP-100 event ready for editor-side signing (`kask_bridge` / `hkask-nostr-signer`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnsignedNip100Event {
    pub kind: u16,
    pub tags: Vec<Vec<String>>,
    pub content: String,
}

/// The NIP-34 contribution kinds a NIP-100 tracker card can reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Nip34ContributionKind {
    Patch,
    PullRequest,
    Issue,
}

impl Nip34ContributionKind {
    pub const fn as_u16(self) -> u16 {
        match self {
            Self::Patch => KIND_PATCH,
            Self::PullRequest => KIND_PULL_REQUEST,
            Self::Issue => KIND_ISSUE,
        }
    }

    pub const fn from_u16(kind: u16) -> Option<Self> {
        match kind {
            KIND_PATCH => Some(Self::Patch),
            KIND_PULL_REQUEST => Some(Self::PullRequest),
            KIND_ISSUE => Some(Self::Issue),
            _ => None,
        }
    }
}

/// A read-only link from a NIP-100 card to a NIP-34 contribution.
///
/// The link carries no update, status, or permission authority. At least one
/// of `event_id` and `repository` is required; a PR's event id is needed when
/// a caller wants reduced PR state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Nip34ContributionLink {
    pub kind: Nip34ContributionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<RepositoryCoordinate>,
}

impl Nip34ContributionLink {
    pub fn new(
        kind: Nip34ContributionKind,
        event_id: Option<String>,
        repository: Option<RepositoryCoordinate>,
    ) -> Result<Self, KanbanNostrError> {
        let link = Self {
            kind,
            event_id,
            repository,
        };
        link.validate()?;
        Ok(link)
    }

    fn validate(&self) -> Result<(), KanbanNostrError> {
        if let Some(ref id) = self.event_id {
            validate_event_id(id)?;
        }
        if self.event_id.is_none() && self.repository.is_none() {
            return Err(KanbanNostrError::MissingTag("e or a"));
        }
        Ok(())
    }

    /// Parse the tracker tags, returning `None` for an ordinary NIP-100 card.
    pub fn from_tags(tags: &[Vec<String>]) -> Result<Option<Self>, KanbanNostrError> {
        let Some(raw_kind) = first_tag_value(tags, "k") else {
            return Ok(None);
        };
        let Ok(number) = raw_kind.parse::<u16>() else {
            return Ok(None);
        };
        let Some(kind) = Nip34ContributionKind::from_u16(number) else {
            return Ok(None);
        };
        if tags.iter().any(|tag| {
            matches!(
                tag.first().map(String::as_str),
                Some(
                    "permission"
                        | "permissions"
                        | "kask:permission"
                        | "kask:grant"
                        | "kask:update-pr"
                        | "kask:set-status"
                )
            )
        }) {
            return Err(KanbanNostrError::InvalidContributionLink(
                "tracker cards carry no permission or update/status authority".to_string(),
            ));
        }
        let event_id = tags
            .iter()
            .find(|tag| tag.first().map(String::as_str) == Some("e") && tag.len() >= 2)
            .map(|tag| tag[1].clone());
        let mut repository = None;
        for tag in tags {
            if tag.first().map(String::as_str) != Some("a") || tag.len() < 2 {
                continue;
            }
            if !tag[1].starts_with("30617:") {
                continue;
            }
            if repository.is_some() {
                return Err(KanbanNostrError::InvalidContributionLink(
                    "tracker card has more than one NIP-34 repository coordinate".to_string(),
                ));
            }
            repository =
                Some(RepositoryCoordinate::parse(&tag[1]).map_err(|error| {
                    KanbanNostrError::InvalidContributionLink(error.to_string())
                })?);
        }
        Self::new(kind, event_id, repository).map(Some)
    }

    /// Emit only the NIP-34 link tags; no authority-bearing tags are added.
    pub fn tags(&self) -> Vec<Vec<String>> {
        let mut tags = vec![vec!["k".to_string(), self.kind.as_u16().to_string()]];
        if let Some(ref id) = self.event_id {
            tags.push(vec!["e".to_string(), id.clone()]);
        }
        if let Some(ref repository) = self.repository {
            tags.push(vec!["a".to_string(), repository.as_str().to_string()]);
        }
        tags
    }
}

/// One decoded column from a NIP-100 `kind: 30301` board event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedColumn {
    pub col_id: String,
    pub name: String,
    pub position: u32,
    pub status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip_limit: Option<u32>,
}

/// Validated board decoded from a verified NIP-100 `kind: 30301` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedNip100Board {
    pub d_tag: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub columns: Vec<DecodedColumn>,
    pub maintainers: Vec<String>,
    pub warnings: Vec<String>,
}

/// Validated card decoded from a verified NIP-100 `kind: 30302` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedNip100Card {
    pub d_tag: String,
    pub board_a_tag: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub status_label: String,
    pub mapped_status: TaskStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rank: Option<i64>,
    pub deliverable_urls: Vec<String>,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kata_state: Option<TaskKataState>,
    pub warnings: Vec<String>,
}

/// A NIP-100 card plus its validated read-only NIP-34 contribution link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DecodedNip100TrackerCard {
    pub card: DecodedNip100Card,
    pub contribution: Nip34ContributionLink,
}

/// Unified error enum for `hkask-kanban-nostr`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum KanbanNostrError {
    #[error("board is local-only; set visibility to nostr_public before encoding")]
    LocalOnlyBoard,
    #[error("protected governance board cannot be published to Nostr: {reason}")]
    ProtectedBoardRefused { reason: String },
    #[error("operator-reserved task cannot be published unless allow_reserved_tasks is true")]
    ReservedTaskRefused,
    #[error("invalid public key (expected 64-char lowercase hex): {0}")]
    InvalidPubkey(String),
    #[error("invalid public relay URL (expected public wss://): {0}")]
    InvalidRelayUrl(String),
    #[error("invalid board title: {0}")]
    InvalidBoardTitle(String),
    #[error("invalid card title: {0}")]
    InvalidCardTitle(String),
    #[error(
        "board has {count} columns; at most 5 distinct TaskStatus columns are supported in strict mode"
    )]
    TooManyForeignColumns { count: usize },
    #[error("wrong event kind: expected {expected}, got {actual}")]
    WrongKind { expected: u16, actual: u16 },
    #[error("missing required NIP-100 tag: {0}")]
    MissingTag(&'static str),
    #[error("invalid NIP-34 tracker-card link: {0}")]
    InvalidContributionLink(String),
    #[error("card belongs to board `{actual}`, expected `{expected}`")]
    BoardCoordinateMismatch { expected: String, actual: String },
    #[error(
        "wire event payload was truncated by the transport (content_truncated={content_truncated}, tags_truncated={tags_truncated}); refusing to verify a shortened payload"
    )]
    TruncatedWireEvent {
        content_truncated: bool,
        tags_truncated: bool,
    },
}

/// Encode a `Board` into an unsigned NIP-100 `kind: 30301` event.
///
/// Enforces the privacy leak gate (`Local`, `"Algedonic review"`,
/// `done_requires_verification`), R1 board title validation, and pins the `d`
/// tag immutably to `board.id` so renames (`R6`) never orphan `30302` cards.
pub fn encode_board_event(
    board: &Board,
    policy: &NostrBoardPublishPolicy,
) -> Result<UnsignedNip100Event, KanbanNostrError> {
    enforce_board_publish_gate(board, policy)?;
    validate_hex_pubkey(&policy.creator_pubkey_hex)?;
    if let Some(ref relay) = policy.relay_hint {
        validate_public_wss_relay(relay)?;
    }

    let title = validate_board_title(&board.name)?;
    let d_tag = board.id.to_string();

    let mut columns = board.columns.iter().collect::<Vec<_>>();
    columns.sort_by_key(|c| c.position);

    let mut tags = vec![
        vec!["d".to_string(), d_tag],
        vec!["title".to_string(), title.clone()],
        vec![
            "alt".to_string(),
            format!("Kanban board: {title} ({} columns)", columns.len()),
        ],
    ];

    for (idx, col) in columns.iter().enumerate() {
        let col_id = col.id.to_string();
        tags.push(vec![
            "col".to_string(),
            col_id.clone(),
            col.name.clone(),
            idx.to_string(),
        ]);
        tags.push(vec![
            "kask:col_status".to_string(),
            col_id.clone(),
            col.status.as_str().to_string(),
        ]);
        if let Some(wip) = col.wip_limit {
            tags.push(vec!["kask:col_wip".to_string(), col_id, wip.to_string()]);
        }
    }

    Ok(UnsignedNip100Event {
        kind: KIND_KANBAN_BOARD,
        tags,
        content: String::new(),
    })
}

/// Encode a `Task` into an unsigned NIP-100 `kind: 30302` card event.
///
/// Enforces the board leak gate, refuses `task.reserved` unless explicitly
/// opted in, strips canonical goal citations (`Task::advances`), and strips
/// non-`https://` entries from `Task::deliverables` so local filesystem paths
/// never leak onto public relays.
pub fn encode_card_event(
    task: &Task,
    board: &Board,
    coord: &BoardCoordinate,
    rank: i64,
    policy: &NostrBoardPublishPolicy,
) -> Result<UnsignedNip100Event, KanbanNostrError> {
    enforce_board_publish_gate(board, policy)?;
    if task.reserved && !policy.allow_reserved_tasks {
        return Err(KanbanNostrError::ReservedTaskRefused);
    }

    let title = task.title.trim().to_string();
    if title.is_empty() {
        return Err(KanbanNostrError::InvalidCardTitle(
            "card title must not be empty".to_string(),
        ));
    }

    let column_label = board
        .column_for_status(task.status)
        .map(|c| c.name.clone())
        .unwrap_or_else(|| task.status.as_str().to_string());

    let mut a_tag = vec!["a".to_string(), coord.to_a_tag()];
    if let Some(ref relay) = coord.relay_hint {
        a_tag.push(relay.clone());
    }

    let mut tags = vec![
        vec!["d".to_string(), task.id.to_string()],
        vec!["title".to_string(), title.clone()],
        vec![
            "alt".to_string(),
            format!("Kanban card: {title} [{column_label}]"),
        ],
        vec!["s".to_string(), column_label],
        vec!["kask:status".to_string(), task.status.as_str().to_string()],
        vec!["rank".to_string(), rank.to_string()],
        a_tag,
    ];

    if let Some(ref desc) = task.description {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            tags.push(vec!["description".to_string(), trimmed.to_string()]);
        }
    }

    // Leak gate: only safe public https:// deliverable URLs (no local paths,
    // no embedded credentials) are emitted as NIP-100 `u` tags.
    for deliverable in &task.deliverables {
        if let Some(safe_url) = sanitize_public_https_url(deliverable) {
            tags.push(vec!["u".to_string(), safe_url]);
        }
    }

    for label in &task.labels {
        let trimmed = label.trim();
        if !trimmed.is_empty() {
            tags.push(vec!["t".to_string(), trimmed.to_string()]);
        }
    }

    if let Some(ref kata) = task.kata_state
        && let Ok(encoded) = serde_json::to_string(kata)
    {
        tags.push(vec!["kask:kata".to_string(), encoded]);
    }

    let content = render_card_markdown(task);

    Ok(UnsignedNip100Event {
        kind: KIND_KANBAN_CARD,
        tags,
        content,
    })
}

/// Encode a NIP-100 card with a read-only NIP-34 contribution link.
///
/// This deliberately reuses the ordinary card encoder, so local and protected
/// boards (including Algedonic review) follow exactly the same refusal path.
pub fn encode_tracker_card_event(
    task: &Task,
    board: &Board,
    coord: &BoardCoordinate,
    rank: i64,
    policy: &NostrBoardPublishPolicy,
    contribution: &Nip34ContributionLink,
) -> Result<UnsignedNip100Event, KanbanNostrError> {
    contribution.validate()?;
    let mut event = encode_card_event(task, board, coord, rank, policy)?;
    event.tags.extend(contribution.tags());
    Ok(event)
}

/// Decode a cryptographically verified NIP-100 `kind: 30301` board event.
pub fn decode_board_event(
    event: &Event,
    foreign_policy: ForeignColumnPolicy,
) -> Result<DecodedNip100Board, KanbanNostrError> {
    decode_board_parts(event.kind(), event.tags(), foreign_policy)
}

/// Decode a server-verified `WireEvent` (`nostr_fetch_events` / `nostr_relay_query`)
/// carrying a NIP-100 `kind: 30301` board, verifying its NIP-01 `id` hash against
/// `author`, `created_at`, `kind`, `tags`, and `content`.
pub fn decode_board_wire_event(
    event: &WireEvent,
    foreign_policy: ForeignColumnPolicy,
) -> Result<DecodedNip100Board, KanbanNostrError> {
    verify_wire_event_id(event)?;
    decode_board_parts(event.kind, &event.tags, foreign_policy)
}

/// Decode a cryptographically verified NIP-100 `kind: 30302` card event
/// against its parent board and expected coordinate.
pub fn decode_card_event(
    event: &Event,
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100Card, KanbanNostrError> {
    decode_card_parts(event.kind(), event.tags(), board, expected_coord)
}

/// Decode a server-verified `WireEvent` carrying a NIP-100 `kind: 30302` card,
/// verifying its NIP-01 `id` hash against its payload.
pub fn decode_card_wire_event(
    event: &WireEvent,
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100Card, KanbanNostrError> {
    verify_wire_event_id(event)?;
    decode_card_parts(event.kind, &event.tags, board, expected_coord)
}

/// Decode a verified NIP-100 tracker card and its NIP-34 link.
pub fn decode_tracker_card_event(
    event: &Event,
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100TrackerCard, KanbanNostrError> {
    decode_tracker_card_parts(event.kind(), event.tags(), board, expected_coord)
}

/// Decode a server-verified wire tracker card, checking its NIP-01 id first.
pub fn decode_tracker_card_wire_event(
    event: &WireEvent,
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100TrackerCard, KanbanNostrError> {
    verify_wire_event_id(event)?;
    decode_tracker_card_parts(event.kind, &event.tags, board, expected_coord)
}

fn verify_wire_event_id(event: &WireEvent) -> Result<(), KanbanNostrError> {
    // The wire form is bounded: content and tags may have been cut while the
    // original `id` was preserved. Hashing the shortened payload can never
    // reproduce that id, so reject the truncation explicitly instead of
    // reporting a misleading id mismatch.
    if event.content_truncated || event.tags_truncated {
        return Err(KanbanNostrError::TruncatedWireEvent {
            content_truncated: event.content_truncated,
            tags_truncated: event.tags_truncated,
        });
    }
    validate_hex_pubkey(&event.author)?;
    let mut pubkey_bytes = [0u8; 32];
    for i in 0..32 {
        pubkey_bytes[i] = u8::from_str_radix(&event.author[i * 2..i * 2 + 2], 16)
            .map_err(|_| KanbanNostrError::InvalidPubkey(event.author.clone()))?;
    }
    let computed = event_id(
        &pubkey_bytes,
        event.created_at,
        event.kind,
        &event.tags,
        &event.content,
    );
    let computed_hex: String = computed.iter().map(|b| format!("{b:02x}")).collect();
    if computed_hex != event.id {
        return Err(KanbanNostrError::InvalidBoardTitle(format!(
            "wire event id mismatch: claimed {}, computed {computed_hex}",
            event.id
        )));
    }
    Ok(())
}

pub(crate) fn decode_board_parts(
    kind: u16,
    tags: &[Vec<String>],
    foreign_policy: ForeignColumnPolicy,
) -> Result<DecodedNip100Board, KanbanNostrError> {
    if kind != KIND_KANBAN_BOARD {
        return Err(KanbanNostrError::WrongKind {
            expected: KIND_KANBAN_BOARD,
            actual: kind,
        });
    }

    let d_tag = first_tag_value(tags, "d")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(KanbanNostrError::MissingTag("d"))?
        .to_string();

    let raw_title = first_tag_value(tags, "title")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(KanbanNostrError::MissingTag("title"))?;

    let mut warnings = Vec::new();
    let title = if raw_title.chars().count() > KANBAN_BOARD_NAME_MAX_CHARS {
        warnings.push(format!(
            "remote board title exceeded {KANBAN_BOARD_NAME_MAX_CHARS} chars and was truncated (R1)"
        ));
        raw_title
            .chars()
            .take(KANBAN_BOARD_NAME_MAX_CHARS)
            .collect::<String>()
    } else {
        raw_title.to_string()
    };

    let description = first_tag_value(tags, "description")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut kask_statuses: HashMap<&str, TaskStatus> = HashMap::new();
    let mut kask_wips: HashMap<&str, u32> = HashMap::new();
    let mut raw_cols: Vec<(String, String, u32)> = Vec::new();
    let mut maintainers: Vec<String> = Vec::new();

    for tag in tags {
        match tag.first().map(String::as_str) {
            Some("col") if tag.len() >= 3 => {
                let col_id = tag[1].trim().to_string();
                let name = tag[2].trim().to_string();
                let pos = tag
                    .get(3)
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(raw_cols.len() as u32);
                if !col_id.is_empty() && !name.is_empty() {
                    raw_cols.push((col_id, name, pos));
                }
            }
            Some("kask:col_status") if tag.len() >= 3 => {
                if let Ok(status) = TaskStatus::from_str(tag[2].trim()) {
                    kask_statuses.insert(tag[1].trim(), status);
                }
            }
            Some("kask:col_wip") if tag.len() >= 3 => {
                if let Ok(wip) = tag[2].trim().parse::<u32>() {
                    kask_wips.insert(tag[1].trim(), wip);
                }
            }
            Some("p") if tag.len() >= 2 => {
                let pk = tag[1].trim();
                if validate_hex_pubkey(pk).is_ok() {
                    maintainers.push(pk.to_string());
                }
            }
            _ => {}
        }
    }

    raw_cols.sort_by_key(|(_, _, pos)| *pos);

    if raw_cols.len() > TaskStatus::STANDARD_ORDER.len() {
        match foreign_policy {
            ForeignColumnPolicy::Strict => {
                return Err(KanbanNostrError::TooManyForeignColumns {
                    count: raw_cols.len(),
                });
            }
            ForeignColumnPolicy::FoldOverflow => {
                warnings.push(format!(
                    "foreign board had {} columns (>5); overflow columns folded into in_progress",
                    raw_cols.len()
                ));
            }
        }
    }

    let mut columns = Vec::with_capacity(raw_cols.len());
    for (idx, (col_id, name, _)) in raw_cols.into_iter().enumerate() {
        let status = kask_statuses
            .get(col_id.as_str())
            .copied()
            .unwrap_or_else(|| {
                if idx < TaskStatus::STANDARD_ORDER.len() {
                    TaskStatus::STANDARD_ORDER[idx]
                } else {
                    TaskStatus::InProgress
                }
            });
        let wip_limit = kask_wips.get(col_id.as_str()).copied();
        columns.push(DecodedColumn {
            col_id,
            name,
            position: idx as u32,
            status,
            wip_limit,
        });
    }

    Ok(DecodedNip100Board {
        d_tag,
        title,
        description,
        columns,
        maintainers,
        warnings,
    })
}

pub(crate) fn decode_card_parts(
    kind: u16,
    tags: &[Vec<String>],
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100Card, KanbanNostrError> {
    if kind != KIND_KANBAN_CARD {
        return Err(KanbanNostrError::WrongKind {
            expected: KIND_KANBAN_CARD,
            actual: kind,
        });
    }

    let d_tag = first_tag_value(tags, "d")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(KanbanNostrError::MissingTag("d"))?
        .to_string();

    let title = first_tag_value(tags, "title")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(KanbanNostrError::MissingTag("title"))?
        .to_string();

    let expected_a = expected_coord.to_a_tag();
    let board_a_tag = tags
        .iter()
        .filter(|tag| tag.first().map(String::as_str) == Some("a") && tag.len() >= 2)
        .map(|tag| tag[1].trim())
        .find(|value| *value == expected_a.as_str())
        .or_else(|| first_tag_value(tags, "a").map(str::trim))
        .filter(|s| !s.is_empty())
        .ok_or(KanbanNostrError::MissingTag("a"))?
        .to_string();
    if board_a_tag != expected_a {
        return Err(KanbanNostrError::BoardCoordinateMismatch {
            expected: expected_a,
            actual: board_a_tag,
        });
    }

    let description = first_tag_value(tags, "description")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let status_label = first_tag_value(tags, "s")
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    let mut warnings = Vec::new();
    let mapped_status = if let Some(raw_kask) = first_tag_value(tags, "kask:status")
        && let Ok(parsed) = TaskStatus::from_str(raw_kask.trim())
    {
        parsed
    } else if let Some(col) = board
        .columns
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(&status_label) || c.col_id == status_label)
    {
        col.status
    } else if let Ok(parsed) = TaskStatus::from_str(&status_label) {
        parsed
    } else {
        let fallback = board
            .columns
            .first()
            .map(|c| c.status)
            .unwrap_or(TaskStatus::Backlog);
        warnings.push(format!(
            "unmapped_status: `{status_label}` did not match any board column; mapped to `{}`",
            fallback.as_str()
        ));
        fallback
    };

    let rank = first_tag_value(tags, "rank").and_then(|s| s.trim().parse::<i64>().ok());

    let mut deliverable_urls = Vec::new();
    let mut labels = Vec::new();
    let mut assignees = Vec::new();
    let mut kata_state = None;

    for tag in tags {
        match tag.first().map(String::as_str) {
            Some("u") if tag.len() >= 2 => {
                if let Some(safe) = sanitize_public_https_url(&tag[1]) {
                    deliverable_urls.push(safe);
                }
            }
            Some("t") if tag.len() >= 2 => {
                let l = tag[1].trim();
                if !l.is_empty() {
                    labels.push(l.to_string());
                }
            }
            Some("p") if tag.len() >= 2 => {
                let pk = tag[1].trim();
                if validate_hex_pubkey(pk).is_ok() {
                    assignees.push(pk.to_string());
                }
            }
            Some("kask:kata") if tag.len() >= 2 => {
                if let Ok(parsed) = serde_json::from_str::<TaskKataState>(&tag[1]) {
                    kata_state = Some(parsed);
                }
            }
            _ => {}
        }
    }

    Ok(DecodedNip100Card {
        d_tag,
        board_a_tag,
        title,
        description,
        status_label,
        mapped_status,
        rank,
        deliverable_urls,
        labels,
        assignees,
        kata_state,
        warnings,
    })
}

/// Decode the ordinary card fields and require a valid NIP-34 tracker link.
pub fn decode_tracker_card_parts(
    kind: u16,
    tags: &[Vec<String>],
    board: &DecodedNip100Board,
    expected_coord: &BoardCoordinate,
) -> Result<DecodedNip100TrackerCard, KanbanNostrError> {
    let card = decode_card_parts(kind, tags, board, expected_coord)?;
    let contribution =
        Nip34ContributionLink::from_tags(tags)?.ok_or(KanbanNostrError::MissingTag("k"))?;
    Ok(DecodedNip100TrackerCard { card, contribution })
}

fn enforce_board_publish_gate(
    board: &Board,
    policy: &NostrBoardPublishPolicy,
) -> Result<(), KanbanNostrError> {
    if policy.visibility != BoardVisibility::NostrPublic {
        return Err(KanbanNostrError::LocalOnlyBoard);
    }
    if board
        .name
        .trim()
        .eq_ignore_ascii_case(ALGEDONIC_REVIEW_BOARD_NAME)
    {
        return Err(KanbanNostrError::ProtectedBoardRefused {
            reason: "Algedonic review boards are permanently local-only".to_string(),
        });
    }
    if board.done_requires_verification {
        return Err(KanbanNostrError::ProtectedBoardRefused {
            reason: "boards with done_requires_verification are local-only by default".to_string(),
        });
    }
    Ok(())
}

fn validate_board_title(raw: &str) -> Result<String, KanbanNostrError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(KanbanNostrError::InvalidBoardTitle(
            "board title must not be empty".to_string(),
        ));
    }
    if trimmed.chars().count() > KANBAN_BOARD_NAME_MAX_CHARS {
        return Err(KanbanNostrError::InvalidBoardTitle(format!(
            "board title exceeds {KANBAN_BOARD_NAME_MAX_CHARS} characters (R1)"
        )));
    }
    Ok(trimmed.to_string())
}

fn validate_hex_pubkey(hex: &str) -> Result<(), KanbanNostrError> {
    let valid = hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !valid {
        return Err(KanbanNostrError::InvalidPubkey(hex.to_string()));
    }
    Ok(())
}

fn validate_event_id(id: &str) -> Result<(), KanbanNostrError> {
    if id.len() != 64 || !id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(KanbanNostrError::InvalidContributionLink(
            "event id must be 64 lowercase hexadecimal characters".to_string(),
        ));
    }
    Ok(())
}

fn is_public_url_host(host_raw: &str) -> bool {
    let host = hkask_types::net_guard::normalize_host(host_raw);
    if host.is_empty() {
        return false;
    }
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        hkask_types::net_guard::is_public_ip(ip)
    } else {
        hkask_types::net_guard::is_public_fqdn(&host)
    }
}

fn validate_public_wss_relay(raw: &str) -> Result<(), KanbanNostrError> {
    let parsed = Url::parse(raw).map_err(|_| KanbanNostrError::InvalidRelayUrl(raw.to_string()))?;
    if parsed.scheme() != "wss" {
        return Err(KanbanNostrError::InvalidRelayUrl(raw.to_string()));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(KanbanNostrError::InvalidRelayUrl(raw.to_string()));
    }
    let Some(host) = parsed.host_str() else {
        return Err(KanbanNostrError::InvalidRelayUrl(raw.to_string()));
    };
    if !is_public_url_host(host) {
        return Err(KanbanNostrError::InvalidRelayUrl(raw.to_string()));
    }
    Ok(())
}

/// Public-HTTPS URL sanitizer for NIP-100 `u` tags. Returns the normalized
/// URL only when it is credential-free public HTTPS; `None` otherwise.
pub fn sanitize_public_https_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" {
        return None;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?;
    if !is_public_url_host(host) {
        return None;
    }
    Some(parsed.to_string())
}

fn first_tag_value<'a>(tags: &'a [Vec<String>], name: &str) -> Option<&'a str> {
    tags.iter()
        .find(|t| t.first().map(String::as_str) == Some(name) && t.len() >= 2)
        .map(|t| t[1].as_str())
}

fn render_card_markdown(task: &Task) -> String {
    let mut sections = Vec::new();
    if let Some(ref desc) = task.description {
        let trimmed = desc.trim();
        if !trimmed.is_empty() {
            sections.push(trimmed.to_string());
        }
    }
    if !task.criteria.is_empty() {
        let mut lines = vec!["## Acceptance Criteria".to_string()];
        for c in &task.criteria {
            lines.push(format!("- {}", c.description));
        }
        sections.push(lines.join("\n"));
    }
    if let Some(ref kata) = task.kata_state {
        let mut lines = vec![
            "## Improvement Kata".to_string(),
            format!("- Target condition: {}", kata.target_condition),
        ];
        if let Some(ref obstacle) = kata.focus_obstacle {
            lines.push(format!("- Focus obstacle: {obstacle}"));
        }
        if let Some(ref exp) = kata.last_experiment {
            lines.push(format!("- Next step: {}", exp.next_step));
            lines.push(format!("- Prediction: {}", exp.prediction));
            if let Some(ref outcome) = exp.outcome {
                lines.push(format!("- Outcome: {outcome}"));
            }
        }
        sections.push(lines.join("\n"));
    }
    sections.join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use hkask_kata_kanban::kanban::{
        ColumnDef, KataExperimentRecord, TaskSpec, VerificationCriterion,
    };
    use hkask_types::WebID;

    const SAMPLE_PUBKEY: &str = "f063ef1d19c85c7b02a52f00a436d4b20e2b16180fe5f35a34b7f7325782d618";

    fn sample_policy() -> NostrBoardPublishPolicy {
        NostrBoardPublishPolicy {
            visibility: BoardVisibility::NostrPublic,
            creator_pubkey_hex: SAMPLE_PUBKEY.to_string(),
            relay_hint: Some("wss://nos.lol".to_string()),
            allow_reserved_tasks: false,
        }
    }

    fn sample_board(name: &str) -> Board {
        let owner = WebID::new();
        let cols = vec![
            ColumnDef::new("Backlog".into(), TaskStatus::Backlog, 0),
            ColumnDef::new("In Progress".into(), TaskStatus::InProgress, 1).with_wip_limit(3),
            ColumnDef::new("Done".into(), TaskStatus::Done, 2),
        ];
        Board::new(name.to_string(), owner, cols)
    }

    #[test]
    fn leak_gate_refuses_local_algedonic_and_done_gated_boards() {
        let board = sample_board("Public Roadmap");
        let local_policy = NostrBoardPublishPolicy {
            visibility: BoardVisibility::Local,
            ..sample_policy()
        };
        assert_eq!(
            encode_board_event(&board, &local_policy),
            Err(KanbanNostrError::LocalOnlyBoard)
        );

        let algedonic = sample_board("Algedonic review");
        assert!(matches!(
            encode_board_event(&algedonic, &sample_policy()),
            Err(KanbanNostrError::ProtectedBoardRefused { .. })
        ));

        let mut gated = sample_board("Verified Board");
        gated.done_requires_verification = true;
        assert!(matches!(
            encode_board_event(&gated, &sample_policy()),
            Err(KanbanNostrError::ProtectedBoardRefused { .. })
        ));
    }

    #[test]
    fn board_d_tag_stays_immutable_across_renames_and_round_trips_wip() {
        let mut board = sample_board("Initial Roadmap");
        let policy = sample_policy();
        let first = encode_board_event(&board, &policy).expect("encode first");

        board.name = "Renamed Roadmap".to_string();
        let second = encode_board_event(&board, &policy).expect("encode renamed");

        assert_eq!(
            first_tag_value(&first.tags, "d"),
            first_tag_value(&second.tags, "d")
        );
        assert_eq!(
            first_tag_value(&second.tags, "title"),
            Some("Renamed Roadmap")
        );

        let decoded = decode_board_parts(second.kind, &second.tags, ForeignColumnPolicy::Strict)
            .expect("decode board");
        assert_eq!(decoded.title, "Renamed Roadmap");
        assert_eq!(decoded.columns.len(), 3);
        assert_eq!(decoded.columns[1].wip_limit, Some(3));
        assert_eq!(decoded.columns[1].status, TaskStatus::InProgress);
    }

    #[test]
    fn card_leak_gate_strips_local_paths_blocks_reserved_and_preserves_kata() {
        let board = sample_board("Public Research");
        let policy = sample_policy();
        let coord = BoardCoordinate::new(
            SAMPLE_PUBKEY,
            board.id.to_string(),
            Some("wss://nos.lol".to_string()),
        )
        .expect("coord");

        let owner = WebID::new();
        let mut spec =
            TaskSpec::new("Ship NIP-100 codec".into()).with_description("Pure Rust codec".into());
        spec.criteria = vec![VerificationCriterion::new("All leak tests pass".into())];
        let mut task = Task::new(board.id, spec, owner);
        task.status = TaskStatus::InProgress;
        task.deliverables = vec![
            "/home/mdz-axolotl/secret/local.txt".into(),
            "https://user:pass@example.com/private".into(),
            "https://github.com/example/repo/pull/42".into(),
        ];
        task.labels = vec!["nostr".into(), "nip-100".into()];
        task.kata_state = Some(TaskKataState {
            target_condition: "100% leak-gate coverage".into(),
            focus_obstacle: Some("local path stripping".into()),
            last_experiment: Some(KataExperimentRecord {
                next_step: "add unit test".into(),
                prediction: "local paths omitted".into(),
                outcome: Some("confirmed".into()),
            }),
        });

        // Reserved task refused by default.
        task.reserved = true;
        assert_eq!(
            encode_card_event(&task, &board, &coord, 10, &policy),
            Err(KanbanNostrError::ReservedTaskRefused)
        );
        task.reserved = false;

        let encoded = encode_card_event(&task, &board, &coord, 10, &policy).expect("encode card");
        let board_ev = encode_board_event(&board, &policy).expect("encode board");
        let decoded_board =
            decode_board_parts(board_ev.kind, &board_ev.tags, ForeignColumnPolicy::Strict)
                .expect("decode board");
        let decoded_card = decode_card_parts(encoded.kind, &encoded.tags, &decoded_board, &coord)
            .expect("decode card");

        assert_eq!(
            decoded_card.deliverable_urls,
            vec!["https://github.com/example/repo/pull/42".to_string()]
        );
        assert_eq!(decoded_card.mapped_status, TaskStatus::InProgress);
        assert_eq!(decoded_card.rank, Some(10));
        assert_eq!(decoded_card.kata_state, task.kata_state);
        assert!(encoded.content.contains("## Acceptance Criteria"));
        assert!(encoded.content.contains("## Improvement Kata"));
    }

    #[test]
    fn foreign_board_over_five_columns_refused_in_strict_and_folded_on_opt_in() {
        let tags = vec![
            vec!["d".into(), "ext-board".into()],
            vec!["title".into(), "Foreign Kanbanstr Board".into()],
            vec!["col".into(), "c1".into(), "Icebox".into(), "0".into()],
            vec!["col".into(), "c2".into(), "Todo".into(), "1".into()],
            vec!["col".into(), "c3".into(), "Doing".into(), "2".into()],
            vec!["col".into(), "c4".into(), "QA".into(), "3".into()],
            vec!["col".into(), "c5".into(), "Staging".into(), "4".into()],
            vec!["col".into(), "c6".into(), "Done".into(), "5".into()],
        ];
        assert_eq!(
            decode_board_parts(KIND_KANBAN_BOARD, &tags, ForeignColumnPolicy::Strict),
            Err(KanbanNostrError::TooManyForeignColumns { count: 6 })
        );

        let folded =
            decode_board_parts(KIND_KANBAN_BOARD, &tags, ForeignColumnPolicy::FoldOverflow)
                .expect("folded decode");
        assert_eq!(folded.columns.len(), 6);
        assert_eq!(folded.columns[5].status, TaskStatus::InProgress);
        assert!(
            folded
                .warnings
                .iter()
                .any(|w| w.contains("overflow columns folded"))
        );
    }

    #[test]
    fn foreign_card_with_unknown_status_surfaces_warning_instead_of_panicking() {
        let board = DecodedNip100Board {
            d_tag: "b1".into(),
            title: "External".into(),
            description: None,
            columns: vec![DecodedColumn {
                col_id: "c1".into(),
                name: "Todo".into(),
                position: 0,
                status: TaskStatus::Ready,
                wip_limit: None,
            }],
            maintainers: vec![],
            warnings: vec![],
        };
        let coord = BoardCoordinate::new(SAMPLE_PUBKEY, "b1", None).expect("coord");
        let card_tags = vec![
            vec!["d".into(), "card-1".into()],
            vec!["title".into(), "Mystery status".into()],
            vec!["a".into(), coord.to_a_tag()],
            vec!["s".into(), "Archived".into()],
        ];
        let decoded =
            decode_card_parts(KIND_KANBAN_CARD, &card_tags, &board, &coord).expect("decode card");
        assert_eq!(decoded.mapped_status, TaskStatus::Ready);
        assert!(
            decoded
                .warnings
                .iter()
                .any(|w| w.contains("unmapped_status"))
        );
    }

    #[test]
    fn ssrf_and_privacy_gate_rejects_ipv6_loopback_rfc1918_metadata_and_local_hosts() {
        for bad_wss in [
            "wss://[::1]:7447",
            "wss://10.0.0.1/relay",
            "wss://192.168.1.5/relay",
            "wss://169.254.169.254/relay",
            "wss://intranet.local/relay",
        ] {
            assert!(
                validate_public_wss_relay(bad_wss).is_err(),
                "expected refusal for non-public wss relay: {bad_wss}"
            );
        }
        assert!(validate_public_wss_relay("wss://relay.example.com").is_ok());

        for bad_https in [
            "https://[::1]/secret",
            "https://10.0.0.1/internal",
            "https://192.168.1.10/doc",
            "https://169.254.169.254/latest/meta-data/",
            "https://nas.local/report",
        ] {
            assert!(
                sanitize_public_https_url(bad_https).is_none(),
                "expected None for non-public https deliverable: {bad_https}"
            );
        }
        assert!(sanitize_public_https_url("https://example.com/report").is_some());
    }

    /// A bounded `WireEvent` keeps the original id but may carry shortened
    /// content/tags. Hashing that shortened payload can never reproduce the
    /// id, so both wire decoders must reject the truncation explicitly
    /// instead of reporting a misleading id mismatch.
    #[test]
    fn wire_decoders_reject_truncated_payloads_instead_of_hashing_them() {
        use hkask_ipc_wire::nostr_wire::{MAX_CONTENT_CHARS, MAX_TAGS_PER_EVENT};

        let content = "x".repeat(MAX_CONTENT_CHARS + 1);
        let event = WireEvent::bounded(
            "00".repeat(32),
            SAMPLE_PUBKEY.to_string(),
            1_700_000_000,
            KIND_KANBAN_BOARD,
            &content,
            std::iter::empty(),
        );
        assert!(event.content_truncated);
        assert!(matches!(
            decode_board_wire_event(&event, ForeignColumnPolicy::Strict),
            Err(KanbanNostrError::TruncatedWireEvent {
                content_truncated: true,
                tags_truncated: false
            })
        ));

        let tags: Vec<Vec<String>> = (0..=MAX_TAGS_PER_EVENT)
            .map(|index| vec!["t".to_string(), index.to_string()])
            .collect();
        let event = WireEvent::bounded(
            "00".repeat(32),
            SAMPLE_PUBKEY.to_string(),
            1_700_000_000,
            KIND_KANBAN_BOARD,
            "",
            tags.iter().map(Vec::as_slice),
        );
        assert!(event.tags_truncated);
        assert!(matches!(
            decode_card_wire_event(
                &event,
                &DecodedNip100Board {
                    d_tag: "b1".into(),
                    title: "External".into(),
                    description: None,
                    columns: vec![],
                    maintainers: vec![],
                    warnings: vec![],
                },
                &BoardCoordinate::new(SAMPLE_PUBKEY, "b1", None).expect("coord"),
            ),
            Err(KanbanNostrError::TruncatedWireEvent {
                content_truncated: false,
                tags_truncated: true
            })
        ));
    }

    #[test]
    fn tracker_cards_link_nip34_contributions_without_authority() {
        let board = sample_board("Contribution tracker");
        let policy = sample_policy();
        let board_coord = BoardCoordinate::new(
            SAMPLE_PUBKEY,
            board.id.to_string(),
            Some("wss://nos.lol".to_string()),
        )
        .expect("board coordinate");
        let repository =
            RepositoryCoordinate::new(SAMPLE_PUBKEY, "zed-kask").expect("repository coordinate");
        let owner = WebID::new();
        let task = Task::new(
            board.id,
            TaskSpec::new("Review a NIP-34 contribution".into()),
            owner,
        );
        let board_event = encode_board_event(&board, &policy).expect("board event");
        let decoded_board = decode_board_parts(
            board_event.kind,
            &board_event.tags,
            ForeignColumnPolicy::Strict,
        )
        .expect("decoded board");

        for (kind, number) in [
            (Nip34ContributionKind::Issue, 1621),
            (Nip34ContributionKind::Patch, 1617),
            (Nip34ContributionKind::PullRequest, 1618),
        ] {
            let link =
                Nip34ContributionLink::new(kind, Some("ab".repeat(32)), Some(repository.clone()))
                    .expect("valid contribution link");
            let encoded = encode_tracker_card_event(&task, &board, &board_coord, 7, &policy, &link)
                .expect("tracker card encodes");
            assert!(encoded.tags.iter().any(|tag| {
                tag.first().map(String::as_str) == Some("k")
                    && tag.get(1).map(String::as_str) == Some(number.to_string().as_str())
            }));
            assert!(encoded.tags.iter().any(|tag| {
                tag.first().map(String::as_str) == Some("e")
                    && tag.get(1).map(String::as_str) == Some("ab".repeat(32).as_str())
            }));
            assert!(encoded.tags.iter().any(|tag| {
                tag.first().map(String::as_str) == Some("a")
                    && tag.get(1).map(String::as_str) == Some(repository.as_str())
            }));
            assert!(!encoded.tags.iter().any(|tag| {
                matches!(
                    tag.first().map(String::as_str),
                    Some("permission" | "permissions" | "kask:permission" | "kask:grant")
                )
            }));
            let decoded = decode_tracker_card_parts(
                encoded.kind,
                &encoded.tags,
                &decoded_board,
                &board_coord,
            )
            .expect("tracker card decodes");
            assert_eq!(decoded.contribution, link);

            let board_index = encoded
                .tags
                .iter()
                .position(|tag| {
                    tag.first().map(String::as_str) == Some("a")
                        && tag.get(1).map(String::as_str) == Some(board_coord.to_a_tag().as_str())
                })
                .expect("board a tag");
            let repository_index = encoded
                .tags
                .iter()
                .position(|tag| {
                    tag.first().map(String::as_str) == Some("a")
                        && tag.get(1).map(String::as_str) == Some(repository.as_str())
                })
                .expect("repository a tag");
            let mut reversed = encoded.tags.clone();
            reversed.swap(board_index, repository_index);
            assert!(
                decode_tracker_card_parts(encoded.kind, &reversed, &decoded_board, &board_coord,)
                    .is_ok(),
                "repository and board a tags may arrive in either order"
            );
        }

        let coordinate_only =
            Nip34ContributionLink::new(Nip34ContributionKind::Patch, None, Some(repository))
                .expect("a repository-only link is valid");
        assert!(
            !coordinate_only
                .tags()
                .iter()
                .any(|tag| tag.first().map(String::as_str) == Some("e"))
        );

        let algedonic = sample_board("Algedonic review");
        let link =
            Nip34ContributionLink::new(Nip34ContributionKind::Issue, Some("cd".repeat(32)), None)
                .expect("event-only link");
        let mut permissioned =
            encode_tracker_card_event(&task, &board, &board_coord, 7, &policy, &link)
                .expect("ordinary tracker card before foreign authority tag");
        permissioned
            .tags
            .push(vec!["permission".to_string(), "update-pr".to_string()]);
        assert!(matches!(
            decode_tracker_card_parts(
                permissioned.kind,
                &permissioned.tags,
                &decoded_board,
                &board_coord,
            ),
            Err(KanbanNostrError::InvalidContributionLink(_))
        ));
        assert!(matches!(
            encode_tracker_card_event(&task, &algedonic, &board_coord, 7, &policy, &link),
            Err(KanbanNostrError::ProtectedBoardRefused { .. })
        ));
    }

    #[test]
    fn tracker_card_encoder_rejects_invalid_public_field_links() {
        let board = sample_board("Contribution tracker");
        let policy = sample_policy();
        let board_coord = BoardCoordinate::new(
            SAMPLE_PUBKEY,
            board.id.to_string(),
            Some("wss://nos.lol".to_string()),
        )
        .expect("board coordinate");
        let task = Task::new(
            board.id,
            TaskSpec::new("Review a NIP-34 contribution".into()),
            WebID::new(),
        );
        let empty = Nip34ContributionLink {
            kind: Nip34ContributionKind::Issue,
            event_id: None,
            repository: None,
        };
        assert!(matches!(
            encode_tracker_card_event(&task, &board, &board_coord, 7, &policy, &empty),
            Err(KanbanNostrError::MissingTag("e or a"))
        ));

        let invalid_id = Nip34ContributionLink {
            kind: Nip34ContributionKind::PullRequest,
            event_id: Some("not-an-event-id".to_string()),
            repository: None,
        };
        assert!(matches!(
            encode_tracker_card_event(&task, &board, &board_coord, 7, &policy, &invalid_id),
            Err(KanbanNostrError::InvalidContributionLink(_))
        ));
    }

    #[test]
    fn tracker_link_tag_round_trips_validate_event_ids() {
        let empty = vec![vec!["k".to_string(), "1621".to_string()]];
        assert!(matches!(
            Nip34ContributionLink::from_tags(&empty),
            Err(KanbanNostrError::MissingTag("e or a"))
        ));

        let invalid = vec![
            vec!["k".to_string(), "1618".to_string()],
            vec!["e".to_string(), "not-an-event-id".to_string()],
        ];
        assert!(matches!(
            Nip34ContributionLink::from_tags(&invalid),
            Err(KanbanNostrError::InvalidContributionLink(_))
        ));

        let link = Nip34ContributionLink::new(
            Nip34ContributionKind::PullRequest,
            Some("ab".repeat(32)),
            None,
        )
        .expect("valid link");
        let decoded = Nip34ContributionLink::from_tags(&link.tags())
            .expect("valid tags decode")
            .expect("tracker link is present");
        assert_eq!(decoded, link);
    }
}
