//! Kanban board mechanics — agent coordination via headless task boards.
//!
//! Every type carries `owner: WebID` (P12 — anonymous agency prohibition).
//! Task status transitions are column-ordered: Backlog → Ready → InProgress → Review → Done.
//!
//! ## Module Structure
//!
//! - `types` — Core types: Board, Task, TaskSpec, TaskStatus, Priority, etc.
//! - `service_impl` — KanbanService + submodules: comments, goals, kata, service, spawn, types

pub mod mermaid;
mod service_impl;
pub mod types;

// Common imports for submodule files that use `use super::*`

// Re-export the public API from types
pub use types::{
    Board, BoardMode, ColumnDef, Comment, CriterionCitation, KataExperimentRecord, NostrBoardLink,
    Priority, Task, TaskKataState, TaskSpec, TaskStatus, Verification, VerificationCriterion,
};

// Re-export the service and errors from service_impl
pub use service_impl::ImportedCard;
pub use service_impl::KanbanError;
pub use service_impl::KanbanService;
pub use service_impl::kata::KataStateUpdate;
pub use types::GoalScan;
