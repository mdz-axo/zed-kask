#![forbid(unsafe_code)]
#![warn(clippy::let_underscore_future)]
//! `hkask-mcp-zotero` — Zotero Data Service MCP server.
//!
//! Exposes 6 narrow tools mapping 1-to-1 onto `hkask-zotero` plus subscription
//! management (`kask/docs/plans/zotero-data-service-integration-2026-12-28.md` §4.5):
//! 1. `zotero_search`
//! 2. `zotero_get_item`
//! 3. `zotero_export_citations`
//! 4. `zotero_subscription_manage`
//! 5. `zotero_sync_delta`
//! 6. `zotero_publish_manifest`

use tokio as _;

pub mod ontology;
pub mod server;

pub use server::run;

pub const TOOL_NAMES: &[&str] = &[
    "zotero_export_citations",
    "zotero_get_item",
    "zotero_publish_manifest",
    "zotero_search",
    "zotero_subscription_manage",
    "zotero_sync_delta",
];

#[cfg(test)]
mod tool_surface_tests {
    use super::TOOL_NAMES;
    use hkask_mcp_test_support::forwarded_tool_description as forwarded;

    hkask_mcp_server::tool_surface_pin!(
        crate::server::ZoteroServer::zotero_router(),
        "zotero_router",
        6,
        tool_surface_is_exactly_6_registered_tools,
    );

    #[test]
    fn descriptions_lead_with_a_complete_sentence() {
        for tool in crate::server::ZoteroServer::zotero_router().list_all() {
            let desc = tool.description.as_deref().unwrap_or_default();
            let lead = forwarded(desc);
            assert!(
                lead.ends_with('.') && !lead.ends_with("..."),
                "{}: forwarded description cut mid-sentence: {lead:?}",
                tool.name
            );
            assert!(
                lead.len() >= 40 && !lead.contains("e.g"),
                "{}: forwarded description too short or has abbreviation: {lead:?}",
                tool.name
            );
        }
    }

    #[test]
    fn dual_axis_covers_all_registered_tools() {
        for tool in crate::server::ZoteroServer::zotero_router().list_all() {
            assert!(
                crate::ontology::tool_to_pko(&tool.name).is_some(),
                "missing PKO mapping for {}",
                tool.name
            );
            assert!(
                crate::ontology::tool_to_dc(&tool.name).is_some(),
                "missing DC/BIBO mapping for {}",
                tool.name
            );
        }
    }
}
