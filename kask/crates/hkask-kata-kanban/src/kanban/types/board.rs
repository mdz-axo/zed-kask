use super::*;

// ── Board ──────────────────────────────────────────────────────────────────

/// Operating mode of a Kanban board.
///
/// Structural seam (matching `done_requires_verification` and `Task::reserved`):
/// enforced at the `KanbanService` boundary, never by UI or instructions alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardMode {
    /// Strictly local SQLCipher board (default for all boards).
    #[default]
    Local,
    /// Opted-in public Nostr board published as NIP-100 `kind: 30301` / `30302`.
    NostrPublic,
    /// Imported remote Nostr board; all local mutations and agent claims are refused.
    ReadOnlyMirror,
}

/// Persisted NIP-100 publication/mirror link for a board.
///
/// `d_tag` is anchored immutably to `Board.id` across renames (R6) so card `#a`
/// coordinates never break when a board is renamed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NostrBoardLink {
    pub d_tag: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_pubkey_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relays: Vec<String>,
    #[serde(default)]
    pub dirty: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<DateTime<Utc>>,
}

/// Board — a kanban board containing columns and tasks.
///
/// Every board carries an `owner: WebID` for P12 compliance.
/// Boards are isolated — only members (agents assigned to the board)
/// can view or modify its contents.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// Unique board identifier.
    pub id: BoardId,
    /// Human-readable board name.
    pub name: String,
    /// The agent who created/manages this board.
    pub owner: WebID,
    /// Columns in display order (position-sorted).
    pub columns: Vec<ColumnDef>,

    /// Structural Done-gate policy: when true, the Done column is a
    /// verification outcome reachable only through `kanban_task_verify`
    /// (Review → Done), never an ordinary column move. Stamped at creation
    /// (explicitly, or by the reserved Gemba walk name convention) and
    /// persisted on the row, so the gate survives a rename. The shared name
    /// predicate also protects existing legacy-named rows.
    pub done_requires_verification: bool,
    /// Operating mode (`Local` default, `NostrPublic`, or `ReadOnlyMirror`).
    #[serde(default)]
    pub mode: BoardMode,
    /// Optional NIP-100 Nostr publication/mirror metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nostr_publication: Option<NostrBoardLink>,
    /// When the board was created.
    pub created_at: DateTime<Utc>,
}

impl Board {
    /// expect: "System types preserve semantic identity and are provenance-aware"
    /// pre:  name is non-empty; owner is a valid WebID; columns is non-empty
    /// post: returns a new Board with created_at=now and a random BoardId
    pub fn new(name: String, owner: WebID, columns: Vec<ColumnDef>) -> Self {
        Self {
            id: BoardId::new(),
            name,
            owner,
            columns,
            done_requires_verification: false,
            mode: BoardMode::Local,
            nostr_publication: None,
            created_at: Utc::now(),
        }
    }

    /// expect: "System types preserve semantic identity and are provenance-aware"
    /// pre:  status is a valid TaskStatus
    /// post: returns the ColumnDef matching the given status, if present
    pub fn column_for_status(&self, status: TaskStatus) -> Option<&ColumnDef> {
        self.columns.iter().find(|c| c.status == status)
    }

    /// Returns whether two statuses are adjacent in this board's configured
    /// column order. Custom boards may omit standard lifecycle columns.
    pub fn can_transition(&self, from: TaskStatus, target: TaskStatus) -> bool {
        let mut columns = self.columns.iter().collect::<Vec<_>>();
        columns.sort_by_key(|column| column.position);
        columns.windows(2).any(|pair| {
            let [left, right] = pair else {
                return false;
            };
            (left.status == from && right.status == target)
                || (left.status == target && right.status == from)
        })
    }
}
