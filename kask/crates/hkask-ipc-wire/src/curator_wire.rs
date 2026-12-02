//! Shared curator wire contract — canonical server id and registered tool
//! names for `hkask-mcp-curator`.
//!
//! Consumers (such as `crates/agent/src/templates.rs`'s Curator overlay pin)
//! read `CURATOR_TOOL_NAMES` here instead of scraping server source files from
//! disk. The list is pinned against `CuratorServer::tool_router().list_all()`
//! by `curator_wire_tool_names_match_live_router` in `hkask-mcp-curator`.

/// The curator MCP server's id — MUST match its `id` in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS`.
pub const CURATOR_SERVER: &str = "curator";

/// Every tool registered on `CuratorServer::tool_router()`, sorted
/// alphabetically.
pub const CURATOR_TOOL_NAMES: &[&str] = &[
    "curator_algedonic_log",
    "curator_citation_staleness_sweep",
    "curator_consult",
    "curator_federated_search",
    "curator_list_skill_use_issues",
    "curator_memory_backfill_embeddings",
    "curator_memory_dedup",
    "curator_memory_extract",
    "curator_memory_prune",
    "curator_memory_recall",
    "curator_ping",
    "curator_report_skill_use_issue",
    "curator_resolve_skill_use_issue",
    "curator_semantic_search",
    "memory_insert",
    "memory_resolve_contradiction",
    "memory_update",
    "reg_query",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curator_tool_names_are_sorted_and_unique() {
        assert_eq!(CURATOR_SERVER, "curator");
        assert!(!CURATOR_TOOL_NAMES.is_empty());
        for pair in CURATOR_TOOL_NAMES.windows(2) {
            assert!(
                pair[0] < pair[1],
                "CURATOR_TOOL_NAMES must be strictly sorted: {} >= {}",
                pair[0],
                pair[1]
            );
        }
    }
}
