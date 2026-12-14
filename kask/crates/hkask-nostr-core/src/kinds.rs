//! Nostr event-kind and size constants shared by the NIP codecs and signer.
//!
//! Single source of truth for NIP-34 (git), NIP-100 (kanban), NIP-22
//! (comments), and WoN draft kinds so the codecs and the signer cannot drift.

/// NIP-34 addressable Repository Announcement (`30617`).
pub const KIND_REPO_ANNOUNCEMENT: u16 = 30_617;
/// NIP-34 addressable Repository State (branch/tag tips and `HEAD`).
pub const KIND_REPO_STATE: u16 = 30_618;
/// NIP-34 Patch event (`git format-patch` body, recommended `< 60 KiB`).
pub const KIND_PATCH: u16 = 1_617;
/// NIP-34 Pull Request event.
pub const KIND_PULL_REQUEST: u16 = 1_618;
/// NIP-34 Pull Request Update event.
pub const KIND_PULL_REQUEST_UPDATE: u16 = 1_619;
/// NIP-34 Issue event.
pub const KIND_ISSUE: u16 = 1_621;
/// NIP-34 Status: Open.
pub const KIND_STATUS_OPEN: u16 = 1_630;
/// NIP-34 Status: Applied / Merged / Resolved.
pub const KIND_STATUS_APPLIED: u16 = 1_631;
/// NIP-34 Status: Closed.
pub const KIND_STATUS_CLOSED: u16 = 1_632;
/// NIP-34 Status: Draft.
pub const KIND_STATUS_DRAFT: u16 = 1_633;
/// NIP-34 user Git service list (`10317`).
///
/// This optional signed discovery event does not imply a local Git service.
pub const KIND_GIT_SERVICE_LIST: u16 = 10_317;
/// NIP-34 recommended upper bound for inline patch content (60 KiB).
pub const MAX_PATCH_BYTES: usize = 60 * 1024;

/// Kanbanstr NIP-100 addressable Kanban Board (`30301`).
pub const KIND_KANBAN_BOARD: u16 = 30_301;
/// Kanbanstr NIP-100 addressable Kanban Card (`30302`).
pub const KIND_KANBAN_CARD: u16 = 30_302;
/// NIP-22 threaded comment (`1111`) used for card discussions.
pub const KIND_KANBAN_COMMENT: u16 = 1_111;
/// Maximum Markdown content bytes for one NIP-100 board or card event (32 KiB).
pub const MAX_KANBAN_CONTENT_BYTES: usize = 32 * 1024;

/// WoN draft addressable Condition of Work (`39101`). Not a registered NIP.
pub const KIND_WON_CONDITION: u16 = 39_101;
/// WoN draft addressable Offer of Work (`39102`). Not a registered NIP.
pub const KIND_WON_OFFER: u16 = 39_102;
/// WoN draft regular Commit (`4601`). Not a registered NIP.
pub const KIND_WON_COMMIT: u16 = 4_601;
/// WoN draft addressable Submission of Work (`39103`). Not a registered NIP.
pub const KIND_WON_SUBMISSION: u16 = 39_103;
/// WoN draft regular Rubric Result (`4602`). Not a registered NIP.
pub const KIND_WON_RUBRIC_RESULT: u16 = 4_602;
/// WoN draft regular Escalation (`4603`). Not a registered NIP.
pub const KIND_WON_ESCALATION: u16 = 4_603;
/// Maximum JSON content bytes for one WoN event (64 KiB).
pub const MAX_WON_CONTENT_BYTES: usize = 64 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nip_kind_values_are_pinned() {
        assert_eq!(KIND_REPO_ANNOUNCEMENT, 30_617);
        assert_eq!(KIND_REPO_STATE, 30_618);
        assert_eq!(KIND_PATCH, 1_617);
        assert_eq!(KIND_PULL_REQUEST, 1_618);
        assert_eq!(KIND_PULL_REQUEST_UPDATE, 1_619);
        assert_eq!(KIND_ISSUE, 1_621);
        assert_eq!(KIND_STATUS_OPEN, 1_630);
        assert_eq!(KIND_STATUS_APPLIED, 1_631);
        assert_eq!(KIND_STATUS_CLOSED, 1_632);
        assert_eq!(KIND_STATUS_DRAFT, 1_633);
        assert_eq!(KIND_GIT_SERVICE_LIST, 10_317);
        assert_eq!(MAX_PATCH_BYTES, 60 * 1024);
        assert_eq!(KIND_KANBAN_BOARD, 30_301);
        assert_eq!(KIND_KANBAN_CARD, 30_302);
        assert_eq!(KIND_KANBAN_COMMENT, 1_111);
        assert_eq!(MAX_KANBAN_CONTENT_BYTES, 32 * 1024);
        assert_eq!(KIND_WON_CONDITION, 39_101);
        assert_eq!(KIND_WON_OFFER, 39_102);
        assert_eq!(KIND_WON_COMMIT, 4_601);
        assert_eq!(KIND_WON_SUBMISSION, 39_103);
        assert_eq!(KIND_WON_RUBRIC_RESULT, 4_602);
        assert_eq!(KIND_WON_ESCALATION, 4_603);
        assert_eq!(MAX_WON_CONTENT_BYTES, 64 * 1024);
    }
}
