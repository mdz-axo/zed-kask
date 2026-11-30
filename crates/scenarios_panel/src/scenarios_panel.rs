#![forbid(unsafe_code)]
//! Scenarios Panel — a center-pane `Item` for building, maintaining, and
//! evolving scenario projects backed by `hkask-mcp-scenarios`.
//!
//! Composes three synchronized Browse views over one `ProjectDetail` snapshot:
//! - View 1: Scenario Kanban (WIP-limited active work columns + unbounded
//!   clock-driven Live Monitoring / Due / Resolved bands + linked board drift)
//! - View 2: Event-Tree DAG (embeds `hkask-graph-widget::GraphWidget` with
//!   before-and-after probability deltas, plain-language If-Then rules, and
//!   one-click Commit Update to `scenario_propagate` / `scenario_recompute_posteriors`)
//! - View 3: Chronological Timeline (horizon lanes, Today + decision deadline,
//!   overdue alerts, early-warning signposts, and belief-update history rail)
//!
//! Alongside Browse, Steer mode opens a cross-domain curator conversation
//! framed around `hkask-mcp-scenarios` and the `scenario-planning` /
//! `superforecasting` / `kanban-task-management` skills.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Render, SharedString,
    Task, WeakEntity, Window, actions,
};
use hkask_graph_widget::block::EvidenceKind;
use hkask_graph_widget::{EvidenceCommitItem, GraphWidget};
use hkask_ipc_wire::kanban_wire::KANBAN_SERVER_NAME;
use hkask_steer::{SteerContext, SteerSurface};
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use picker::{Picker, popover_menu::PickerPopoverMenu};
use ui::{
    Button, ButtonStyle, Icon, IconButton, IconName, IconSize, PopoverMenuHandle,
    ToggleButtonGroup, ToggleButtonGroupSize, ToggleButtonGroupStyle, ToggleButtonSimple, Tooltip,
    prelude::*,
};
use workspace::{
    Workspace,
    item::{Item, ItemEvent, SerializableItem},
    register_serializable_item,
};

mod forms;
mod kanban_view;
pub mod model;
mod project_picker;
mod timeline_view;

use forms::{ActiveScenarioForm, render_active_form, single_line_editor};
use model::{
    DriftKind, IndicatorView, LinkedKanbanTask, LinkedTaskListResponse, ProjectDetail,
    ProjectListResponse, ProjectSummary, SCENARIOS_SERVER, ScenarioViewKind,
    detect_linked_board_drift, event_tree_to_graph_body,
};
use project_picker::{PickerProject, ProjectPickerDelegate};

const PROJECT_LIST_TOOL: &str = "scenario_project_list";
const PROJECT_GET_TOOL: &str = "scenario_project_get";
const PROJECT_UPDATE_TOOL: &str = "scenario_project_update";
const PROPAGATE_TOOL: &str = "scenario_propagate";
const RECOMPUTE_POSTERIORS_TOOL: &str = "scenario_recompute_posteriors";
const DECLARE_TOOL: &str = "scenario_declare";
const SCORE_TOOL: &str = "scenario_score";
const KANBAN_TASK_LIST_TOOL: &str = "kanban_task_list";
const KANBAN_TASK_CREATE_TOOL: &str = "kanban_task_create";

const REFRESH_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    Browse,
    Steer,
}

actions!(
    scenarios_panel,
    [
        /// Opens a Scenarios Panel if none is open, else focuses the existing one.
        Toggle,
        /// Focuses an existing Scenarios Panel (no-op if none is open).
        ToggleFocus,
    ]
);

/// Status bar button for toggling the Scenarios Panel.
pub type ScenariosPanelButton = hkask_panel_ui::PanelToggleButton<Toggle>;

pub fn panel_button() -> ScenariosPanelButton {
    hkask_panel_ui::PanelToggleButton::new(
        "scenarios-panel-button",
        IconName::Sparkle,
        "Scenarios",
        "Toggle Scenarios Panel",
        Toggle,
    )
}

pub fn init(cx: &mut App) {
    register_serializable_item::<ScenariosPanel>(cx);
    hkask_panel_ui::register_center_panel_actions::<ScenariosPanel, Toggle, ToggleFocus>(
        cx,
        ScenariosPanel::new,
    );
}

fn sanitize_for_prompt(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '`')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn steer_system_prompt(project_id: Option<&str>, focal_question: Option<&str>) -> SharedString {
    let project_clause = match (project_id, focal_question) {
        (Some(id), Some(fq)) if !fq.trim().is_empty() => format!(
            "\nThe active scenario project is `{}` — focal question: \"{}\".",
            sanitize_for_prompt(id),
            sanitize_for_prompt(fq),
        ),
        (Some(id), _) => format!(
            "\nThe active scenario project is `{}`.",
            sanitize_for_prompt(id)
        ),
        _ => String::new(),
    };
    let tool_section = hkask_steer::render_grouped_tool_advertisement(
        hkask_mcp_scenarios::wire::TOOL_NAMES,
        &[
            (
                "Project & status tools",
                &[
                    "scenario_project_",
                    "scenario_status",
                    "scenario_forecast_list",
                ],
            ),
            (
                "Framing & structuring",
                &[
                    "scenario_triage",
                    "scenario_frame",
                    "scenario_brainstorm",
                    "scenario_build",
                    "scenario_from_markets_set",
                ],
            ),
            (
                "Quantification & updating",
                &[
                    "scenario_quantify",
                    "scenario_propagate",
                    "scenario_recompute_posteriors",
                    "scenario_calibrate",
                    "scenario_update",
                    "scenario_synthesize",
                    "scenario_cross_validate",
                    "scenario_risk_measure",
                ],
            ),
            (
                "Tracking & assessment",
                &[
                    "scenario_declare",
                    "scenario_score",
                    "scenario_calibration",
                    "scenario_assess",
                ],
            ),
            (
                "Equity & decision scoring",
                &["forecast_", "market_", "mcda_"],
            ),
        ],
    );
    let prompt = format!(
        "## Scenarios Panel — Steer Mode\n\
         You are operating in the Scenarios panel's Steer mode. The full MCP \
         tool surface remains available; these scenario tools are central to this workflow:\n\
         \n\
         {tool_section}\n\
         \n\
         Follow the `scenario-planning` skill for full projects, `superforecasting` \
         for single-event calibration, and `kanban-task-management` when syncing \
         worklists. Keep human framing answers, probability sign-off, prospective \
         declaration (`scenario_declare`), outcome resolution (`scenario_score`), \
         and goal closure (`kanban_goal_close`) strictly human-owned.{project_clause}"
    );
    hkask_steer::verify_tool_advertisement(
        &prompt,
        hkask_mcp_scenarios::wire::TOOL_NAMES,
        &["scenario_", "forecast_", "market_", "mcda_"],
    );
    prompt.into()
}

pub struct ScenariosPanel {
    projects: Vec<ProjectSummary>,
    selected_project_id: Option<String>,
    detail: Option<ProjectDetail>,
    linked_tasks: Vec<LinkedKanbanTask>,
    drifts: Vec<DriftKind>,
    last_changes: Option<u64>,
    store_errors: Vec<String>,
    fetch_error: Option<SharedString>,
    mutation_error: Option<SharedString>,
    status_notice: Option<SharedString>,
    mode: PanelMode,
    pub(crate) active_view: ScenarioViewKind,
    pub(crate) selected_event_id: Option<String>,
    pub(crate) graph_widget: Option<Entity<GraphWidget>>,
    pub(crate) active_form: Option<ActiveScenarioForm>,
    charter_expanded: bool,
    project_picker_handle: PopoverMenuHandle<Picker<ProjectPickerDelegate>>,
    steer: SteerSurface,
    project: Option<Entity<project::Project>>,
    fs: Option<Arc<dyn fs::Fs>>,
    workspace_handle: Option<WeakEntity<Workspace>>,
    focus_handle: FocusHandle,
    _refresh_task: Task<()>,
}

impl ScenariosPanel {
    pub fn new(
        workspace: &Workspace,
        _window: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Entity<Self> {
        let project = workspace.project().clone();
        let fs = workspace.app_state().fs.clone();
        let workspace_handle = workspace.weak_handle();

        cx.new(|cx| {
            let refresh_task = cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(REFRESH_INTERVAL).await;
                    let Ok(()) = this.update(cx, |panel: &mut ScenariosPanel, cx| {
                        panel.fetch_projects(cx);
                    }) else {
                        break;
                    };
                }
            });

            let mut panel = Self {
                projects: Vec::new(),
                selected_project_id: None,
                detail: None,
                linked_tasks: Vec::new(),
                drifts: Vec::new(),
                last_changes: None,
                store_errors: Vec::new(),
                fetch_error: None,
                mutation_error: None,
                status_notice: None,
                mode: PanelMode::Browse,
                active_view: ScenarioViewKind::EventTree,
                selected_event_id: None,
                graph_widget: None,
                active_form: None,
                charter_expanded: true,
                project_picker_handle: PopoverMenuHandle::default(),
                steer: SteerSurface::new(),
                project: Some(project),
                fs: Some(fs),
                workspace_handle: Some(workspace_handle),
                focus_handle: cx.focus_handle(),
                _refresh_task: refresh_task,
            };
            panel.fetch_projects(cx);
            panel
        })
    }

    pub(crate) fn open_steer_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mode = PanelMode::Steer;
        self.ensure_steer_conversation(window, cx);
        cx.notify();
    }

    fn ensure_steer_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(project), Some(fs), Some(workspace)) = (
            self.project.clone(),
            self.fs.clone(),
            self.workspace_handle.clone(),
        ) else {
            return;
        };
        let fq = self
            .detail
            .as_ref()
            .and_then(|d| d.framing_document.as_ref())
            .map(|f| f.focal_question.as_str());
        hkask_steer::ensure_steer(
            &mut self.steer,
            SteerContext {
                system_prompt: steer_system_prompt(self.selected_project_id.as_deref(), fq),
                fs,
                project,
                workspace,
            },
            hkask_mcp_scenarios::wire::TOOL_NAMES,
            &["scenario_", "forecast_", "market_", "mcda_"],
            window,
            cx,
        );
    }

    fn select_project(&mut self, project_id: String, cx: &mut Context<Self>) {
        if self.selected_project_id.as_ref() == Some(&project_id) {
            return;
        }
        self.selected_project_id = Some(project_id);
        self.detail = None;
        self.linked_tasks.clear();
        self.drifts.clear();
        self.graph_widget = None;
        self.selected_event_id = None;
        self.active_form = None;
        self.mutation_error = None;
        self.status_notice = None;
        self.steer.invalidate();
        self.fetch_project_detail(cx);
        cx.notify();
    }

    fn fetch_projects(&mut self, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            self.fetch_error = Some("MCP tool invoker unavailable".into());
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, PROJECT_LIST_TOOL, serde_json::json!({}))
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.fetch_error = Some(err.message.into());
                        cx.notify();
                        return;
                    }
                    match parse_tool_response(&raw)
                        .ok_or_else(|| anyhow::anyhow!("empty tool response"))
                        .and_then(|v| {
                            serde_json::from_value::<ProjectListResponse>(v).map_err(Into::into)
                        }) {
                        Ok(resp) => {
                            let changed = panel.last_changes != Some(resp.changes);
                            panel.last_changes = Some(resp.changes);
                            panel.projects = resp.projects;
                            panel.store_errors = resp.store_errors;
                            panel.fetch_error = None;
                            if panel.selected_project_id.is_none() {
                                if let Some(first) = panel.projects.first() {
                                    panel.selected_project_id = Some(first.project_id.clone());
                                    panel.fetch_project_detail(cx);
                                }
                            } else if changed || panel.detail.is_none() {
                                panel.fetch_project_detail(cx);
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            panel.fetch_error =
                                Some(format!("Failed to parse project list: {err}").into());
                            cx.notify();
                        }
                    }
                }
                Err(err) => {
                    panel.fetch_error = Some(format!("Scenarios server unreachable: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fetch_project_detail(&mut self, cx: &mut Context<Self>) {
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    SCENARIOS_SERVER,
                    PROJECT_GET_TOOL,
                    serde_json::json!({ "project_id": project_id }),
                )
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.fetch_error = Some(err.message.into());
                        cx.notify();
                        return;
                    }
                    match parse_tool_response(&raw)
                        .ok_or_else(|| anyhow::anyhow!("empty tool response"))
                        .and_then(|v| {
                            serde_json::from_value::<ProjectDetail>(v).map_err(Into::into)
                        }) {
                        Ok(detail) => {
                            panel.last_changes = Some(detail.changes);
                            panel.rebuild_graph_widget(&detail, cx);
                            let linked_board = detail.linked_board_id.clone();
                            panel.detail = Some(detail);
                            panel.fetch_error = None;
                            if let Some(board_id) = linked_board {
                                panel.fetch_linked_board_tasks(board_id, cx);
                            } else {
                                panel.linked_tasks.clear();
                                panel.drifts.clear();
                            }
                            cx.notify();
                        }
                        Err(err) => {
                            panel.fetch_error =
                                Some(format!("Failed to parse project detail: {err}").into());
                            cx.notify();
                        }
                    }
                }
                Err(err) => {
                    panel.fetch_error = Some(format!("Failed to fetch project: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn fetch_linked_board_tasks(&mut self, board_id: String, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    KANBAN_SERVER_NAME,
                    KANBAN_TASK_LIST_TOOL,
                    serde_json::json!({ "board_id": board_id }),
                )
                .await;
            let _ = this.update(cx, |panel, cx| {
                if let Ok(raw) = result
                    && parse_tool_error(&raw).is_none()
                    && let Some(val) = parse_tool_response(&raw)
                    && let Ok(resp) = serde_json::from_value::<LinkedTaskListResponse>(val)
                {
                    panel.linked_tasks = resp.tasks;
                    if let Some(detail) = &panel.detail {
                        panel.drifts = detect_linked_board_drift(detail, &panel.linked_tasks);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn rebuild_graph_widget(&mut self, detail: &ProjectDetail, cx: &mut Context<Self>) {
        let Some(tree) = &detail.last_tree else {
            self.graph_widget = None;
            return;
        };
        let body = event_tree_to_graph_body(tree);
        let weak_panel = cx.entity().downgrade();
        let selected_id = self.selected_event_id.clone();
        let widget = cx.new(|cx| {
            let mut graph = GraphWidget::new(body, cx);
            graph.set_on_commit_evidence(Arc::new(move |items, _window, cx| {
                let _ = weak_panel.update(cx, |panel, cx| {
                    panel.commit_graph_evidence(items, cx);
                });
            }));
            if let Some(eid) = selected_id.as_deref() {
                graph.select_event(eid, cx);
            }
            graph
        });
        self.graph_widget = Some(widget);
    }

    /// Commit interactive what-if overrides from `GraphWidget` back to
    /// `hkask-mcp-scenarios` (Slice 5).
    /// - A single hard override on a root node calls `scenario_propagate`
    ///   (preserving CPTs and producing the propagation journal).
    /// - Any other evidence set (soft LR, leaf/non-root, or multiple overrides)
    ///   calls `scenario_recompute_posteriors` with `persist: true`.
    fn commit_graph_evidence(&mut self, items: Vec<EvidenceCommitItem>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let Some(tree) = self.detail.as_ref().and_then(|d| d.last_tree.as_ref()) else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            self.mutation_error = Some("MCP tool invoker unavailable".into());
            cx.notify();
            return;
        };

        let events_json: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .map(|n| n.to_scenario_event_json())
            .collect();

        let single_root_hard = if items.len() == 1 {
            if let EvidenceKind::Hard(new_prior) = items[0].kind {
                tree.nodes
                    .iter()
                    .find(|n| n.id == items[0].event_id && n.depends_on.is_empty())
                    .map(|_| (items[0].event_id.clone(), new_prior))
            } else {
                None
            }
        } else {
            None
        };

        let (tool_name, args) = if let Some((event_id, new_prior)) = single_root_hard {
            (
                PROPAGATE_TOOL,
                serde_json::json!({
                    "events": events_json,
                    "event_id": event_id,
                    "new_prior": new_prior,
                }),
            )
        } else {
            let evidence: Vec<serde_json::Value> = items
                .iter()
                .map(|item| match item.kind {
                    EvidenceKind::Hard(p) => serde_json::json!({
                        "event_id": item.event_id,
                        "observed_probability": p,
                    }),
                    EvidenceKind::Soft(lr) => serde_json::json!({
                        "event_id": item.event_id,
                        "likelihood_ratio": lr,
                    }),
                })
                .collect();
            (
                RECOMPUTE_POSTERIORS_TOOL,
                serde_json::json!({
                    "events": events_json,
                    "evidence": evidence,
                    "persist": true,
                }),
            )
        };

        self.mutation_error = None;
        self.status_notice = Some("Saving probability update…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = invoker.invoke_tool(SCENARIOS_SERVER, tool_name, args).await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                        panel.status_notice = None;
                    } else {
                        panel.mutation_error = None;
                        panel.status_notice = Some(format!("Update saved via {tool_name}.").into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Commit failed: {err}").into());
                    panel.status_notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── Form openers & submitters ──────────────────────────────────────────

    pub(crate) fn open_declare_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let suggested_id = self
            .selected_project_id
            .as_deref()
            .map(|p| {
                format!(
                    "{}-{}",
                    p.to_lowercase(),
                    chrono::Utc::now().format("%Y%m%d")
                )
            })
            .unwrap_or_else(|| format!("forecast-{}", chrono::Utc::now().format("%Y%m%d")));
        let forecast_id_editor = single_line_editor("Forecast ID", Some(&suggested_id), window, cx);
        let resolver_editor = single_line_editor(
            "e.g. Official earnings release / public filing",
            None,
            window,
            cx,
        );
        self.active_form = Some(ActiveScenarioForm::DeclareForecast {
            forecast_id_editor,
            resolver_editor,
        });
        cx.notify();
    }

    pub(crate) fn submit_declare_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveScenarioForm::DeclareForecast {
            forecast_id_editor,
            resolver_editor,
        }) = &self.active_form
        else {
            return;
        };
        let forecast_id = forecast_id_editor.read(cx).text(cx).trim().to_string();
        let resolver = resolver_editor.read(cx).text(cx).trim().to_string();
        if forecast_id.is_empty() || resolver.is_empty() {
            self.mutation_error = Some("Forecast ID and resolver rule are both required.".into());
            cx.notify();
            return;
        }
        let Some(tree) = self.detail.as_ref().and_then(|d| d.last_tree.as_ref()) else {
            self.mutation_error = Some("No quantified event tree to declare.".into());
            cx.notify();
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };

        let events_json: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .map(|n| n.to_scenario_event_json())
            .collect();
        let mut resolution_at = serde_json::Map::new();
        for node in &tree.nodes {
            resolution_at.insert(
                node.id.clone(),
                serde_json::Value::String(format!("{}T23:59:59Z", node.deadline)),
            );
        }
        let args = serde_json::json!({
            "forecast_id": forecast_id,
            "events": events_json,
            "resolution_at": resolution_at,
            "resolver": resolver,
        });
        self.active_form = None;
        self.mutation_error = None;
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, DECLARE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice =
                            Some("Prospective forecast declared and frozen.".into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Declare failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_resolve_form_for_event(
        &mut self,
        event_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = &self.detail else {
            return;
        };
        let Some(forecast) = detail
            .forecasts
            .iter()
            .rev()
            .find(|f| f.event_id == event_id && f.outcome.is_none())
        else {
            self.mutation_error = Some(
                format!("Event '{event_id}' has no open prospective declaration to score.").into(),
            );
            cx.notify();
            return;
        };
        self.active_form = Some(ActiveScenarioForm::ResolveOutcome {
            forecast_id: forecast.forecast_id.clone(),
            event_id: forecast.event_id.clone(),
            event_name: forecast.event_name.clone(),
            resolver: forecast.resolver.clone(),
            occurred: true,
        });
        cx.notify();
    }

    pub(crate) fn submit_resolve_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveScenarioForm::ResolveOutcome {
            forecast_id,
            event_id,
            resolver,
            occurred,
            ..
        }) = self.active_form.take()
        else {
            return;
        };
        let Some(tree) = self.detail.as_ref().and_then(|d| d.last_tree.as_ref()) else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        let events_json: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .map(|n| n.to_scenario_event_json())
            .collect();
        let args = serde_json::json!({
            "forecast_id": forecast_id,
            "events": events_json,
            "resolver": resolver,
            "outcomes": [{ "event_id": event_id, "occurred": occurred }],
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, SCORE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice = Some("Outcome recorded and scored.".into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Score failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_add_signpost_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let label_editor =
            single_line_editor("e.g. Supplier lead times > 16 weeks", None, window, cx);
        let target_event_editor =
            single_line_editor("e.g. e1", self.selected_event_id.as_deref(), window, cx);
        let note_editor = single_line_editor("Where/how to check", None, window, cx);
        self.active_form = Some(ActiveScenarioForm::AddSignpost {
            label_editor,
            target_event_editor,
            note_editor,
        });
        cx.notify();
    }

    pub(crate) fn submit_add_signpost_form(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ActiveScenarioForm::AddSignpost {
            label_editor,
            target_event_editor,
            note_editor,
        }) = &self.active_form
        else {
            return;
        };
        let label = label_editor.read(cx).text(cx).trim().to_string();
        let target_raw = target_event_editor.read(cx).text(cx).trim().to_string();
        let note_raw = note_editor.read(cx).text(cx).trim().to_string();
        if label.is_empty() {
            self.mutation_error = Some("Signpost label must be non-empty.".into());
            cx.notify();
            return;
        }
        let Some(detail) = &self.detail else {
            return;
        };
        let mut indicators = detail.indicators.clone();
        indicators.push(IndicatorView {
            id: format!(
                "ind-{}",
                uuid::Uuid::new_v4()
                    .simple()
                    .to_string()
                    .get(..8)
                    .unwrap_or("new")
            ),
            label,
            target_event_id: (!target_raw.is_empty()).then_some(target_raw),
            status: "watching".to_string(),
            note: (!note_raw.is_empty()).then_some(note_raw),
        });
        let project_id = detail.project_id.clone();
        self.active_form = None;
        self.persist_indicators(project_id, indicators, cx);
    }

    pub(crate) fn cycle_signpost_status(
        &mut self,
        indicator_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = &self.detail else {
            return;
        };
        let mut indicators = detail.indicators.clone();
        if let Some(ind) = indicators.iter_mut().find(|i| i.id == indicator_id) {
            ind.status = ind.next_status().to_string();
            let project_id = detail.project_id.clone();
            self.persist_indicators(project_id, indicators, cx);
        }
    }

    fn persist_indicators(
        &mut self,
        project_id: String,
        indicators: Vec<IndicatorView>,
        cx: &mut Context<Self>,
    ) {
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        let args = serde_json::json!({
            "project_id": project_id,
            "indicators": indicators,
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, PROJECT_UPDATE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice = Some("Signposts updated.".into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Signpost update failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn open_link_board_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .detail
            .as_ref()
            .and_then(|d| d.linked_board_id.as_deref());
        let board_id_editor = single_line_editor("kata-kanban board_id", existing, window, cx);
        self.active_form = Some(ActiveScenarioForm::LinkBoard { board_id_editor });
        cx.notify();
    }

    pub(crate) fn submit_link_board_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(ActiveScenarioForm::LinkBoard { board_id_editor }) = &self.active_form else {
            return;
        };
        let board_id = board_id_editor.read(cx).text(cx).trim().to_string();
        if board_id.is_empty() {
            self.mutation_error = Some("Enter a board_id or click Unlink.".into());
            cx.notify();
            return;
        }
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        self.active_form = None;
        let args = serde_json::json!({
            "project_id": project_id,
            "linked_board_id": board_id,
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, PROJECT_UPDATE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice = Some("Linked Kanban board updated.".into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Link board failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn clear_linked_board(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        self.active_form = None;
        let args = serde_json::json!({
            "project_id": project_id,
            "clear_linked_board": true,
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, PROJECT_UPDATE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice = Some("Kanban board unlinked.".into());
                        panel.fetch_project_detail(cx);
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Unlink failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn create_linked_kanban_task(
        &mut self,
        event_id: String,
        question: String,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(board_id) = self.detail.as_ref().and_then(|d| d.linked_board_id.clone()) else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        let args = serde_json::json!({
            "board_id": board_id,
            "title": question,
            "description": format!("Linked scenario event: {event_id}"),
            "idempotency_key": uuid::Uuid::new_v4().to_string(),
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(KANBAN_SERVER_NAME, KANBAN_TASK_CREATE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(raw) => {
                    if let Some(err) = parse_tool_error(&raw) {
                        panel.mutation_error = Some(err.message.into());
                    } else {
                        panel.status_notice =
                            Some(format!("Created linked task for {event_id}.").into());
                        if let Some(bid) = panel
                            .detail
                            .as_ref()
                            .and_then(|d| d.linked_board_id.clone())
                        {
                            panel.fetch_linked_board_tasks(bid, cx);
                        }
                    }
                    cx.notify();
                }
                Err(err) => {
                    panel.mutation_error = Some(format!("Create task failed: {err}").into());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── Header, Charter Strip & Body rendering ─────────────────────────────

    fn render_header(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().colors().border;
        let picker_projects: Vec<PickerProject> = self
            .projects
            .iter()
            .map(|p| PickerProject {
                project_id: p.project_id.clone(),
                subject: p.subject.clone(),
                focal_question: p.focal_question.clone(),
                overdue_count: p.overdue_forecasts,
                event_count: p.event_count,
            })
            .collect();
        let selected_label = self
            .selected_project_id
            .clone()
            .unwrap_or_else(|| "Select project…".to_string());
        let selected_id = self.selected_project_id.clone();
        let weak_panel = cx.entity().downgrade();
        let picker_menu = PickerPopoverMenu::new(
            cx.new(|cx| {
                let on_select = Rc::new(move |id: String, _window: &mut Window, cx: &mut App| {
                    let _ = weak_panel.update(cx, |panel, cx| {
                        panel.select_project(id, cx);
                    });
                });
                let delegate = ProjectPickerDelegate::new(
                    picker_projects,
                    selected_id.as_deref(),
                    on_select,
                    cx,
                );
                Picker::uniform_list(delegate, window, cx)
            }),
            Button::new("scenario-project-picker", selected_label)
                .style(ButtonStyle::Subtle)
                .end_icon(Icon::new(IconName::ChevronDown).size(IconSize::XSmall)),
            Box::new(Tooltip::text("Switch scenario project")),
            gpui::Anchor::BottomLeft,
            cx,
        )
        .with_handle(self.project_picker_handle.clone())
        .render(window, cx)
        .into_any_element();

        let mode_toggle = ToggleButtonGroup::single_row(
            "scenarios-mode-toggle",
            [
                ToggleButtonSimple::new(
                    "Browse",
                    cx.listener(|this, _, _, cx| {
                        this.mode = PanelMode::Browse;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Steer",
                    cx.listener(|this, _, window, cx| {
                        this.open_steer_mode(window, cx);
                    }),
                ),
            ],
        )
        .selected_index(match self.mode {
            PanelMode::Browse => 0,
            PanelMode::Steer => 1,
        })
        .size(ToggleButtonGroupSize::Custom(rems_from_px(26.0_f32)))
        .style(ToggleButtonGroupStyle::Outlined);

        let view_toggle = ToggleButtonGroup::single_row(
            "scenarios-view-toggle",
            [
                ToggleButtonSimple::new(
                    "Kanban",
                    cx.listener(|this, _, _, cx| {
                        this.active_view = ScenarioViewKind::Kanban;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Event Tree",
                    cx.listener(|this, _, _, cx| {
                        this.active_view = ScenarioViewKind::EventTree;
                        cx.notify();
                    }),
                ),
                ToggleButtonSimple::new(
                    "Timeline",
                    cx.listener(|this, _, _, cx| {
                        this.active_view = ScenarioViewKind::Timeline;
                        cx.notify();
                    }),
                ),
            ],
        )
        .selected_index(match self.active_view {
            ScenarioViewKind::Kanban => 0,
            ScenarioViewKind::EventTree => 1,
            ScenarioViewKind::Timeline => 2,
        })
        .size(ToggleButtonGroupSize::Custom(rems_from_px(26.0_f32)))
        .style(ToggleButtonGroupStyle::Outlined);

        let has_tree = self
            .detail
            .as_ref()
            .and_then(|d| d.last_tree.as_ref())
            .is_some();
        let cal_pill = self
            .detail
            .as_ref()
            .and_then(|d| d.calibration.as_ref())
            .map(|c| {
                format!(
                    "Brier {:.3} ({}/{})",
                    c.overall_brier, c.resolved_forecasts, c.total_forecasts
                )
            });

        h_flex()
            .w_full()
            .px_3()
            .py_2()
            .gap_2()
            .justify_between()
            .border_b_1()
            .border_color(border)
            .flex_wrap()
            .child(
                h_flex()
                    .gap_2()
                    .child(picker_menu)
                    .child(mode_toggle)
                    .when(self.mode == PanelMode::Browse, |row| row.child(view_toggle)),
            )
            .child(
                h_flex()
                    .gap_2()
                    .when_some(cal_pill, |row, pill| {
                        row.child(Label::new(pill).size(LabelSize::XSmall).color(Color::Muted))
                    })
                    .when(has_tree, |row| {
                        row.child(
                            Button::new("hdr-declare", "Declare")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_declare_form(window, cx);
                                })),
                        )
                    })
                    .when(self.detail.is_some(), |row| {
                        row.child(
                            Button::new("hdr-link-board", "Link Board")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_link_board_form(window, cx);
                                })),
                        )
                    })
                    .child(
                        IconButton::new("scenarios-refresh", IconName::ArrowCircle)
                            .icon_size(IconSize::Small)
                            .tooltip(Tooltip::text("Refresh scenarios"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.last_changes = None;
                                this.fetch_projects(cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_charter_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let detail = self.detail.as_ref()?;
        let framing = detail.framing_document.as_ref()?;
        let border = cx.theme().colors().border;
        let bg = cx.theme().colors().elevated_surface_background;

        Some(
            v_flex()
                .px_3()
                .py_1p5()
                .gap_1()
                .bg(bg)
                .border_b_1()
                .border_color(border)
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .child(
                            Label::new(format!("Focal question: {}", framing.focal_question))
                                .size(LabelSize::Small),
                        )
                        .child(
                            Button::new(
                                "toggle-charter",
                                if self.charter_expanded {
                                    "Hide"
                                } else {
                                    "Details"
                                },
                            )
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.charter_expanded = !this.charter_expanded;
                                cx.notify();
                            })),
                        ),
                )
                .when(self.charter_expanded, |strip| {
                    strip.child(
                        h_flex()
                            .gap_3()
                            .flex_wrap()
                            .child(
                                Label::new(format!("Decision: {}", framing.decision_at_stake))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .child(
                                Label::new(format!("Horizon: {}", framing.time_horizon))
                                    .size(LabelSize::XSmall)
                                    .color(Color::Muted),
                            )
                            .when_some(framing.action_deadline.as_ref(), |row, deadline| {
                                row.child(
                                    Label::new(format!("Act by: {deadline}"))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Accent),
                                )
                            })
                            .when_some(detail.linked_board_id.as_ref(), |row, bid| {
                                row.child(
                                    Label::new(format!("Board: {bid}"))
                                        .size(LabelSize::XSmall)
                                        .color(Color::Muted),
                                )
                            }),
                    )
                })
                .into_any_element(),
        )
    }

    fn render_event_tree_view(&self, cx: &mut Context<Self>) -> AnyElement {
        if let Some(graph) = &self.graph_widget {
            return div().size_full().child(graph.clone()).into_any_element();
        }
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .p_4()
            .child(
                Label::new("No event tree quantified for this project yet.")
                    .size(LabelSize::Default)
                    .color(Color::Muted),
            )
            .child(
                Button::new("tree-launch-steer", "Launch Brainstorm & Extract in Steer")
                    .style(ButtonStyle::Filled)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_steer_mode(window, cx);
                    })),
            )
            .into_any_element()
    }
}

impl EventEmitter<ItemEvent> for ScenariosPanel {}

impl Focusable for ScenariosPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ScenariosPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.mode == PanelMode::Steer && self.steer.conversation().is_none() {
            self.ensure_steer_conversation(window, cx);
        }

        let header = self.render_header(window, cx);
        let charter = self.render_charter_strip(cx);
        let active_error = self
            .mutation_error
            .as_ref()
            .or(self.fetch_error.as_ref())
            .cloned();
        let status_notice = self.status_notice.clone();
        let store_errors_text = (!self.store_errors.is_empty())
            .then(|| format!("Store load warnings: {}", self.store_errors.join("; ")));
        let form_view = self
            .active_form
            .as_ref()
            .map(|form| render_active_form(form, cx));

        let body: AnyElement = match self.mode {
            PanelMode::Steer => {
                if let Some(conversation) = self.steer.conversation() {
                    div()
                        .size_full()
                        .child(conversation.clone())
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Label::new("Steer conversation unavailable.").color(Color::Muted))
                        .into_any_element()
                }
            }
            PanelMode::Browse => match &self.detail {
                None => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .p_4()
                    .child(
                        Label::new(if self.projects.is_empty() {
                            "No scenario projects yet. Start one in Steer mode."
                        } else {
                            "Loading scenario project…"
                        })
                        .color(Color::Muted),
                    )
                    .child(
                        Button::new("empty-start-steer", "Start Scenario in Steer")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_steer_mode(window, cx);
                            })),
                    )
                    .into_any_element(),
                Some(detail) => {
                    let detail_clone = detail.clone();
                    let drifts = self.drifts.clone();
                    let selected_event = self.selected_event_id.clone();
                    match self.active_view {
                        ScenarioViewKind::Kanban => kanban_view::render_kanban_view(
                            &detail_clone,
                            &drifts,
                            selected_event.as_deref(),
                            cx,
                        ),
                        ScenarioViewKind::EventTree => self.render_event_tree_view(cx),
                        ScenarioViewKind::Timeline => timeline_view::render_timeline_view(
                            &detail_clone,
                            selected_event.as_deref(),
                            cx,
                        ),
                    }
                }
            },
        };

        v_flex()
            .size_full()
            .track_focus(&self.focus_handle)
            .child(header)
            .when_some(charter, |v, c| v.child(c))
            .when_some(store_errors_text, |v, msg| {
                v.child(
                    div().px_3().py_1().child(
                        Label::new(msg)
                            .size(LabelSize::XSmall)
                            .color(Color::Warning),
                    ),
                )
            })
            .when_some(active_error, |v, err| {
                v.child(
                    div()
                        .px_3()
                        .py_1()
                        .child(Label::new(err).size(LabelSize::XSmall).color(Color::Error)),
                )
            })
            .when_some(status_notice, |v, notice| {
                v.child(
                    div().px_3().py_1().child(
                        Label::new(notice)
                            .size(LabelSize::XSmall)
                            .color(Color::Accent),
                    ),
                )
            })
            .when_some(form_view, |v, form| v.child(form))
            .child(div().flex_1().min_h_0().overflow_hidden().child(body))
    }
}

impl Item for ScenariosPanel {
    type Event = ItemEvent;

    fn tab_content_text(&self, _detail: usize, _cx: &App) -> SharedString {
        match &self.selected_project_id {
            Some(id) => format!("Scenarios: {id}").into(),
            None => "Scenarios".into(),
        }
    }

    fn telemetry_event_text(&self) -> Option<&'static str> {
        Some("Scenarios Panel Opened")
    }

    fn tab_icon(&self, _window: &Window, _cx: &App) -> Option<Icon> {
        Some(Icon::new(IconName::Sparkle).color(Color::Muted))
    }

    fn show_toolbar(&self) -> bool {
        false
    }

    fn to_item_events(event: &Self::Event, function: &mut dyn FnMut(ItemEvent)) {
        function(*event)
    }
}

impl SerializableItem for ScenariosPanel {
    fn serialized_item_kind() -> &'static str {
        "ScenariosPanel"
    }

    fn cleanup(
        _workspace_id: workspace::WorkspaceId,
        _alive_items: Vec<workspace::ItemId>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<Result<()>> {
        Task::ready(Ok(()))
    }

    fn deserialize(
        _project: Entity<project::Project>,
        workspace: WeakEntity<Workspace>,
        _workspace_id: workspace::WorkspaceId,
        _item_id: workspace::ItemId,
        _window: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Entity<Self>>> {
        cx.spawn(async move |cx| {
            workspace.update_in(cx, |workspace, window, cx| {
                ScenariosPanel::new(workspace, window, cx)
            })
        })
    }

    fn serialize(
        &mut self,
        _workspace: &mut Workspace,
        _item_id: workspace::ItemId,
        _closing: bool,
        _cx: &mut Context<Self>,
    ) -> Option<Task<Result<()>>> {
        None
    }

    fn should_serialize(&self, _event: &Self::Event) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steer_prompt_advertises_only_known_scenario_tools() {
        // verify_tool_advertisement panics in debug builds on any unknown tool name.
        let prompt = steer_system_prompt(Some("ACME"), Some("Will ACME ship v2?"));
        assert!(prompt.contains("scenario_project_list"));
        assert!(prompt.contains("scenario_project_get"));
        assert!(prompt.contains("scenario_declare"));
        assert!(prompt.contains("scenario_score"));
        assert!(prompt.contains("ACME"));
    }
}
