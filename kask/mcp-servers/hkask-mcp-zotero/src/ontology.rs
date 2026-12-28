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

pub fn annotate(tool_name: &str, mut payload: serde_json::Value) -> serde_json::Value {
    if let Some(obj) = payload.as_object_mut() {
        let mut onto = serde_json::Map::new();
        if let Some(pko) = tool_to_pko(tool_name) {
            onto.insert(
                "pko_procedure".to_string(),
                serde_json::Value::String(pko.to_string()),
            );
        }
        if let Some(dc) = tool_to_dc(tool_name) {
            onto.insert(
                "dc_type".to_string(),
                serde_json::Value::String(dc.to_string()),
            );
        }
        if !onto.is_empty() {
            obj.insert("ontology".to_string(), serde_json::Value::Object(onto));
        }
    }
    payload
}
