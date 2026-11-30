//! Shared scenarios wire contract — canonical server id and registered tool
//! names for `hkask-mcp-scenarios`.
//!
//! `crates/scenarios_panel` reads `SCENARIOS_SERVER` and `SCENARIOS_TOOL_NAMES`
//! here rather than depending on the `hkask-mcp-scenarios` server crate,
//! keeping zero production `*_panel -> hkask-mcp-*` Cargo edges (P12.1).
//! The list is pinned against `ScenariosServer::combined_router().list_all()`
//! by `scenarios_wire_tool_names_match_live_router` in `hkask-mcp-scenarios`.

/// The scenarios MCP server's id — MUST match its `id` in
/// `kask_bridge::mcp_servers::BUILT_IN_MCP_SERVERS`.
pub const SCENARIOS_SERVER: &str = "scenarios";

/// Every tool registered on `ScenariosServer::combined_router()`, sorted
/// alphabetically.
pub const SCENARIOS_TOOL_NAMES: &[&str] = &[
    "forecast_list",
    "forecast_persist",
    "forecast_record",
    "market_score_rationale",
    "mcda_weight_score",
    "scenario_assess",
    "scenario_brainstorm",
    "scenario_build",
    "scenario_calibrate",
    "scenario_calibration",
    "scenario_cross_validate",
    "scenario_declare",
    "scenario_forecast_list",
    "scenario_frame",
    "scenario_frame_document",
    "scenario_from_markets_set",
    "scenario_project_delete",
    "scenario_project_get",
    "scenario_project_list",
    "scenario_project_update",
    "scenario_propagate",
    "scenario_quantify",
    "scenario_recompute_posteriors",
    "scenario_risk_measure",
    "scenario_score",
    "scenario_status",
    "scenario_synthesize",
    "scenario_triage",
    "scenario_update",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenarios_tool_names_are_sorted_and_unique() {
        assert_eq!(SCENARIOS_SERVER, "scenarios");
        assert!(!SCENARIOS_TOOL_NAMES.is_empty());
        for pair in SCENARIOS_TOOL_NAMES.windows(2) {
            assert!(
                pair[0] < pair[1],
                "SCENARIOS_TOOL_NAMES must be strictly sorted: {} >= {}",
                pair[0],
                pair[1]
            );
        }
    }
}
