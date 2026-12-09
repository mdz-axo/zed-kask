//! Kanban error types.

use hkask_types::NotFound;
use hkask_types::id::TaskId;

use crate::Task;
use crate::TaskKataState;
use crate::TaskStatus;

/// One card admitted into a board import aggregate: the parsed fields a
/// foreign format (NIP-100) carries for a task. The domain builds the task
/// rows; the adapter never writes them directly.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedCard {
    pub title: String,
    pub description: Option<String>,
    pub status: TaskStatus,
    pub labels: Vec<String>,
    pub deliverables: Vec<String>,
    pub kata_state: Option<TaskKataState>,
}

/// Errors specific to kanban operations.
#[derive(Debug, Clone, thiserror::Error)]
pub enum KanbanError {
    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("not found: {0}")]
    NotFound(NotFound),

    #[error("invalid state transition: task {task} cannot move from {from} to {to}")]
    InvalidTransition {
        task: TaskId,
        from: TaskStatus,
        to: TaskStatus,
    },

    /// An action that is not a column move was refused because of the
    /// task's current status (claim, reopen). `InvalidTransition` used to
    /// carry these and rendered "cannot move from in_progress to
    /// in_progress" (mcp-tool-review KK-07).
    #[error("task {task} cannot be {action}: it is {status}, and must be {required}")]
    NotInRequiredStatus {
        task: TaskId,
        action: &'static str,
        status: TaskStatus,
        required: &'static str,
    },

    #[error("permission denied: {0}")]
    PermissionDenied(String),

    #[error("internal error: {0}")]
    Internal(String),

    #[error("WIP limit exceeded: column '{column}' has {current}/{limit} tasks (limit: {limit})")]
    WipLimitExceeded {
        column: String,
        limit: u32,
        current: u32,
    },
}

impl From<NotFound> for KanbanError {
    fn from(nf: NotFound) -> Self {
        KanbanError::NotFound(nf)
    }
}

/// One indexed task row that could not be read for a board listing or WIP
/// count: the row is named and the reason stated, so the degradation is
/// surfaced to the caller instead of silently shrinking the read (the
/// fail-visible contract goal rows already follow — a task read degrades
/// into a response note rather than an error, so one bad row cannot blind
/// the whole board; the WIP admission additionally fails closed on these
/// rows, because an unreadable row can only undercount and undercounting
/// over-admits).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskIndexFault {
    /// The indexed task id whose row could not be read.
    pub task_id: String,
    /// Why the row could not be read (missing row, or the decode error).
    pub reason: String,
}

/// One of an owner's board rows that could not be decoded for a board
/// listing — named and explained, like [`TaskIndexFault`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardFault {
    /// The board id (the row's key) whose value could not be decoded.
    pub board_id: String,
    /// The decode error.
    pub reason: String,
}

/// The result of a board listing: the readable boards plus the owner's
/// rows that could not be decoded — surfaced, never silently dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardListReport {
    pub boards: Vec<crate::kanban::Board>,
    pub undecodable: Vec<BoardFault>,
}

/// The result of a board task listing: the readable tasks plus the indexed
/// rows that could not be read — surfaced, never silently dropped.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskListReport {
    pub tasks: Vec<Task>,
    pub undecodable: Vec<TaskIndexFault>,
}
