#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! hkask-kata-kanban — Kata-Kanban domain service, types, and idempotency store.
//!
//! Owns the durable board/task/goal state machine, mermaid export/import,
//! and replay-protection idempotency store consumed by both
//! `hkask-mcp-kata-kanban` (the MCP server surface) and `kask_bridge`
//! (the native goal host).
//!
//! **Reference model:** Kanbanstr NIP-100 (MIT, held in `zk-ref-open` as
//! `kanbanstr-nip-100.md`) for the `30301` board / `30302` card events.

pub mod delegation;
pub mod idempotency;
pub mod kanban;
pub mod wire;

pub use delegation::*;
pub use kanban::KanbanError;
pub use kanban::KanbanService;
pub use kanban::types::goal::*;
pub use kanban::{
    Board, ColumnDef, Comment, ImportedCard, KataExperimentRecord, KataStateUpdate, Priority, Task,
    TaskKataState, TaskSpec, TaskStatus, Verification, VerificationCriterion,
};
