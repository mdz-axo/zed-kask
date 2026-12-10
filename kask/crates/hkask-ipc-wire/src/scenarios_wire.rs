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

// ── Project read-model wire DTOs ────────────────────────────────────────────
//
// `scenario_project_list` and `scenario_project_get` build these typed
// envelopes instead of anonymous `json!` objects, so the server's read-model
// field names and types are checked at compile time. The shapes mirror the
// prior `json!` construction exactly: optional fields still serialize as
// `null` (no `skip_serializing_if`), and enum-like values stay
// `serde_json::Value` because the server-private enums/records they come from
// cannot be named across the wire crate boundary.

/// One project row in `scenario_project_list`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectSummaryWire {
    pub project_id: String,
    pub subject: String,
    pub has_framing: bool,
    pub focal_question: Option<String>,
    pub action_deadline: Option<String>,
    pub time_horizon: Option<serde_json::Value>,
    pub scenario_type: Option<serde_json::Value>,
    pub event_count: usize,
    pub joint_probability: Option<f64>,
    pub linked_board_id: Option<String>,
    pub linked_goal_id: Option<String>,
    pub indicator_count: usize,
    pub pending_forecasts: usize,
    pub overdue_forecasts: usize,
    pub resolved_forecasts: usize,
    pub created_at: String,
    pub updated_at: String,
    pub last_tree_at: Option<String>,
}

/// The `scenario_project_list` response envelope.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectListResponseWire {
    pub projects: Vec<ProjectSummaryWire>,
    pub count: usize,
    pub changes: u64,
    pub store_errors: Vec<String>,
    pub provenance: serde_json::Value,
}

/// The `scenario_project_get` response envelope.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectDetailWire {
    pub project_id: String,
    pub subject: String,
    pub framing_document: Option<serde_json::Value>,
    pub last_tree: Option<ProjectTreeWire>,
    pub last_tree_at: Option<String>,
    pub linked_board_id: Option<String>,
    pub linked_goal_id: Option<String>,
    pub indicators: Vec<serde_json::Value>,
    pub update_history: Vec<serde_json::Value>,
    pub forecasts: Vec<ProjectForecastWire>,
    pub calibration: Option<ProjectCalibrationWire>,
    pub created_at: String,
    pub updated_at: String,
    pub changes: u64,
    pub provenance: serde_json::Value,
}

/// The quantified event tree carried by `scenario_project_get`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectTreeWire {
    pub subject: String,
    pub time_horizon: serde_json::Value,
    pub scenario_type: serde_json::Value,
    pub event_count: usize,
    pub joint_probability: f64,
    pub root_ids: Vec<String>,
    pub topo_order: Vec<String>,
    pub approximation_note: Option<String>,
    pub nodes: Vec<ProjectTreeNodeWire>,
}

/// One node of the quantified event tree.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectTreeNodeWire {
    pub id: String,
    pub name: String,
    pub question: String,
    pub deadline: String,
    pub time_horizon: serde_json::Value,
    pub scenario_type: serde_json::Value,
    pub subject: String,
    pub probability: f64,
    pub marginal_probability: f64,
    pub certainty_distance: f64,
    pub certainty_tier: serde_json::Value,
    pub basis: Option<String>,
    pub depends_on: Vec<EventDependencyWire>,
    pub sub_questions: Vec<SubQuestionWire>,
    pub base_rate: Option<f64>,
    pub reference_class: Option<String>,
    pub update_count: u64,
}

/// One conditional dependency edge on a tree node.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct EventDependencyWire {
    pub parent_event_ids: Vec<String>,
    pub conditionals: Vec<f64>,
}

/// One Fermi sub-question on a tree node.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SubQuestionWire {
    pub question: String,
    pub estimate: f64,
    pub confidence: f64,
}

/// One forecast row in the shared read-model shape used by
/// `scenario_forecast_list` and `scenario_project_get`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectForecastWire {
    pub forecast_id: String,
    pub event_id: String,
    pub event_name: String,
    pub subject: String,
    pub probability: f64,
    pub deadline: Option<String>,
    pub declared_at: Option<String>,
    pub resolution_at: Option<String>,
    pub resolver: Option<String>,
    pub outcome: Option<bool>,
    pub resolved_at: Option<String>,
    pub is_prospective: bool,
    pub is_overdue: bool,
}

/// The subject-level calibration summary carried by `scenario_project_get`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectCalibrationWire {
    pub total_forecasts: u64,
    pub resolved_forecasts: u64,
    pub unscored_resolved_forecasts: u64,
    pub overall_brier: f64,
    pub signed_probability_error: Option<f64>,
    pub signed_probability_error_sample_count: u64,
    pub signed_probability_error_qualifying_bins: Vec<String>,
    pub signed_probability_error_bin_min_count: u64,
    pub evidence_status: String,
}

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
