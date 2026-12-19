//! Shared kanban wire constants — the contract between the `hkask-mcp-kata-kanban`
//! MCP server, the `hkask-kanban-widget` GPUI view, and the `kanban_panel`.
//!
//! The five standard task-status wire strings live in
//! [`hkask_types::TaskStatus`] (`hkask-types/src/kanban_status.rs`), the
//! single source of truth shared by the server and the widget. This module
//! retains the server and move-tool names, the operator-specified review
//! board name, and the board-name length cap — constants not derivable from
//! the `TaskStatus` enum.

/// MCP server id — MUST match the `id` field in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS` (currently `"kata-kanban"`).
/// The runtime stores live connections keyed by this id, so any mismatch
/// between this constant and the registry id causes `invoke_tool` to fail
/// with "Server registered but not connected" — the connection exists under
/// the registry id but the panel looks it up under this constant.
/// The widget also resolves the server name from block provenance.
pub const KANBAN_SERVER_NAME: &str = "kata-kanban";

/// The MCP tool the widget dispatches to move a task between columns. The
/// widget's move affordance invokes this tool (not the tool that produced the
/// block) with `{ task_id, target_status }` args.
pub const KANBAN_TASK_MOVE_TOOL: &str = "kanban_task_move";

/// The canonical operator-specified review board where Done requires explicit
/// verification and Nostr publication is refused.
pub const GEMBA_WALK_BOARD_NAME: &str = "Gemba walk";

/// The retired board name, retained only so existing records keep their
/// reserved behavior during migration. New writes must use
/// [`GEMBA_WALK_BOARD_NAME`].
pub const LEGACY_ALGEDONIC_REVIEW_BOARD_NAME: &str = "Algedonic review";

/// Deprecated compatibility alias for the canonical board name.
#[deprecated(note = "use GEMBA_WALK_BOARD_NAME")]
pub const ALGEDONIC_BOARD_NAME: &str = GEMBA_WALK_BOARD_NAME;

/// Whether a name exactly identifies the canonical review board or an existing
/// legacy record. Service validation trims and normalizes new writes before
/// this predicate; read-side identity matching stays exact so the Lisp gates
/// and the Rust services share one identity domain.
pub fn is_gemba_walk_board_name(name: &str) -> bool {
    name == GEMBA_WALK_BOARD_NAME || name == LEGACY_ALGEDONIC_REVIEW_BOARD_NAME
}

/// Whether a name is the retired legacy identity. Create, import, and rename
/// validation rejects this name with a teaching error; existing records remain
/// readable through [`is_gemba_walk_board_name`].
pub fn is_legacy_algedonic_review_board_name(name: &str) -> bool {
    name == LEGACY_ALGEDONIC_REVIEW_BOARD_NAME
}

/// The maximum board-name length, in characters, enforced at the
/// kata-kanban service boundary (`validate_board_name` — the single
/// validation point every caller routes through: the panel's forms, MCP
/// agents, and mermaid import). Operator decision (2026-09-18),
/// Planka-aligned: Planka caps board names at 128
/// (`AddBoardStep.jsx` `maxLength={128}`; Kan allows 255). The panel's
/// create/rename forms refuse longer names client-side so the typed text
/// is not lost to a server rejection.
pub const KANBAN_BOARD_NAME_MAX_CHARS: usize = 128;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_board_identity_recognizes_canonical_and_legacy_names() {
        assert!(is_gemba_walk_board_name("Gemba walk"));
        assert!(is_gemba_walk_board_name("Algedonic review"));
        assert!(!is_gemba_walk_board_name(" Gemba walk "));
        assert!(!is_gemba_walk_board_name("gEmBa WaLk"));
        assert!(!is_gemba_walk_board_name(" ALGEDONIC REVIEW "));
        assert!(!is_gemba_walk_board_name("Gemba walk archive"));
        assert!(!is_gemba_walk_board_name("Ordinary board"));
    }

    #[test]
    fn legacy_write_predicate_distinguishes_the_retired_name() {
        assert!(is_legacy_algedonic_review_board_name("Algedonic review"));
        assert!(!is_legacy_algedonic_review_board_name(" Algedonic review "));
        assert!(!is_legacy_algedonic_review_board_name(
            GEMBA_WALK_BOARD_NAME
        ));
        assert!(!is_legacy_algedonic_review_board_name("Ordinary board"));
    }

    #[allow(deprecated)]
    #[test]
    fn old_constant_name_aliases_the_canonical_value() {
        assert_eq!(ALGEDONIC_BOARD_NAME, GEMBA_WALK_BOARD_NAME);
    }
}
