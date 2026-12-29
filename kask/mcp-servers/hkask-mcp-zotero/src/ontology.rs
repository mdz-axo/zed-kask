//! Dual-axis ontology dispatch for `hkask-mcp-zotero` (P5.4).

pub use hkask_bridge_ontology::dc_bibo::{DATASET, REPORT};
pub use hkask_bridge_ontology::pko::{
    PROCEDURE, PROCEDURE_EXECUTION, STEP_EXECUTION, STEP_VERIFICATION,
};

use hkask_bridge_ontology::dc_bibo::DcConcept;
use hkask_bridge_ontology::pko::PkoConcept;

pub(crate) fn tool_to_pko(tool_name: &str) -> Option<PkoConcept> {
    match tool_name {
        "zotero_search" => Some(PROCEDURE_EXECUTION),
        "zotero_get_item" => Some(STEP_EXECUTION),
        "zotero_export_citations" => Some(STEP_EXECUTION),
        "zotero_subscription_manage" => Some(PROCEDURE),
        "zotero_sync_delta" => Some(STEP_EXECUTION),
        "zotero_publish_manifest" => Some(STEP_VERIFICATION),
        _ => None,
    }
}

pub(crate) fn tool_to_dc(tool_name: &str) -> Option<DcConcept> {
    match tool_name {
        "zotero_search" | "zotero_get_item" | "zotero_subscription_manage" => Some(REPORT),
        "zotero_export_citations" | "zotero_sync_delta" | "zotero_publish_manifest" => {
            Some(DATASET)
        }
        _ => None,
    }
}

hkask_mcp_server::dual_axis_annotate!(
    tool_to_pko,
    tool_to_dc,
    PkoConcept,
    DcConcept,
    &["zotero_"],
    &[],
);
