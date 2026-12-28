//! Data models and pure projection logic for `scenarios_panel`.
//!
//! All three Browse views (Scenario Kanban, Event-Tree DAG, Chronological
//! Timeline) project the same `ProjectDetail` snapshot fetched from
//! `hkask-mcp-scenarios`, optionally joined with a linked `kata-kanban` board.
//! Keeping classification, sorting, and drift detection pure makes every edge
//! case unit-testable without a GPUI `Workspace`.
//!
//! ## Reference Model
//!
//! - Scenario planning lifecycle, framing, and assessment semantics are
//!   anchored to Chermack, Lynham & Ruona (2001) and Schwartz (*The Art of the
//!   Long View*) in `zk-ref-open` (`chermack-2011-carrier-wikipedia.html`),
//!   matching the `hkask-mcp-scenarios` server's domain model.
//! - Keeping projection, drift detection, and view classification pure and
//!   UI-free follows Parnas/Ousterhout deep-module information hiding
//!   (`zk-ref-open`: `ousterhout-posd-deep-modules.md`). The three-view GPUI
//!   layout and Steer mode wiring are project-local UI design.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use chrono::{DateTime, NaiveDate, Utc};
use hkask_graph_widget::block::{DependencyBody, GraphBlockBody, NodeBody};
use serde::{Deserialize, Serialize};

/// MCP server id for `hkask-mcp-scenarios` (matches `BUILT_IN_MCP_SERVERS`).
pub use hkask_ipc_wire::scenarios_wire::SCENARIOS_SERVER;

/// Active view inside Browse mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScenarioViewKind {
    Kanban,
    EventTree,
    Timeline,
}

// ── Server response shapes ─────────────────────────────────────────────────

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProjectListResponse {
    #[serde(default)]
    pub projects: Vec<ProjectSummary>,
    #[serde(default)]
    pub changes: u64,
    #[serde(default)]
    pub store_errors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ProjectSummary {
    pub project_id: String,
    pub subject: String,
    #[serde(default)]
    pub has_framing: bool,
    #[serde(default)]
    pub focal_question: Option<String>,
    #[serde(default)]
    pub action_deadline: Option<String>,
    #[serde(default)]
    pub time_horizon: Option<String>,
    #[serde(default)]
    pub scenario_type: Option<String>,
    #[serde(default)]
    pub event_count: usize,
    #[serde(default)]
    pub joint_probability: Option<f64>,
    #[serde(default)]
    pub linked_board_id: Option<String>,
    #[serde(default)]
    pub linked_goal_id: Option<String>,
    #[serde(default)]
    pub indicator_count: usize,
    #[serde(default)]
    pub pending_forecasts: usize,
    #[serde(default)]
    pub overdue_forecasts: usize,
    #[serde(default)]
    pub resolved_forecasts: usize,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub last_tree_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProjectDetail {
    pub project_id: String,
    pub subject: String,
    #[serde(default)]
    pub framing_document: Option<FramingDocumentView>,
    #[serde(default)]
    pub last_tree: Option<EventTreeView>,
    #[serde(default)]
    pub last_tree_at: Option<String>,
    #[serde(default)]
    pub linked_board_id: Option<String>,
    #[serde(default)]
    pub linked_goal_id: Option<String>,
    #[serde(default)]
    pub indicators: Vec<IndicatorView>,
    #[serde(default)]
    pub update_history: Vec<BeliefUpdateView>,
    #[serde(default)]
    pub forecasts: Vec<ForecastView>,
    #[serde(default)]
    pub calibration: Option<CalibrationView>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub changes: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct FramingDocumentView {
    #[serde(default)]
    pub focal_question: String,
    #[serde(default)]
    pub decision_at_stake: String,
    #[serde(default)]
    pub time_horizon: String,
    #[serde(default)]
    pub action_deadline: Option<String>,
    #[serde(default)]
    pub in_scope: Vec<String>,
    #[serde(default)]
    pub out_of_scope: Vec<String>,
    #[serde(default)]
    pub stakeholders: Vec<FramingStakeholderView>,
    #[serde(default)]
    pub use_case: String,
    #[serde(default)]
    pub success_criteria: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub surfaced_assumptions: Vec<String>,
    #[serde(default)]
    pub exploration_prompts: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct FramingStakeholderView {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub primary_concern: String,
    #[serde(default)]
    pub likely_blind_spots: Vec<String>,
    #[serde(default = "default_include_as_persona")]
    pub include_as_persona: bool,
}

fn default_include_as_persona() -> bool {
    true
}

/// Build the complete answers document required by `scenario_frame_document`.
/// The server replaces the stored framing document, so an edit must carry
/// every field that the charter form does not edit.
pub fn framing_answers_for_charter_edit(
    framing: &FramingDocumentView,
    focal_question: &str,
    decision_at_stake: &str,
    time_horizon: &str,
    action_deadline: &str,
) -> serde_json::Value {
    let mut answers = serde_json::json!({
        "focal_question": focal_question,
        "decision_at_stake": decision_at_stake,
        "time_horizon": if time_horizon.is_empty() { "strategic" } else { time_horizon },
        "in_scope": framing.in_scope,
        "out_of_scope": framing.out_of_scope,
        "stakeholders": framing.stakeholders,
        "use_case": if framing.use_case.is_empty() { "landscape_exploration" } else { framing.use_case.as_str() },
        "success_criteria": framing.success_criteria,
        "constraints": framing.constraints,
        "surfaced_assumptions": framing.surfaced_assumptions,
        "exploration_prompts": framing.exploration_prompts,
    });
    if !action_deadline.is_empty() {
        answers["action_deadline"] = serde_json::Value::String(action_deadline.to_string());
    }
    answers
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct EventTreeView {
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub time_horizon: String,
    #[serde(default)]
    pub scenario_type: String,
    #[serde(default)]
    pub event_count: usize,
    #[serde(default)]
    pub joint_probability: f64,
    #[serde(default)]
    pub root_ids: Vec<String>,
    #[serde(default)]
    pub topo_order: Vec<String>,
    #[serde(default)]
    pub approximation_note: Option<String>,
    #[serde(default)]
    pub nodes: Vec<EventNodeView>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
pub struct DependencyView {
    #[serde(default)]
    pub parent_event_ids: Vec<String>,
    #[serde(default)]
    pub conditionals: Vec<f64>,
}

/// The exact description marker written when a scenario event is linked to a
/// kata-kanban task (`create_linked_kanban_task`).
pub const LINKED_EVENT_MARKER: &str = "Linked scenario event:";

/// Extract the event id from a linked task's description. Only the exact
/// marker line counts; substring matching would confuse `e1` with `e10`.
pub fn linked_event_id_from_description(description: &str) -> Option<&str> {
    description.lines().find_map(|line| {
        line.trim()
            .strip_prefix(LINKED_EVENT_MARKER)
            .map(str::trim)
            .filter(|id| !id.is_empty())
    })
}

/// Snapshot of the values an edit-event form was opened with. Submit uses
/// this to distinguish "field untouched" from "field edited", so a
/// name-only save preserves probabilities and dependency groups exactly
/// instead of round-tripping them through display strings.
#[derive(Debug, Clone)]
pub struct EditEventOriginals {
    pub probability: f64,
    pub probability_text: String,
    pub depends_on: Vec<DependencyView>,
    pub parent_text: String,
    pub p_no_text: String,
    pub p_yes_text: String,
    pub p_no_value: Option<f64>,
    pub p_yes_value: Option<f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SubQuestionView {
    pub question: String,
    pub estimate: f64,
    pub confidence: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EventNodeView {
    pub id: String,
    pub name: String,
    pub question: String,
    pub deadline: String,
    #[serde(default)]
    pub time_horizon: String,
    #[serde(default)]
    pub scenario_type: String,
    #[serde(default)]
    pub subject: String,
    pub probability: f64,
    pub marginal_probability: f64,
    #[serde(default)]
    pub certainty_distance: f64,
    #[serde(default)]
    pub certainty_tier: String,
    #[serde(default)]
    pub basis: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<DependencyView>,
    #[serde(default)]
    pub sub_questions: Vec<SubQuestionView>,
    #[serde(default)]
    pub base_rate: Option<f64>,
    #[serde(default)]
    pub reference_class: Option<String>,
    #[serde(default)]
    pub update_count: u64,
}

impl EventNodeView {
    /// Serialize back to the exact `ScenarioEvent` wire shape accepted by
    /// `scenario_propagate`, `scenario_recompute_posteriors`, `scenario_declare`,
    /// and `scenario_score`.
    pub fn to_scenario_event_json(&self) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "name": self.name,
            "question": self.question,
            "deadline": self.deadline,
            "time_horizon": if self.time_horizon.is_empty() { "strategic" } else { &self.time_horizon },
            "scenario_type": if self.scenario_type.is_empty() { "strategic_decision" } else { &self.scenario_type },
            "subject": self.subject,
            "probability": self.probability,
            "basis": self.basis,
            "depends_on": self.depends_on,
            "sub_questions": self.sub_questions,
            "base_rate": self.base_rate,
            "reference_class": self.reference_class,
            "update_count": self.update_count,
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct IndicatorView {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub target_event_id: Option<String>,
    #[serde(default = "default_watching")]
    pub status: String,
    #[serde(default)]
    pub note: Option<String>,
}

fn default_watching() -> String {
    "watching".to_string()
}

impl IndicatorView {
    /// Cycle signpost status: watching -> triggered -> retired -> watching.
    pub fn next_status(&self) -> &'static str {
        match self.status.as_str() {
            "watching" => "triggered",
            "triggered" => "retired",
            _ => "watching",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BeliefUpdateView {
    pub timestamp: String,
    pub method: String,
    pub event_id: String,
    pub prior: f64,
    pub posterior: f64,
    #[serde(default)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ForecastView {
    pub forecast_id: String,
    pub event_id: String,
    pub event_name: String,
    pub subject: String,
    pub probability: f64,
    #[serde(default)]
    pub deadline: String,
    #[serde(default)]
    pub declared_at: String,
    #[serde(default)]
    pub resolution_at: String,
    #[serde(default)]
    pub resolver: String,
    #[serde(default)]
    pub outcome: Option<bool>,
    #[serde(default)]
    pub resolved_at: Option<String>,
    #[serde(default)]
    pub is_prospective: bool,
    #[serde(default)]
    pub is_overdue: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CalibrationView {
    #[serde(default)]
    pub total_forecasts: u64,
    #[serde(default)]
    pub resolved_forecasts: u64,
    #[serde(default)]
    pub overall_brier: f64,
    #[serde(default)]
    pub signed_probability_error: Option<f64>,
    #[serde(default)]
    pub evidence_status: String,
}

/// Minimal task row read from `kata-kanban`'s `kanban_task_list` for drift detection.
#[derive(Debug, Clone, Deserialize)]
pub struct LinkedKanbanTask {
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub description: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LinkedTaskListResponse {
    #[serde(default)]
    pub tasks: Vec<LinkedKanbanTask>,
}

// ── Conversion to GraphWidget ──────────────────────────────────────────────

pub fn event_tree_to_graph_body(tree: &EventTreeView) -> GraphBlockBody {
    GraphBlockBody {
        viz: Some("event_tree".to_string()),
        subject: Some(tree.subject.clone()),
        joint_probability: Some(tree.joint_probability),
        approximation_note: tree.approximation_note.clone(),
        nodes: tree
            .nodes
            .iter()
            .map(|n| NodeBody {
                id: n.id.clone(),
                name: Some(n.name.clone()),
                question: Some(n.question.clone()),
                marginal_probability: Some(n.marginal_probability),
                depends_on: n
                    .depends_on
                    .iter()
                    .map(|d| DependencyBody {
                        parent_event_ids: d.parent_event_ids.clone(),
                        conditionals: d.conditionals.clone(),
                    })
                    .collect(),
                parents: Vec::new(),
            })
            .collect(),
    }
}

// ── View 1: Scenario Kanban classification ─────────────────────────────────

/// Hybrid Scenario Kanban columns:
/// - Columns 0..3 are WIP-limited active work columns (Anderson/Ohno pull system).
/// - Columns 3..6 are unbounded clock-driven monitoring/resolution/archive bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScenarioKanbanColumn {
    FrameAndTriage,
    ModelAndCalibrate,
    SignOffAndDeclare,
    LiveMonitoring,
    DueForResolution,
    ResolvedAndAssessed,
}

impl ScenarioKanbanColumn {
    pub const ALL: [Self; 6] = [
        Self::FrameAndTriage,
        Self::ModelAndCalibrate,
        Self::SignOffAndDeclare,
        Self::LiveMonitoring,
        Self::DueForResolution,
        Self::ResolvedAndAssessed,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::FrameAndTriage => "1. Frame & Triage",
            Self::ModelAndCalibrate => "2. Model & Calibrate",
            Self::SignOffAndDeclare => "3. Sign-Off & Declare",
            Self::LiveMonitoring => "4. Live Monitoring",
            Self::DueForResolution => "5. Due / Resolution",
            Self::ResolvedAndAssessed => "6. Resolved",
        }
    }

    pub fn wip_limit(self) -> Option<usize> {
        match self {
            Self::FrameAndTriage => Some(3),
            Self::ModelAndCalibrate => Some(3),
            Self::SignOffAndDeclare => Some(2),
            Self::LiveMonitoring | Self::DueForResolution | Self::ResolvedAndAssessed => None,
        }
    }

    pub fn is_watch_band(self) -> bool {
        matches!(
            self,
            Self::LiveMonitoring | Self::DueForResolution | Self::ResolvedAndAssessed
        )
    }
}

/// One card projected onto the Scenario Kanban view.
#[derive(Debug, Clone)]
pub struct ScenarioKanbanCard {
    pub event_id: String,
    pub name: String,
    pub question: String,
    pub deadline: String,
    pub live_probability: f64,
    pub declared_probability: Option<f64>,
    pub forecast_id: Option<String>,
    pub resolver: Option<String>,
    pub outcome: Option<bool>,
    pub basis: Option<String>,
    pub update_count: u64,
    pub is_overdue: bool,
    pub column: ScenarioKanbanColumn,
}

/// The latest declared forecast per event — the one selection rule shared by
/// the Kanban and timeline projections.
fn latest_forecasts_by_event(detail: &ProjectDetail) -> HashMap<&str, &ForecastView> {
    let mut forecast_by_event: HashMap<&str, &ForecastView> = HashMap::new();
    for f in &detail.forecasts {
        forecast_by_event
            .entry(f.event_id.as_str())
            .and_modify(|existing| {
                if f.declared_at > existing.declared_at {
                    *existing = f;
                }
            })
            .or_insert(f);
    }
    forecast_by_event
}

/// Project a `ProjectDetail` into Scenario Kanban cards without duplicating state.
pub fn build_kanban_cards(detail: &ProjectDetail, now: DateTime<Utc>) -> Vec<ScenarioKanbanCard> {
    let forecast_by_event = latest_forecasts_by_event(detail);

    let Some(tree) = &detail.last_tree else {
        return Vec::new();
    };

    tree.nodes
        .iter()
        .map(|node| {
            let forecast = forecast_by_event.get(node.id.as_str()).copied();
            let (column, is_overdue) = match forecast {
                Some(f) if f.outcome.is_some() => {
                    (ScenarioKanbanColumn::ResolvedAndAssessed, false)
                }
                Some(f) => {
                    let overdue = f.is_overdue
                        || DateTime::parse_from_rfc3339(&f.resolution_at)
                            .is_ok_and(|cutoff| now >= cutoff.with_timezone(&Utc));
                    if overdue {
                        (ScenarioKanbanColumn::DueForResolution, true)
                    } else {
                        (ScenarioKanbanColumn::LiveMonitoring, false)
                    }
                }
                None => {
                    if !node.sub_questions.is_empty() || node.base_rate.is_some() {
                        (ScenarioKanbanColumn::SignOffAndDeclare, false)
                    } else {
                        (ScenarioKanbanColumn::ModelAndCalibrate, false)
                    }
                }
            };
            ScenarioKanbanCard {
                event_id: node.id.clone(),
                name: node.name.clone(),
                question: node.question.clone(),
                deadline: node.deadline.clone(),
                live_probability: node.marginal_probability,
                declared_probability: forecast.map(|f| f.probability),
                forecast_id: forecast.map(|f| f.forecast_id.clone()),
                resolver: forecast.map(|f| f.resolver.clone()),
                outcome: forecast.and_then(|f| f.outcome),
                basis: node.basis.clone(),
                update_count: node.update_count,
                is_overdue,
                column,
            }
        })
        .collect()
}

// ── View 3: Chronological Timeline projection ──────────────────────────────

#[derive(Debug, Clone)]
pub struct TimelineItem {
    pub event_id: String,
    pub name: String,
    pub question: String,
    pub deadline: String,
    pub horizon: String,
    pub live_probability: f64,
    pub declared_probability: Option<f64>,
    pub forecast_id: Option<String>,
    pub resolver: Option<String>,
    pub outcome: Option<bool>,
    pub update_count: u64,
    pub is_overdue: bool,
    pub is_approaching: bool,
    pub causal_inversion_warning: Option<String>,
}

/// Project events into chronological order with approaching/overdue flags and
/// causal-inversion checks (when a child event's deadline precedes its parent's).
pub fn build_timeline_items(detail: &ProjectDetail, today: NaiveDate) -> Vec<TimelineItem> {
    let Some(tree) = &detail.last_tree else {
        return Vec::new();
    };
    let forecast_by_event = latest_forecasts_by_event(detail);
    let deadline_by_id: HashMap<&str, NaiveDate> = tree
        .nodes
        .iter()
        .filter_map(|n| {
            NaiveDate::parse_from_str(&n.deadline, "%Y-%m-%d")
                .ok()
                .map(|d| (n.id.as_str(), d))
        })
        .collect();

    let mut items: Vec<TimelineItem> = tree
        .nodes
        .iter()
        .map(|node| {
            let forecast = forecast_by_event.get(node.id.as_str()).copied();
            let parsed_deadline = NaiveDate::parse_from_str(&node.deadline, "%Y-%m-%d").ok();
            let outcome = forecast.and_then(|f| f.outcome);
            let is_overdue = outcome.is_none()
                && (forecast.is_some_and(|f| f.is_overdue)
                    || parsed_deadline.is_some_and(|d| d <= today));
            let is_approaching = outcome.is_none()
                && !is_overdue
                && parsed_deadline.is_some_and(|d| {
                    let days = (d - today).num_days();
                    (1..=14).contains(&days)
                });

            let causal_inversion_warning = parsed_deadline.and_then(|child_d| {
                node.depends_on
                    .iter()
                    .flat_map(|dep| dep.parent_event_ids.iter())
                    .find_map(|pid| {
                        deadline_by_id.get(pid.as_str()).and_then(|parent_d| {
                            if child_d < *parent_d {
                                Some(format!(
                                    "deadline {} precedes parent '{}' ({})",
                                    child_d, pid, parent_d
                                ))
                            } else {
                                None
                            }
                        })
                    })
            });

            TimelineItem {
                event_id: node.id.clone(),
                name: node.name.clone(),
                question: node.question.clone(),
                deadline: node.deadline.clone(),
                horizon: if node.time_horizon.is_empty() {
                    tree.time_horizon.clone()
                } else {
                    node.time_horizon.clone()
                },
                live_probability: node.marginal_probability,
                declared_probability: forecast.map(|f| f.probability),
                forecast_id: forecast.map(|f| f.forecast_id.clone()),
                resolver: forecast.map(|f| f.resolver.clone()),
                outcome,
                update_count: node.update_count,
                is_overdue,
                is_approaching,
                causal_inversion_warning,
            }
        })
        .collect();

    items.sort_by(|a, b| {
        a.deadline
            .cmp(&b.deadline)
            .then_with(|| a.event_id.cmp(&b.event_id))
    });
    items
}

// ── Edge case (e): Linked Kanban Board Drift Detection ─────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriftKind {
    /// Scenario event has no matching task on the linked Kanban board.
    MissingKanbanTask { event_id: String, question: String },
    /// Linked Kanban task is Done, but the scenario event has no recorded outcome.
    TaskDoneButEventUnresolved {
        event_id: String,
        task_title: String,
    },
    /// Scenario event has a recorded outcome, but its linked Kanban task is not Done.
    EventResolvedButTaskOpen {
        event_id: String,
        task_status: String,
    },
}

impl DriftKind {
    pub fn summary(&self) -> String {
        match self {
            Self::MissingKanbanTask { event_id, .. } => {
                format!("Event '{event_id}' has no linked Kanban task")
            }
            Self::TaskDoneButEventUnresolved {
                event_id,
                task_title,
            } => format!(
                "Task '{task_title}' is Done, but scenario event '{event_id}' has no recorded outcome"
            ),
            Self::EventResolvedButTaskOpen {
                event_id,
                task_status,
            } => format!(
                "Scenario event '{event_id}' is resolved, but its linked task is still '{task_status}'"
            ),
        }
    }
}

/// Detect divergence between a `ScenarioProject`'s events/forecasts and its
/// linked `kata-kanban` board's tasks. Matches tasks by exact event question
/// or by the exact `Linked scenario event: <id>` marker in the description.
pub fn detect_linked_board_drift(
    detail: &ProjectDetail,
    tasks: &[LinkedKanbanTask],
) -> Vec<DriftKind> {
    let Some(tree) = &detail.last_tree else {
        return Vec::new();
    };
    let resolved_events: HashSet<&str> = detail
        .forecasts
        .iter()
        .filter(|f| f.outcome.is_some())
        .map(|f| f.event_id.as_str())
        .collect();

    let mut drifts = Vec::new();
    for node in &tree.nodes {
        let matched = tasks.iter().find(|t| {
            t.title == node.question
                || t.description
                    .as_deref()
                    .and_then(linked_event_id_from_description)
                    == Some(node.id.as_str())
        });
        let is_resolved = resolved_events.contains(node.id.as_str());
        match matched {
            None => drifts.push(DriftKind::MissingKanbanTask {
                event_id: node.id.clone(),
                question: node.question.clone(),
            }),
            Some(task) if task.status == "done" && !is_resolved => {
                drifts.push(DriftKind::TaskDoneButEventUnresolved {
                    event_id: node.id.clone(),
                    task_title: task.title.clone(),
                });
            }
            Some(task) if task.status != "done" && is_resolved => {
                drifts.push(DriftKind::EventResolvedButTaskOpen {
                    event_id: node.id.clone(),
                    task_status: task.status.clone(),
                });
            }
            Some(_) => {}
        }
    }
    drifts
}

// ── Root-cause helpers: tree fingerprint, probability parsing, event removal,
//    and stable selection reconciliation ───────────────────────────────────

/// Deterministic fingerprint of `detail.last_tree` so non-tree edits
/// (signposts, linked board, framing edits) never rebuild `GraphWidget` and
/// reset pan/zoom/what-if state.
pub fn tree_fingerprint(detail: &ProjectDetail) -> Option<u64> {
    let tree = detail.last_tree.as_ref()?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    tree.subject.hash(&mut hasher);
    detail.last_tree_at.hash(&mut hasher);
    tree.joint_probability.to_bits().hash(&mut hasher);
    tree.approximation_note.hash(&mut hasher);
    tree.nodes.len().hash(&mut hasher);
    for node in &tree.nodes {
        node.id.hash(&mut hasher);
        node.name.hash(&mut hasher);
        node.question.hash(&mut hasher);
        node.deadline.hash(&mut hasher);
        node.probability.to_bits().hash(&mut hasher);
        node.marginal_probability.to_bits().hash(&mut hasher);
        node.depends_on.len().hash(&mut hasher);
        for dep in &node.depends_on {
            dep.parent_event_ids.hash(&mut hasher);
            for c in &dep.conditionals {
                c.to_bits().hash(&mut hasher);
            }
        }
    }
    Some(hasher.finish())
}

/// Format a probability as a percent string for an edit field. Six decimal
/// places keep the displayed value faithful; an untouched field is detected
/// by string equality and the original `f64` is reused, so the display
/// precision never reaches the wire.
pub fn format_probability_input(probability: f64) -> String {
    let pct = probability * 100.0;
    let mut text = format!("{pct:.6}");
    if text.contains('.') {
        while text.ends_with('0') {
            text.pop();
        }
        if text.ends_with('.') {
            text.pop();
        }
    }
    text.push('%');
    text
}

/// Resolve the probability to persist: reuse the original value when the
/// field text is untouched, otherwise parse the edited text.
pub fn resolve_edited_probability(
    original: &EditEventOriginals,
    prob_raw: &str,
) -> Result<f64, String> {
    if prob_raw == original.probability_text {
        Ok(original.probability)
    } else {
        parse_probability_input(prob_raw)
    }
}

/// Resolve the dependency vector to persist. Untouched dependency fields
/// preserve the original vector verbatim (including multi-parent and
/// multi-group CPTs the form cannot represent). Editing the parent replaces
/// it with one single-parent group; clearing the parent only removes a lone
/// single-parent group, matching the previous guard.
pub fn resolve_edited_depends_on(
    original: &EditEventOriginals,
    parent_raw: &str,
    p_no_raw: &str,
    p_yes_raw: &str,
) -> Result<Vec<DependencyView>, String> {
    let unchanged = parent_raw == original.parent_text
        && p_no_raw == original.p_no_text
        && p_yes_raw == original.p_yes_text;
    if unchanged {
        return Ok(original.depends_on.clone());
    }
    if parent_raw.is_empty() {
        let representable = original.depends_on.len() <= 1
            && original
                .depends_on
                .first()
                .is_none_or(|d| d.parent_event_ids.len() <= 1);
        return Ok(if representable {
            Vec::new()
        } else {
            original.depends_on.clone()
        });
    }
    let p_no = match original.p_no_value {
        Some(value) if p_no_raw == original.p_no_text => value,
        _ => parse_probability_input(p_no_raw)
            .map_err(|msg| format!("P(event | parent NO): {msg}"))?,
    };
    let p_yes = match original.p_yes_value {
        Some(value) if p_yes_raw == original.p_yes_text => value,
        _ => parse_probability_input(p_yes_raw)
            .map_err(|msg| format!("P(event | parent YES): {msg}"))?,
    };
    Ok(vec![DependencyView {
        parent_event_ids: vec![parent_raw.to_string()],
        conditionals: vec![p_no, p_yes],
    }])
}

/// Parse user-entered probability: accepts `"0.65"`, `"65%"`, or `"65"` (for 2..=100).
pub fn parse_probability_input(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Probability is required (e.g. 0.65 or 65%).".to_string());
    }
    let (num_str, is_percent) = if let Some(stripped) = trimmed.strip_suffix('%') {
        (stripped.trim(), true)
    } else {
        (trimmed, false)
    };
    let value: f64 = num_str.parse().map_err(|_| {
        format!("Invalid probability '{trimmed}' — enter a number like 0.65 or 65%.")
    })?;
    if !value.is_finite() {
        return Err(format!("Probability '{trimmed}' must be finite."));
    }
    let prob = if is_percent {
        value / 100.0
    } else if value > 1.0 && value <= 100.0 {
        value / 100.0
    } else {
        value
    };
    if !(0.0..=1.0).contains(&prob) {
        return Err(format!(
            "Probability '{trimmed}' must be between 0 and 1 (or 0% and 100%)."
        ));
    }
    Ok(prob)
}

/// Return the IDs of child events whose `depends_on` references `event_id`.
pub fn dependent_children_of(tree: &EventTreeView, event_id: &str) -> Vec<String> {
    tree.nodes
        .iter()
        .filter(|n| {
            n.id != event_id
                && n.depends_on
                    .iter()
                    .any(|d| d.parent_event_ids.iter().any(|p| p == event_id))
        })
        .map(|n| n.id.clone())
        .collect()
}

/// Remove `event_id` from `tree.nodes` and strip any `depends_on` group on
/// remaining nodes that references `event_id`, returning `ScenarioEvent` JSON
/// ready for `scenario_quantify`.
pub fn remove_event_and_clean_dependents(
    tree: &EventTreeView,
    event_id: &str,
) -> Vec<serde_json::Value> {
    tree.nodes
        .iter()
        .filter(|n| n.id != event_id)
        .map(|n| {
            let mut cleaned = n.clone();
            cleaned
                .depends_on
                .retain(|dep| !dep.parent_event_ids.iter().any(|pid| pid == event_id));
            cleaned.to_scenario_event_json()
        })
        .collect()
}

/// Reconcile `selected_project_id` against a fresh `ProjectSummary` list:
/// keeps the selected project if it still exists, otherwise falls back to the
/// first available project (or `None` when empty).
pub fn reconcile_selected_project(
    selected: Option<&str>,
    projects: &[ProjectSummary],
) -> Option<String> {
    if let Some(id) = selected
        && projects.iter().any(|p| p.project_id == id)
    {
        return Some(id.to_string());
    }
    projects.first().map(|p| p.project_id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_detail() -> ProjectDetail {
        ProjectDetail {
            project_id: "ACME".into(),
            subject: "ACME".into(),
            framing_document: Some(FramingDocumentView {
                focal_question: "Will ACME ship v2?".into(),
                decision_at_stake: "Expand fab".into(),
                time_horizon: "tactical".into(),
                action_deadline: Some("2026-12-15".into()),
                ..Default::default()
            }),
            last_tree: Some(EventTreeView {
                subject: "ACME".into(),
                time_horizon: "tactical".into(),
                scenario_type: "strategic_decision".into(),
                event_count: 2,
                joint_probability: 0.48,
                root_ids: vec!["e1".into()],
                topo_order: vec!["e1".into(), "e2".into()],
                approximation_note: None,
                nodes: vec![
                    EventNodeView {
                        id: "e1".into(),
                        name: "Supplier ready".into(),
                        question: "Is supplier ready by Nov?".into(),
                        deadline: "2026-11-20".into(),
                        time_horizon: "tactical".into(),
                        scenario_type: "strategic_decision".into(),
                        subject: "ACME".into(),
                        probability: 0.6,
                        marginal_probability: 0.6,
                        certainty_distance: 0.2,
                        certainty_tier: "probable".into(),
                        basis: Some("technical_feasibility".into()),
                        depends_on: Vec::new(),
                        sub_questions: Vec::new(),
                        base_rate: Some(0.55),
                        reference_class: None,
                        update_count: 1,
                    },
                    EventNodeView {
                        id: "e2".into(),
                        name: "v2 ships".into(),
                        question: "Does v2 ship by Dec?".into(),
                        deadline: "2026-12-05".into(),
                        time_horizon: "tactical".into(),
                        scenario_type: "strategic_decision".into(),
                        subject: "ACME".into(),
                        probability: 0.5,
                        marginal_probability: 0.56,
                        certainty_distance: 0.12,
                        certainty_tier: "probable".into(),
                        basis: None,
                        depends_on: vec![DependencyView {
                            parent_event_ids: vec!["e1".into()],
                            conditionals: vec![0.2, 0.8],
                        }],
                        sub_questions: Vec::new(),
                        base_rate: None,
                        reference_class: None,
                        update_count: 0,
                    },
                ],
            }),
            last_tree_at: None,
            linked_board_id: Some("board-1".into()),
            linked_goal_id: None,
            indicators: Vec::new(),
            update_history: Vec::new(),
            forecasts: vec![ForecastView {
                forecast_id: "f1".into(),
                event_id: "e1".into(),
                event_name: "Supplier ready".into(),
                subject: "ACME".into(),
                probability: 0.6,
                deadline: "2026-11-20".into(),
                declared_at: "2026-10-01T00:00:00Z".into(),
                resolution_at: "2026-11-20T23:59:59Z".into(),
                resolver: "Supplier report".into(),
                outcome: None,
                resolved_at: None,
                is_prospective: true,
                is_overdue: true,
            }],
            calibration: None,
            created_at: "2026-10-01".into(),
            updated_at: "2026-11-29".into(),
            changes: 3,
        }
    }

    #[test]
    fn kanban_places_overdue_declared_in_due_and_undeclared_in_model() {
        let detail = sample_detail();
        let now = DateTime::parse_from_rfc3339("2026-11-29T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let cards = build_kanban_cards(&detail, now);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].column, ScenarioKanbanColumn::DueForResolution);
        assert!(cards[0].is_overdue);
        assert_eq!(cards[1].column, ScenarioKanbanColumn::ModelAndCalibrate);
    }

    #[test]
    fn timeline_orders_chronologically_and_flags_approaching_and_overdue() {
        let detail = sample_detail();
        let today = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        let items = build_timeline_items(&detail, today);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].event_id, "e1");
        assert!(items[0].is_overdue);
        assert_eq!(items[1].event_id, "e2");
        assert!(items[1].is_approaching);
    }

    #[test]
    fn drift_detection_catches_done_task_without_outcome_and_missing_task() {
        let detail = sample_detail();
        let tasks = vec![LinkedKanbanTask {
            task_id: "t1".into(),
            title: "Is supplier ready by Nov?".into(),
            status: "done".into(),
            description: Some("Linked scenario event: e1".into()),
        }];
        let drifts = detect_linked_board_drift(&detail, &tasks);
        assert_eq!(drifts.len(), 2);
        assert!(matches!(
            drifts[0],
            DriftKind::TaskDoneButEventUnresolved { .. }
        ));
        assert!(matches!(drifts[1], DriftKind::MissingKanbanTask { .. }));
    }

    /// F103: `e1` must not match a task linked to `e10` (or vice versa).
    #[test]
    fn drift_matches_exact_linked_event_id_not_substring() {
        let mut detail = sample_detail();
        let mut e10 = detail.last_tree.as_ref().unwrap().nodes[0].clone();
        e10.id = "e10".into();
        e10.question = "A different question?".into();
        detail.last_tree.as_mut().unwrap().nodes.push(e10);

        let tasks = vec![LinkedKanbanTask {
            task_id: "t10".into(),
            title: "Unrelated task title".into(),
            status: "in_progress".into(),
            description: Some("Linked scenario event: e10".into()),
        }];
        let drifts = detect_linked_board_drift(&detail, &tasks);
        assert!(
            drifts.iter().any(|d| matches!(
                d,
                DriftKind::MissingKanbanTask { event_id, .. } if event_id == "e1"
            )),
            "e1 must not match the e10 task: {drifts:?}"
        );
        assert!(
            !drifts.iter().any(|d| matches!(
                d,
                DriftKind::MissingKanbanTask { event_id, .. } if event_id == "e10"
            )),
            "e10 must match its own linked task: {drifts:?}"
        );
        assert_eq!(
            linked_event_id_from_description("Linked scenario event: e10"),
            Some("e10")
        );
        assert_eq!(
            linked_event_id_from_description("prefix Linked scenario event: e10"),
            None,
            "the marker must start the line"
        );
    }

    /// F025/F104: a name-only save must preserve the original probability
    /// and the full dependency vector, including groups the form cannot
    /// represent.
    #[test]
    fn edit_form_untouched_fields_preserve_original_values() {
        let original = EditEventOriginals {
            probability: 0.6543,
            probability_text: format_probability_input(0.6543),
            depends_on: vec![
                DependencyView {
                    parent_event_ids: vec!["e1".into()],
                    conditionals: vec![0.1234, 0.9876],
                },
                DependencyView {
                    parent_event_ids: vec!["e2".into(), "e3".into()],
                    conditionals: vec![0.1, 0.2, 0.3, 0.4],
                },
            ],
            parent_text: "e1".into(),
            p_no_text: format_probability_input(0.1234),
            p_yes_text: format_probability_input(0.9876),
            p_no_value: Some(0.1234),
            p_yes_value: Some(0.9876),
        };
        assert_eq!(
            resolve_edited_probability(&original, &original.probability_text).unwrap(),
            0.6543
        );
        assert_eq!(
            resolve_edited_depends_on(
                &original,
                &original.parent_text,
                &original.p_no_text,
                &original.p_yes_text,
            )
            .unwrap(),
            original.depends_on
        );
    }

    #[test]
    fn edit_form_replaces_dependencies_only_when_dependency_fields_change() {
        let original = EditEventOriginals {
            probability: 0.5,
            probability_text: format_probability_input(0.5),
            depends_on: vec![DependencyView {
                parent_event_ids: vec!["e1".into()],
                conditionals: vec![0.2, 0.8],
            }],
            parent_text: "e1".into(),
            p_no_text: format_probability_input(0.2),
            p_yes_text: format_probability_input(0.8),
            p_no_value: Some(0.2),
            p_yes_value: Some(0.8),
        };
        // Editing only the parent keeps untouched conditional values.
        let edited =
            resolve_edited_depends_on(&original, "e9", &original.p_no_text, &original.p_yes_text)
                .unwrap();
        assert_eq!(edited.len(), 1);
        assert_eq!(edited[0].parent_event_ids, vec!["e9".to_string()]);
        assert_eq!(edited[0].conditionals, vec![0.2, 0.8]);

        // Clearing the parent removes a lone single-parent group.
        assert!(
            resolve_edited_depends_on(&original, "", "", "")
                .unwrap()
                .is_empty()
        );

        // A multi-group CPT survives an empty parent field (the form cannot
        // represent it, so it must not be silently dropped).
        let mut multi = original;
        multi.depends_on.push(DependencyView {
            parent_event_ids: vec!["e2".into(), "e3".into()],
            conditionals: vec![0.1, 0.2, 0.3, 0.4],
        });
        assert_eq!(
            resolve_edited_depends_on(&multi, "", "", "").unwrap(),
            multi.depends_on
        );
    }

    #[test]
    fn probability_format_is_precise_and_parseable() {
        assert_eq!(format_probability_input(0.6543), "65.43%");
        assert_eq!(format_probability_input(0.6), "60%");
        assert_eq!(format_probability_input(0.1234), "12.34%");
        for value in [0.0, 0.5, 0.6543, 0.9876, 1.0] {
            let text = format_probability_input(value);
            let parsed = parse_probability_input(&text).unwrap();
            assert!(
                (parsed - value).abs() < 1e-9,
                "{value} -> {text} -> {parsed}"
            );
        }
    }

    #[test]
    fn tree_fingerprint_ignores_signpost_edits_and_detects_probability_shifts() {
        let mut detail = sample_detail();
        let fp1 = tree_fingerprint(&detail);
        detail.indicators.push(IndicatorView {
            id: "i1".into(),
            label: "Lead time > 16w".into(),
            target_event_id: Some("e1".into()),
            status: "watching".into(),
            note: None,
        });
        assert_eq!(fp1, tree_fingerprint(&detail));
        detail.last_tree.as_mut().unwrap().nodes[0].marginal_probability = 0.85;
        assert_ne!(fp1, tree_fingerprint(&detail));
    }

    #[test]
    fn remove_event_strips_dangling_parent_references_on_children() {
        let detail = sample_detail();
        let tree = detail.last_tree.as_ref().unwrap();
        assert_eq!(dependent_children_of(tree, "e1"), vec!["e2".to_string()]);
        let remaining = remove_event_and_clean_dependents(tree, "e1");
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0]["id"], "e2");
        assert!(remaining[0]["depends_on"].as_array().unwrap().is_empty());
    }

    #[test]
    fn parse_probability_accepts_decimal_and_percent_and_rejects_invalid() {
        assert!((parse_probability_input("0.65").unwrap() - 0.65).abs() < 1e-9);
        assert!((parse_probability_input("65%").unwrap() - 0.65).abs() < 1e-9);
        assert!((parse_probability_input("65").unwrap() - 0.65).abs() < 1e-9);
        assert!(parse_probability_input("-0.1").is_err());
        assert!(parse_probability_input("150%").is_err());
        assert!(parse_probability_input("abc").is_err());
    }

    #[test]
    fn reconcile_selected_project_falls_back_when_deleted() {
        let projects = vec![
            ProjectSummary {
                project_id: "P1".into(),
                subject: "P1".into(),
                has_framing: true,
                focal_question: None,
                action_deadline: None,
                time_horizon: None,
                scenario_type: None,
                event_count: 0,
                joint_probability: None,
                linked_board_id: None,
                linked_goal_id: None,
                indicator_count: 0,
                pending_forecasts: 0,
                overdue_forecasts: 0,
                resolved_forecasts: 0,
                created_at: String::new(),
                updated_at: String::new(),
                last_tree_at: None,
            },
            ProjectSummary {
                project_id: "P2".into(),
                subject: "P2".into(),
                has_framing: true,
                focal_question: None,
                action_deadline: None,
                time_horizon: None,
                scenario_type: None,
                event_count: 0,
                joint_probability: None,
                linked_board_id: None,
                linked_goal_id: None,
                indicator_count: 0,
                pending_forecasts: 0,
                overdue_forecasts: 0,
                resolved_forecasts: 0,
                created_at: String::new(),
                updated_at: String::new(),
                last_tree_at: None,
            },
        ];
        assert_eq!(
            reconcile_selected_project(Some("P2"), &projects).as_deref(),
            Some("P2")
        );
        assert_eq!(
            reconcile_selected_project(Some("DELETED"), &projects).as_deref(),
            Some("P1")
        );
        assert_eq!(reconcile_selected_project(Some("P1"), &[]), None);
    }
}
