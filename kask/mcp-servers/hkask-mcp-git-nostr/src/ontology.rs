//! Dual-axis ontology identity for Git-Nostr tool artifacts (P5.4).
//!
//! Every tool response carries two orthogonal identities: the process axis
//! (PKO: which occurrence the tool call is) and the state axis (DC+BIBO:
//! what kind of thing it returns).
//!
//! The vocabulary lives in the shared `hkask-bridge-ontology` crate; this
//! module holds only the Git-Nostr tool-to-concept table.

pub use hkask_bridge_ontology::dc_bibo::{DATASET, REPORT};
pub use hkask_bridge_ontology::pko::{PROCEDURE_EXECUTION, STEP_EXECUTION};

use hkask_bridge_ontology::dc_bibo::DcConcept;
use hkask_bridge_ontology::pko::PkoConcept;

/// The process-axis concept a Git-Nostr tool's call occupies.
pub(crate) fn tool_to_pko(tool_name: &str) -> Option<PkoConcept> {
    match tool_name {
        // Read-only status, listing, and receipt queries.
        "git_nostr_operation_list"
        | "git_nostr_operation_status"
        | "git_nostr_operation_receipt"
        | "git_nostr_repository_status"
        | "git_nostr_backup_status" => Some(PROCEDURE_EXECUTION),
        // Managed Git / NIP-34 mutation and lifecycle steps.
        "git_nostr_operation_cancel"
        | "git_nostr_operation_retry"
        | "git_nostr_clone"
        | "git_nostr_fetch"
        | "git_nostr_pull"
        | "git_nostr_push"
        | "git_nostr_login"
        | "git_nostr_init"
        | "git_nostr_create"
        | "git_nostr_announce"
        | "git_nostr_fork"
        | "git_nostr_set_push_url"
        | "git_nostr_pr_open"
        | "git_nostr_pr_update"
        | "git_nostr_pr_checkout"
        | "git_nostr_send_patch"
        | "git_nostr_am"
        | "git_nostr_backup"
        | "git_nostr_restore" => Some(STEP_EXECUTION),
        _ => None,
    }
}

/// The state-axis concept a Git-Nostr tool's response occupies.
pub(crate) fn tool_to_dc(tool_name: &str) -> Option<DcConcept> {
    match tool_name {
        // Compiled status/receipt statements for a single repository or operation.
        "git_nostr_operation_status"
        | "git_nostr_operation_receipt"
        | "git_nostr_repository_status"
        | "git_nostr_backup_status" => Some(REPORT),
        // Operation listings and queued/executed operation records.
        "git_nostr_operation_list"
        | "git_nostr_operation_cancel"
        | "git_nostr_operation_retry"
        | "git_nostr_clone"
        | "git_nostr_fetch"
        | "git_nostr_pull"
        | "git_nostr_push"
        | "git_nostr_login"
        | "git_nostr_init"
        | "git_nostr_create"
        | "git_nostr_announce"
        | "git_nostr_fork"
        | "git_nostr_set_push_url"
        | "git_nostr_pr_open"
        | "git_nostr_pr_update"
        | "git_nostr_pr_checkout"
        | "git_nostr_send_patch"
        | "git_nostr_am"
        | "git_nostr_backup"
        | "git_nostr_restore" => Some(DATASET),
        _ => None,
    }
}

hkask_mcp_server::dual_axis_annotate!(
    tool_to_pko,
    tool_to_dc,
    PkoConcept,
    DcConcept,
    &["git_nostr_"],
    &[],
);
