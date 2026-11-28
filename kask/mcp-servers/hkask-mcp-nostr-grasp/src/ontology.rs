//! Dual-axis ontology identity for the Grasp sidecar's tool artifacts (P5.4).

pub use hkask_bridge_ontology::dc_bibo::{DATASET, REPORT};
pub use hkask_bridge_ontology::pko::PROCEDURE_EXECUTION;

use hkask_bridge_ontology::dc_bibo::DcConcept;
use hkask_bridge_ontology::pko::PkoConcept;

/// Every Grasp sidecar tool performs a read-only inspection.
pub(crate) fn tool_to_pko(tool_name: &str) -> Option<PkoConcept> {
    match tool_name {
        "nostr_grasp_status" | "nostr_grasp_list" | "nostr_grasp_log" => Some(PROCEDURE_EXECUTION),
        _ => None,
    }
}

/// The state-axis concept a Grasp sidecar tool's response occupies.
pub(crate) fn tool_to_dc(tool_name: &str) -> Option<DcConcept> {
    match tool_name {
        "nostr_grasp_list" => Some(DATASET),
        "nostr_grasp_status" | "nostr_grasp_log" => Some(REPORT),
        _ => None,
    }
}

hkask_mcp_server::dual_axis_annotate!(
    tool_to_pko,
    tool_to_dc,
    PkoConcept,
    DcConcept,
    &["nostr_grasp_"],
    &[],
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_discriminate_list_from_status_reports() {
        assert_ne!(
            tool_to_dc("nostr_grasp_list"),
            tool_to_dc("nostr_grasp_status")
        );
    }
}
