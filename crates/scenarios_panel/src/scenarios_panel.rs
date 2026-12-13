#![forbid(unsafe_code)]
//! Scenarios Panel — a center-pane `Item` for building, maintaining, and
//! evolving scenario projects backed by `hkask-mcp-scenarios`.
//!
//! Composes three synchronized Browse views over one `ProjectDetail` snapshot:
//! - View 1: Scenario Kanban (WIP-limited active work columns + unbounded
//!   clock-driven Live Monitoring / Due / Resolved bands + linked board drift)
//! - View 2: Event-Tree DAG (embeds `hkask-graph-widget::GraphWidget` with
//!   before-and-after probability deltas, plain-language If-Then rules, and
//!   one-click evidence commit to `scenario_recompute_posteriors`)
//! - View 3: Chronological Timeline (horizon lanes, Today + decision deadline,
//!   overdue alerts, early-warning signposts, and belief-update history rail)
//!
//! Alongside Browse, Steer mode opens a cross-domain curator conversation
//! framed around `hkask-mcp-scenarios` and the `scenario-planning` /
//! `superforecasting` / `kanban-task-management` skills.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, FocusHandle, Render, SharedString, Task,
    WeakEntity, Window, actions,
};
use hkask_graph_widget::block::EvidenceKind;
use hkask_graph_widget::{EvidenceCommitItem, GraphWidget};
use hkask_ipc_wire::kanban_wire::KANBAN_SERVER_NAME;
use hkask_steer::{SteerContext, SteerPanel, SteerSurface};
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use picker::{Picker, popover_menu::PickerPopoverMenu};
use ui::{
    Button, ButtonStyle, Icon, IconButton, IconName, IconSize, PopoverMenuHandle,
    ToggleButtonGroup, ToggleButtonGroupSize, ToggleButtonGroupStyle, ToggleButtonSimple, Tooltip,
    prelude::*,
};
use workspace::{Workspace, item::ItemEvent, register_serializable_item};

mod forms;
mod kanban_view;
pub mod model;
mod project_picker;
mod timeline_view;

use forms::{ActiveScenarioForm, render_active_form, single_line_editor};
use model::{
    DependencyView, DriftKind, EditEventOriginals, EventNodeView, IndicatorView,
    LINKED_EVENT_MARKER, LinkedKanbanTask, LinkedTaskListResponse, ProjectDetail,
    ProjectListResponse, ProjectSummary, SCENARIOS_SERVER, ScenarioViewKind, dependent_children_of,
    detect_linked_board_drift, event_tree_to_graph_body, format_probability_input,
    parse_probability_input, reconcile_selected_project, remove_event_and_clean_dependents,
    resolve_edited_depends_on, resolve_edited_probability, tree_fingerprint,
};
use project_picker::{PickerProject, ProjectPickerDelegate};

const PROJECT_LIST_TOOL: &str = "scenario_project_list";
const PROJECT_GET_TOOL: &str = "scenario_project_get";
const PROJECT_UPDATE_TOOL: &str = "scenario_project_update";
const PROJECT_DELETE_TOOL: &str = "scenario_project_delete";
const FRAME_DOCUMENT_TOOL: &str = "scenario_frame_document";
const QUANTIFY_TOOL: &str = "scenario_quantify";

const RECOMPUTE_POSTERIORS_TOOL: &str = "scenario_recompute_posteriors";
const DECLARE_TOOL: &str = "scenario_declare";
const SCORE_TOOL: &str = "scenario_score";
const KANBAN_TASK_LIST_TOOL: &str = "kanban_task_list";
const KANBAN_TASK_CREATE_TOOL: &str = "kanban_task_create";

const REFRESH_INTERVAL: Duration = Duration::from_secs(10);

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

fn active_project_clause(project_id: Option<&str>, focal_question: Option<&str>) -> String {
    match (project_id, focal_question) {
        (Some(id), Some(fq)) if !fq.trim().is_empty() => format!(
            "\nThe active scenario project is `{}` — focal question: \"{}\".",
            hkask_steer::sanitize_for_prompt(id),
            hkask_steer::sanitize_for_prompt(fq),
        ),
        (Some(id), _) => format!(
            "\nThe active scenario project is `{}`.",
            hkask_steer::sanitize_for_prompt(id)
        ),
        _ => String::new(),
    }
}

fn steer_system_prompt(project_id: Option<&str>, focal_question: Option<&str>) -> SharedString {
    let project_clause = active_project_clause(project_id, focal_question);
    let tool_section = hkask_steer::render_grouped_tool_advertisement(
        hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES,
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
        hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES,
        &["scenario_", "forecast_", "market_", "mcda_"],
    );
    prompt.into()
}

/// Compact-profile panel context: scenario tools are unavailable on the
/// 6-tool compact surface, so the full-surface claim is not made.
fn steer_compact_prompt(project_id: Option<&str>, focal_question: Option<&str>) -> SharedString {
    let project_clause = active_project_clause(project_id, focal_question);
    format!(
        "## Scenarios Panel — Steer Mode\n\
         You are in the Scenarios panel's Steer mode. This compact profile exposes\n\
         only file and search tools; scenario tools are unavailable. Help with framing\n\
         and reasoning in text; tool-driven scenario work needs a model with a larger context.{project_clause}"
    )
    .into()
}

pub struct ScenariosPanel {
    projects: Vec<ProjectSummary>,
    selected_project_id: Option<String>,
    /// Monotonic selection generation. Bumped whenever the selected project
    /// changes so async detail/linked-board responses captured under an older
    /// selection are dropped instead of overwriting the current project.
    selection_generation: hkask_panel_ui::RequestGeneration,
    /// Monotonic generation for the project-list fetch. A slow list response
    /// must not overwrite a newer list or reconcile selection against stale
    /// rows.
    project_list_generation: hkask_panel_ui::RequestGeneration,
    /// Monotonic mutation generation. Bumped on every dispatch so only the
    /// newest mutation's response can change panel state.
    mutation_generation: hkask_panel_ui::RequestGeneration,
    /// Monotonic generation for evidence commits. Separate from
    /// `mutation_generation` so a commit cannot strand a concurrent
    /// dispatch_mutation's `submitting` flag.
    evidence_generation: hkask_panel_ui::RequestGeneration,
    detail: Option<ProjectDetail>,
    linked_tasks: Vec<LinkedKanbanTask>,
    drifts: Vec<DriftKind>,
    last_changes: Option<u64>,
    store_errors: Vec<String>,
    fetch_error: Option<SharedString>,
    mutation_error: Option<SharedString>,
    status_notice: Option<SharedString>,
    pub(crate) active_view: ScenarioViewKind,
    pub(crate) selected_event_id: Option<String>,
    pub(crate) graph_widget: Option<Entity<GraphWidget>>,
    last_tree_fingerprint: Option<u64>,
    pub(crate) active_form: Option<ActiveScenarioForm>,
    submitting: bool,
    charter_expanded: bool,
    project_picker_handle: PopoverMenuHandle<Picker<ProjectPickerDelegate>>,
    steer: SteerSurface,
    thread_picker: Entity<hkask_steer::ThreadPicker>,
    split: hkask_steer::VerticalSplitState,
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
            let panel_handle: WeakEntity<ScenariosPanel> = cx.weak_entity();
            let thread_picker = hkask_steer::steering_thread_picker(&panel_handle, cx);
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
                selection_generation: hkask_panel_ui::RequestGeneration::new(),
                project_list_generation: hkask_panel_ui::RequestGeneration::new(),
                mutation_generation: hkask_panel_ui::RequestGeneration::new(),
                evidence_generation: hkask_panel_ui::RequestGeneration::new(),
                detail: None,
                linked_tasks: Vec::new(),
                drifts: Vec::new(),
                last_changes: None,
                store_errors: Vec::new(),
                fetch_error: None,
                mutation_error: None,
                status_notice: None,
                active_view: ScenarioViewKind::EventTree,
                selected_event_id: None,
                graph_widget: None,
                last_tree_fingerprint: None,
                active_form: None,
                submitting: false,
                charter_expanded: true,
                project_picker_handle: PopoverMenuHandle::default(),
                steer: SteerSurface::new(),
                thread_picker,
                split: hkask_steer::VerticalSplitState::default(),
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

    pub(crate) fn prompt_in_steer(
        &mut self,
        prompt: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_steer(window, cx);
        self.steer.insert_prompt(prompt, window, cx);
        cx.notify();
    }

    fn select_project(&mut self, project_id: String, cx: &mut Context<Self>) {
        if self.selected_project_id.as_ref() == Some(&project_id) {
            return;
        }
        self.selected_project_id = Some(project_id);
        self.selection_generation.bump();
        self.detail = None;
        self.linked_tasks.clear();
        self.drifts.clear();
        self.graph_widget = None;
        self.last_tree_fingerprint = None;
        self.selected_event_id = None;
        self.active_form = None;
        self.submitting = false;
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
        let generation = self.project_list_generation.bump();
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, PROJECT_LIST_TOOL, serde_json::json!({}))
                .await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.project_list_generation.is_current(generation) {
                    return;
                }
                match result {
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

                                // Reconcile selection against the fresh list so an
                                // externally or locally deleted project never leaves
                                // stale detail or an armed delete dialog behind.
                                let reconciled = reconcile_selected_project(
                                    panel.selected_project_id.as_deref(),
                                    &panel.projects,
                                );
                                if reconciled != panel.selected_project_id {
                                    panel.selected_project_id = reconciled;
                                    panel.selection_generation.bump();
                                    panel.detail = None;
                                    panel.graph_widget = None;
                                    panel.last_tree_fingerprint = None;
                                    panel.linked_tasks.clear();
                                    panel.drifts.clear();
                                    panel.steer.invalidate();
                                    if matches!(
                                        panel.active_form,
                                        Some(ActiveScenarioForm::ConfirmDeleteProject { .. })
                                            | Some(ActiveScenarioForm::ConfirmDeleteEvent { .. })
                                    ) {
                                        // Both confirmations are bound to the
                                        // project that opened them; a replacement
                                        // project must not inherit them.
                                        panel.active_form = None;
                                    }
                                    if panel.selected_project_id.is_some() {
                                        panel.fetch_project_detail(cx);
                                    }
                                } else if panel.selected_project_id.is_some()
                                    && (changed || panel.detail.is_none())
                                {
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
                        panel.fetch_error =
                            Some(format!("Scenarios server unreachable: {err}").into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn fetch_project_detail(&mut self, cx: &mut Context<Self>) {
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        let generation = self.selection_generation.get();
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    SCENARIOS_SERVER,
                    PROJECT_GET_TOOL,
                    serde_json::json!({ "project_id": project_id.clone() }),
                )
                .await;
            let _ = this.update(cx, |panel, cx| {
                // Drop a response captured under a previous project
                // selection; applying it would show another project's tree.
                if !hkask_panel_ui::response_is_current(
                    project_id.as_str(),
                    generation,
                    panel.selected_project_id.as_deref(),
                    panel.selection_generation.get(),
                ) {
                    return;
                }
                match result {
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
                                // Root-cause fix #2: only rebuild GraphWidget when the
                                // event tree fingerprint actually changed, so non-tree
                                // edits (signposts, charter, linked board) preserve
                                // pan, zoom, and uncommitted what-if branches.
                                let next_fp = tree_fingerprint(&detail);
                                if next_fp != panel.last_tree_fingerprint {
                                    panel.last_tree_fingerprint = next_fp;
                                    panel.rebuild_graph_widget(&detail, cx);
                                }
                                // Disarm ConfirmDeleteEvent if its project or target vanished.
                                if let Some(ActiveScenarioForm::ConfirmDeleteEvent {
                                    project_id,
                                    event_id,
                                    ..
                                }) = &panel.active_form
                                {
                                    let still_present = detail.project_id == *project_id
                                        && detail.last_tree.as_ref().is_some_and(|t| {
                                            t.nodes.iter().any(|n| n.id == *event_id)
                                        });
                                    if !still_present {
                                        panel.active_form = None;
                                    }
                                }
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
                }
            });
        })
        .detach();
    }

    fn fetch_linked_board_tasks(&mut self, board_id: String, cx: &mut Context<Self>) {
        let generation = self.selection_generation.get();
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    KANBAN_SERVER_NAME,
                    KANBAN_TASK_LIST_TOOL,
                    serde_json::json!({ "board_id": board_id.clone(), "view": "full" }),
                )
                .await;
            let _ = this.update(cx, |panel, cx| {
                // Drop a response for a previously selected project or a
                // board that is no longer linked to the current project.
                if !hkask_panel_ui::response_is_current(
                    board_id.as_str(),
                    generation,
                    panel
                        .detail
                        .as_ref()
                        .and_then(|d| d.linked_board_id.as_deref()),
                    panel.selection_generation.get(),
                ) {
                    return;
                }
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
        let project_id = detail.project_id.clone();
        let widget = cx.new(|cx| {
            let mut graph = GraphWidget::new(body, cx);
            graph.set_on_commit_evidence(Arc::new(move |items, _window, cx| {
                let _ = weak_panel.update(cx, |panel, cx| {
                    panel.commit_graph_evidence(&project_id, items, cx);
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
    /// Evidence is conditioned just as in preview. Setting a new prior is a
    /// separate modeling operation (`scenario_propagate`), not an observation.
    fn commit_graph_evidence(
        &mut self,
        project_id: &str,
        items: Vec<EvidenceCommitItem>,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() || self.selected_project_id.as_deref() != Some(project_id) {
            return;
        }
        let Some(tree) = self
            .detail
            .as_ref()
            .filter(|detail| detail.project_id == project_id)
            .and_then(|detail| detail.last_tree.as_ref())
        else {
            return;
        };
        if items.iter().any(|item| {
            tree.nodes
                .iter()
                .any(|node| node.id == item.event_id && !node.depends_on.is_empty())
        }) {
            self.mutation_error = Some("Evidence on a dependent event is preview-only. Saving it would require new conditional tables.".into());
            self.status_notice = None;
            cx.notify();
            return;
        }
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

        let project_id = project_id.to_owned();
        let evidence: Vec<_> = items
            .iter()
            .map(|item| match item.kind {
                EvidenceKind::Hard(0.0) => {
                    serde_json::json!({"event_id": item.event_id, "occurred": false})
                }
                EvidenceKind::Hard(1.0) => {
                    serde_json::json!({"event_id": item.event_id, "occurred": true})
                }
                EvidenceKind::Hard(p) => {
                    serde_json::json!({"event_id": item.event_id, "observed_probability": p})
                }
                EvidenceKind::Soft(lr) => {
                    serde_json::json!({"event_id": item.event_id, "likelihood_ratio": lr})
                }
            })
            .collect();
        let args = serde_json::json!({
            "project_id": project_id,
            "events": events_json,
            "evidence": evidence,
            "persist": true,
        });

        let evidence_generation = self.evidence_generation.bump();
        self.mutation_error = None;
        self.status_notice = Some("Saving probability update…".into());
        cx.notify();

        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(SCENARIOS_SERVER, RECOMPUTE_POSTERIORS_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.evidence_generation.is_current(evidence_generation) {
                    return;
                }
                match result {
                    _ if panel.selected_project_id.as_deref() != Some(project_id.as_str()) => {}
                    Ok(raw) => {
                        if let Some(err) = parse_tool_error(&raw) {
                            panel.mutation_error = Some(err.message.into());
                            panel.status_notice = None;
                        } else {
                            panel.mutation_error = None;
                            panel.status_notice = Some("Evidence update saved.".into());
                            panel.fetch_project_detail(cx);
                        }
                        cx.notify();
                    }
                    Err(err) => {
                        panel.mutation_error = Some(format!("Commit failed: {err}").into());
                        panel.status_notice = None;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    // ── Project CRUD forms & submitters ────────────────────────────────────

    pub(crate) fn open_create_project_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::CreateProject {
            subject_editor: single_line_editor("e.g. ACME or AI-Infra", None, window, cx),
            focal_question_editor: single_line_editor(
                "What key future question are we investigating?",
                None,
                window,
                cx,
            ),
            decision_editor: single_line_editor(
                "What decision does this scenario inform?",
                None,
                window,
                cx,
            ),
            horizon_editor: single_line_editor(
                "tactical | strategic | long_term",
                Some("strategic"),
                window,
                cx,
            ),
            action_deadline_editor: single_line_editor("YYYY-MM-DD", None, window, cx),
        });
        cx.notify();
    }

    pub(crate) fn submit_create_project_form(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::CreateProject {
            subject_editor,
            focal_question_editor,
            decision_editor,
            horizon_editor,
            action_deadline_editor,
        }) = &self.active_form
        else {
            return;
        };
        let subject = subject_editor.read(cx).text(cx).trim().to_string();
        let focal_question = focal_question_editor.read(cx).text(cx).trim().to_string();
        let decision = decision_editor.read(cx).text(cx).trim().to_string();
        let horizon = horizon_editor.read(cx).text(cx).trim().to_string();
        let action_deadline = action_deadline_editor.read(cx).text(cx).trim().to_string();
        if subject.is_empty() || focal_question.is_empty() {
            self.mutation_error = Some("Subject and focal question are both required.".into());
            cx.notify();
            return;
        }
        let mut answers = serde_json::json!({
            "focal_question": focal_question,
            "decision_at_stake": if decision.is_empty() { "Strategic decision under uncertainty".to_string() } else { decision },
            "time_horizon": if horizon.is_empty() { "strategic".to_string() } else { horizon },
        });
        if !action_deadline.is_empty() {
            answers["action_deadline"] = serde_json::Value::String(action_deadline);
        }
        let args = serde_json::json!({
            "subject": subject,
            "answers": answers,
        });
        let new_project_id = subject;
        self.dispatch_mutation(
            cx,
            FRAME_DOCUMENT_TOOL,
            args,
            "Create project failed",
            move |panel, cx| {
                panel.active_form = None;
                panel.status_notice =
                    Some(format!("Created scenario project '{new_project_id}'.").into());
                panel.selected_project_id = Some(new_project_id);
                panel.selection_generation.bump();
                panel.last_changes = None;
                panel.fetch_projects(cx);
            },
        );
    }

    /// Run one panel mutation through the shared dispatch shape: invoker
    /// lookup, submitting state, tool error parsing, and the spawn/update
    /// envelope. The caller supplies only what success means.
    fn dispatch_mutation(
        &mut self,
        cx: &mut Context<Self>,
        tool: &'static str,
        args: serde_json::Value,
        error_prefix: &'static str,
        on_success: impl FnOnce(&mut Self, &mut Context<Self>) + Send + 'static,
    ) {
        let Some(invoker) = shared_tool_invoker() else {
            return;
        };
        let mutation_generation = self.mutation_generation.bump();
        self.submitting = true;
        self.mutation_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = invoker.invoke_tool(SCENARIOS_SERVER, tool, args).await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.mutation_generation.is_current(mutation_generation) {
                    return;
                }
                panel.submitting = false;
                match result {
                    Ok(raw) => {
                        if let Some(err) = parse_tool_error(&raw) {
                            panel.mutation_error = Some(err.message.into());
                        } else {
                            on_success(panel, cx);
                        }
                    }
                    Err(err) => {
                        panel.mutation_error = Some(format!("{error_prefix}: {err}").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn open_edit_charter_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = &self.detail else {
            return;
        };
        let project_id = detail.project_id.clone();
        let subject = detail.subject.clone();
        let framing = detail.framing_document.clone().unwrap_or_default();
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::EditCharter {
            project_id,
            subject,
            focal_question_editor: single_line_editor(
                "Focal question",
                (!framing.focal_question.is_empty()).then_some(framing.focal_question.as_str()),
                window,
                cx,
            ),
            decision_editor: single_line_editor(
                "Decision at stake",
                (!framing.decision_at_stake.is_empty())
                    .then_some(framing.decision_at_stake.as_str()),
                window,
                cx,
            ),
            horizon_editor: single_line_editor(
                "tactical | strategic | long_term",
                Some(if framing.time_horizon.is_empty() {
                    "strategic"
                } else {
                    framing.time_horizon.as_str()
                }),
                window,
                cx,
            ),
            action_deadline_editor: single_line_editor(
                "YYYY-MM-DD",
                framing.action_deadline.as_deref(),
                window,
                cx,
            ),
        });
        cx.notify();
    }

    pub(crate) fn submit_edit_charter_form(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::EditCharter {
            project_id,
            subject,
            focal_question_editor,
            decision_editor,
            horizon_editor,
            action_deadline_editor,
        }) = &self.active_form
        else {
            return;
        };
        let project_id = project_id.clone();
        let subject = subject.clone();
        let focal_question = focal_question_editor.read(cx).text(cx).trim().to_string();
        let decision = decision_editor.read(cx).text(cx).trim().to_string();
        let horizon = horizon_editor.read(cx).text(cx).trim().to_string();
        let action_deadline = action_deadline_editor.read(cx).text(cx).trim().to_string();
        if focal_question.is_empty() {
            self.mutation_error = Some("Focal question must be non-empty.".into());
            cx.notify();
            return;
        }
        let mut answers = serde_json::json!({
            "focal_question": focal_question,
            "decision_at_stake": decision,
            "time_horizon": if horizon.is_empty() { "strategic".to_string() } else { horizon },
        });
        if !action_deadline.is_empty() {
            answers["action_deadline"] = serde_json::Value::String(action_deadline);
        }
        let args = serde_json::json!({
            "project_id": project_id,
            "subject": subject,
            "answers": answers,
        });
        self.dispatch_mutation(
            cx,
            FRAME_DOCUMENT_TOOL,
            args,
            "Charter update failed",
            |panel, cx| {
                panel.active_form = None;
                panel.status_notice = Some("Charter updated.".into());
                panel.last_changes = None;
                panel.fetch_projects(cx);
            },
        );
    }

    pub(crate) fn open_delete_project_confirm(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = &self.detail else {
            return;
        };
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::ConfirmDeleteProject {
            project_id: detail.project_id.clone(),
            subject: detail.subject.clone(),
            forecast_count: detail.forecasts.len(),
        });
        cx.notify();
    }

    pub(crate) fn submit_delete_project(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::ConfirmDeleteProject { project_id, .. }) = &self.active_form
        else {
            return;
        };
        let project_id = project_id.clone();
        self.dispatch_mutation(
            cx,
            PROJECT_DELETE_TOOL,
            serde_json::json!({ "project_id": project_id.clone() }),
            "Delete failed",
            move |panel, cx| {
                panel.active_form = None;
                panel.status_notice =
                    Some(format!("Deleted scenario project '{project_id}'.").into());
                panel.last_changes = None;
                panel.fetch_projects(cx);
            },
        );
    }

    // ── Event CRUD forms & submitters ──────────────────────────────────────

    pub(crate) fn open_create_event_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next_num = self
            .detail
            .as_ref()
            .and_then(|d| d.last_tree.as_ref())
            .map(|t| t.nodes.len() + 1)
            .unwrap_or(1);
        let default_horizon = self
            .detail
            .as_ref()
            .and_then(|d| d.framing_document.as_ref())
            .map(|f| f.time_horizon.as_str())
            .filter(|h| !h.is_empty())
            .unwrap_or("strategic")
            .to_string();
        let suggested_id = format!("e{next_num}");
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::CreateEvent {
            id_editor: single_line_editor("e.g. e1", Some(&suggested_id), window, cx),
            name_editor: single_line_editor("Short event name", None, window, cx),
            question_editor: single_line_editor(
                "Yes/No question with specific date/criteria",
                None,
                window,
                cx,
            ),
            deadline_editor: single_line_editor("YYYY-MM-DD", None, window, cx),
            probability_editor: single_line_editor("0.5 or 50%", Some("50%"), window, cx),
            horizon_editor: single_line_editor(
                "tactical | strategic | long_term",
                Some(&default_horizon),
                window,
                cx,
            ),
            basis_editor: single_line_editor(
                "technical_feasibility | scaling_distribution",
                None,
                window,
                cx,
            ),
            parent_id_editor: single_line_editor("Optional parent event id", None, window, cx),
            p_given_no_editor: single_line_editor("e.g. 20%", None, window, cx),
            p_given_yes_editor: single_line_editor("e.g. 80%", None, window, cx),
        });
        cx.notify();
    }

    pub(crate) fn submit_create_event_form(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::CreateEvent {
            id_editor,
            name_editor,
            question_editor,
            deadline_editor,
            probability_editor,
            horizon_editor,
            basis_editor,
            parent_id_editor,
            p_given_no_editor,
            p_given_yes_editor,
        }) = &self.active_form
        else {
            return;
        };
        let Some(detail) = &self.detail else {
            return;
        };
        let id = id_editor.read(cx).text(cx).trim().to_string();
        let name = name_editor.read(cx).text(cx).trim().to_string();
        let question = question_editor.read(cx).text(cx).trim().to_string();
        let deadline = deadline_editor.read(cx).text(cx).trim().to_string();
        let prob_raw = probability_editor.read(cx).text(cx);
        let horizon = horizon_editor.read(cx).text(cx).trim().to_string();
        let basis_raw = basis_editor.read(cx).text(cx).trim().to_string();
        let parent_raw = parent_id_editor.read(cx).text(cx).trim().to_string();
        let p_no_raw = p_given_no_editor.read(cx).text(cx);
        let p_yes_raw = p_given_yes_editor.read(cx).text(cx);

        if id.is_empty() || name.is_empty() || question.is_empty() || deadline.is_empty() {
            self.mutation_error =
                Some("Event ID, name, question, and deadline (YYYY-MM-DD) are required.".into());
            cx.notify();
            return;
        }
        let probability = match parse_probability_input(&prob_raw) {
            Ok(p) => p,
            Err(msg) => {
                self.mutation_error = Some(msg.into());
                cx.notify();
                return;
            }
        };
        let depends_on = if parent_raw.is_empty() {
            Vec::new()
        } else {
            let p_no = match parse_probability_input(&p_no_raw) {
                Ok(p) => p,
                Err(msg) => {
                    self.mutation_error = Some(format!("P(event | parent NO): {msg}").into());
                    cx.notify();
                    return;
                }
            };
            let p_yes = match parse_probability_input(&p_yes_raw) {
                Ok(p) => p,
                Err(msg) => {
                    self.mutation_error = Some(format!("P(event | parent YES): {msg}").into());
                    cx.notify();
                    return;
                }
            };
            vec![DependencyView {
                parent_event_ids: vec![parent_raw],
                conditionals: vec![p_no, p_yes],
            }]
        };

        let new_node = EventNodeView {
            id: id.clone(),
            name,
            question,
            deadline,
            time_horizon: if horizon.is_empty() {
                "strategic".to_string()
            } else {
                horizon
            },
            scenario_type: detail
                .last_tree
                .as_ref()
                .map(|t| t.scenario_type.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "company_analysis".to_string()),
            subject: detail.subject.clone(),
            probability,
            marginal_probability: probability,
            certainty_distance: (probability - 0.5).abs() * 2.0,
            certainty_tier: String::new(),
            basis: (!basis_raw.is_empty()).then_some(basis_raw),
            depends_on,
            sub_questions: Vec::new(),
            base_rate: None,
            reference_class: None,
            update_count: 0,
        };
        let mut events_json: Vec<serde_json::Value> = detail
            .last_tree
            .as_ref()
            .map(|t| t.nodes.iter().map(|n| n.to_scenario_event_json()).collect())
            .unwrap_or_default();
        events_json.push(new_node.to_scenario_event_json());
        self.quantify_events(events_json, format!("Added event '{id}'."), cx);
    }

    pub(crate) fn open_edit_event_form(
        &mut self,
        event_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self
            .detail
            .as_ref()
            .and_then(|d| d.last_tree.as_ref())
            .and_then(|t| t.nodes.iter().find(|n| n.id == event_id))
            .cloned()
        else {
            return;
        };
        let first_single_parent = node
            .depends_on
            .first()
            .filter(|d| d.parent_event_ids.len() == 1 && d.conditionals.len() == 2);
        let parent_init = first_single_parent.map(|d| d.parent_event_ids[0].clone());
        let p_no_init = first_single_parent.map(|d| format_probability_input(d.conditionals[0]));
        let p_yes_init = first_single_parent.map(|d| format_probability_input(d.conditionals[1]));
        let prob_str = format_probability_input(node.probability);
        // Snapshot the originals so a name-only save can preserve the exact
        // probability and the full dependency vector (including groups this
        // single-parent form cannot represent).
        let original = EditEventOriginals {
            probability: node.probability,
            probability_text: prob_str.clone(),
            depends_on: node.depends_on.clone(),
            parent_text: parent_init.clone().unwrap_or_default(),
            p_no_text: p_no_init.clone().unwrap_or_default(),
            p_yes_text: p_yes_init.clone().unwrap_or_default(),
            p_no_value: first_single_parent.map(|d| d.conditionals[0]),
            p_yes_value: first_single_parent.map(|d| d.conditionals[1]),
        };

        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::EditEvent {
            original_id: node.id,
            original,
            name_editor: single_line_editor("Short event name", Some(&node.name), window, cx),
            question_editor: single_line_editor(
                "Yes/No question",
                Some(&node.question),
                window,
                cx,
            ),
            deadline_editor: single_line_editor("YYYY-MM-DD", Some(&node.deadline), window, cx),
            probability_editor: single_line_editor("0.5 or 50%", Some(&prob_str), window, cx),
            horizon_editor: single_line_editor(
                "tactical | strategic | long_term",
                Some(if node.time_horizon.is_empty() {
                    "strategic"
                } else {
                    node.time_horizon.as_str()
                }),
                window,
                cx,
            ),
            basis_editor: single_line_editor(
                "technical_feasibility | scaling_distribution",
                node.basis.as_deref(),
                window,
                cx,
            ),
            parent_id_editor: single_line_editor(
                "Optional parent event id",
                parent_init.as_deref(),
                window,
                cx,
            ),
            p_given_no_editor: single_line_editor("e.g. 20%", p_no_init.as_deref(), window, cx),
            p_given_yes_editor: single_line_editor("e.g. 80%", p_yes_init.as_deref(), window, cx),
        });
        cx.notify();
    }

    pub(crate) fn submit_edit_event_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::EditEvent {
            original_id,
            original,
            name_editor,
            question_editor,
            deadline_editor,
            probability_editor,
            horizon_editor,
            basis_editor,
            parent_id_editor,
            p_given_no_editor,
            p_given_yes_editor,
        }) = &self.active_form
        else {
            return;
        };
        let Some(tree) = self.detail.as_ref().and_then(|d| d.last_tree.as_ref()) else {
            return;
        };
        let original_id = original_id.clone();
        let name = name_editor.read(cx).text(cx).trim().to_string();
        let question = question_editor.read(cx).text(cx).trim().to_string();
        let deadline = deadline_editor.read(cx).text(cx).trim().to_string();
        let prob_raw = probability_editor.read(cx).text(cx);
        let horizon = horizon_editor.read(cx).text(cx).trim().to_string();
        let basis_raw = basis_editor.read(cx).text(cx).trim().to_string();
        let parent_raw = parent_id_editor.read(cx).text(cx).trim().to_string();
        let p_no_raw = p_given_no_editor.read(cx).text(cx);
        let p_yes_raw = p_given_yes_editor.read(cx).text(cx);

        if name.is_empty() || question.is_empty() || deadline.is_empty() {
            self.mutation_error = Some("Name, question, and deadline are required.".into());
            cx.notify();
            return;
        }
        let probability = match resolve_edited_probability(original, &prob_raw) {
            Ok(p) => p,
            Err(msg) => {
                self.mutation_error = Some(msg.into());
                cx.notify();
                return;
            }
        };
        let updated_depends_on =
            match resolve_edited_depends_on(original, &parent_raw, &p_no_raw, &p_yes_raw) {
                Ok(depends_on) => depends_on,
                Err(msg) => {
                    self.mutation_error = Some(msg.into());
                    cx.notify();
                    return;
                }
            };

        let events_json: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .map(|n| {
                if n.id == original_id {
                    let mut edited = n.clone();
                    edited.name = name.clone();
                    edited.question = question.clone();
                    edited.deadline = deadline.clone();
                    edited.probability = probability;
                    if !horizon.is_empty() {
                        edited.time_horizon = horizon.clone();
                    }
                    edited.basis = (!basis_raw.is_empty()).then_some(basis_raw.clone());
                    // Untouched dependency fields preserve the original
                    // vector; edited fields replace it (F025).
                    edited.depends_on = updated_depends_on.clone();
                    edited.to_scenario_event_json()
                } else {
                    n.to_scenario_event_json()
                }
            })
            .collect();

        self.quantify_events(events_json, format!("Updated event '{original_id}'."), cx);
    }

    pub(crate) fn open_delete_event_confirm(
        &mut self,
        event_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(detail) = &self.detail else {
            return;
        };
        let Some(tree) = detail.last_tree.as_ref() else {
            return;
        };
        let Some(node) = tree.nodes.iter().find(|n| n.id == event_id) else {
            return;
        };
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::ConfirmDeleteEvent {
            project_id: detail.project_id.clone(),
            event_id: node.id.clone(),
            event_name: node.name.clone(),
            dependent_children: dependent_children_of(tree, event_id),
            is_last_event: tree.nodes.len() <= 1,
        });
        cx.notify();
    }

    pub(crate) fn submit_delete_event(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::ConfirmDeleteEvent {
            project_id,
            event_id,
            ..
        }) = &self.active_form
        else {
            return;
        };
        let (project_id, event_id) = (project_id.clone(), event_id.clone());
        let Some(detail) = &self.detail else {
            return;
        };
        if detail.project_id != project_id {
            // The confirmation was opened against a different project; the
            // selection moved underneath it. Refuse rather than delete the
            // replacement project's event.
            self.active_form = None;
            self.mutation_error = Some(
                "The project changed before the delete was confirmed; nothing was deleted.".into(),
            );
            cx.notify();
            return;
        }
        let Some(tree) = &detail.last_tree else {
            return;
        };
        let remaining = remove_event_and_clean_dependents(tree, &event_id);
        if remaining.is_empty() {
            let project_id = detail.project_id.clone();
            self.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({
                    "project_id": project_id,
                    "clear_tree": true,
                }),
                "Clear tree failed",
                move |panel, cx| {
                    panel.active_form = None;
                    panel.status_notice = Some(format!("Deleted final event '{event_id}'.").into());
                    panel.fetch_project_detail(cx);
                },
            );
        } else {
            self.quantify_events(remaining, format!("Deleted event '{event_id}'."), cx);
        }
    }

    fn quantify_events(
        &mut self,
        events_json: Vec<serde_json::Value>,
        success_notice: String,
        cx: &mut Context<Self>,
    ) {
        self.dispatch_mutation(
            cx,
            QUANTIFY_TOOL,
            serde_json::json!({ "events": events_json }),
            "Quantify failed",
            move |panel, cx| {
                panel.active_form = None;
                panel.status_notice = Some(success_notice.into());
                panel.last_changes = None;
                panel.fetch_projects(cx);
            },
        );
    }

    // ── Form openers & submitters (Declare, Resolve, Signposts, Link Board) ─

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
        if self.submitting {
            return;
        }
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
        let events_json: Vec<serde_json::Value> = tree
            .nodes
            .iter()
            .map(|n| n.to_scenario_event_json())
            .collect();
        let reviewed_marginals: std::collections::BTreeMap<_, _> = tree
            .nodes
            .iter()
            .map(|node| (&node.id, node.marginal_probability))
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
            "reviewed_marginals": reviewed_marginals,
            "resolution_at": resolution_at,
            "resolver": resolver,
        });
        self.dispatch_mutation(cx, DECLARE_TOOL, args, "Declare failed", |panel, cx| {
            panel.active_form = None;
            panel.status_notice = Some("Prospective forecast declared and frozen.".into());
            panel.fetch_project_detail(cx);
        });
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
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::ResolveOutcome {
            forecast_id,
            event_id,
            occurred,
            ..
        }) = &self.active_form
        else {
            return;
        };
        let forecast_id = forecast_id.clone();
        let event_id = event_id.clone();
        let occurred = *occurred;
        let args = serde_json::json!({
            "forecast_id": forecast_id,
            "outcomes": [{ "event_id": event_id, "occurred": occurred }],
        });
        self.dispatch_mutation(cx, SCORE_TOOL, args, "Score failed", |panel, cx| {
            panel.active_form = None;
            panel.status_notice = Some("Outcome recorded and scored.".into());
            panel.fetch_project_detail(cx);
        });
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
        self.persist_indicators(project_id, indicators, true, cx);
    }

    pub(crate) fn open_edit_signpost_form(
        &mut self,
        indicator_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ind) = self
            .detail
            .as_ref()
            .and_then(|d| d.indicators.iter().find(|i| i.id == indicator_id))
            .cloned()
        else {
            return;
        };
        self.mutation_error = None;
        self.active_form = Some(ActiveScenarioForm::EditSignpost {
            indicator_id: ind.id,
            label_editor: single_line_editor("Signpost label", Some(&ind.label), window, cx),
            target_event_editor: single_line_editor(
                "Target event ID (optional)",
                ind.target_event_id.as_deref(),
                window,
                cx,
            ),
            note_editor: single_line_editor("Note (optional)", ind.note.as_deref(), window, cx),
        });
        cx.notify();
    }

    pub(crate) fn submit_edit_signpost_form(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(ActiveScenarioForm::EditSignpost {
            indicator_id,
            label_editor,
            target_event_editor,
            note_editor,
        }) = &self.active_form
        else {
            return;
        };
        let indicator_id = indicator_id.clone();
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
        if let Some(ind) = indicators.iter_mut().find(|i| i.id == indicator_id) {
            ind.label = label;
            ind.target_event_id = (!target_raw.is_empty()).then_some(target_raw);
            ind.note = (!note_raw.is_empty()).then_some(note_raw);
        }
        let project_id = detail.project_id.clone();
        self.persist_indicators(project_id, indicators, true, cx);
    }

    pub(crate) fn delete_signpost(
        &mut self,
        indicator_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(detail) = &self.detail else {
            return;
        };
        let mut indicators = detail.indicators.clone();
        let before = indicators.len();
        indicators.retain(|i| i.id != indicator_id);
        if indicators.len() == before {
            return;
        }
        let project_id = detail.project_id.clone();
        self.persist_indicators(project_id, indicators, false, cx);
    }

    pub(crate) fn cycle_signpost_status(
        &mut self,
        indicator_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let Some(detail) = &self.detail else {
            return;
        };
        let mut indicators = detail.indicators.clone();
        if let Some(ind) = indicators.iter_mut().find(|i| i.id == indicator_id) {
            ind.status = ind.next_status().to_string();
            let project_id = detail.project_id.clone();
            self.persist_indicators(project_id, indicators, false, cx);
        }
    }

    fn persist_indicators(
        &mut self,
        project_id: String,
        indicators: Vec<IndicatorView>,
        close_form_on_success: bool,
        cx: &mut Context<Self>,
    ) {
        if self.submitting {
            return;
        }
        let args = serde_json::json!({
            "project_id": project_id,
            "indicators": indicators,
        });
        self.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            args,
            "Signpost update failed",
            move |panel, cx| {
                if close_form_on_success {
                    panel.active_form = None;
                }
                panel.status_notice = Some("Signposts updated.".into());
                panel.fetch_project_detail(cx);
            },
        );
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
        if self.submitting {
            return;
        }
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
        let args = serde_json::json!({
            "project_id": project_id,
            "linked_board_id": board_id,
        });
        self.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            args,
            "Link board failed",
            |panel, cx| {
                panel.active_form = None;
                panel.status_notice = Some("Linked Kanban board updated.".into());
                panel.fetch_project_detail(cx);
            },
        );
    }

    pub(crate) fn clear_linked_board(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some(project_id) = self.selected_project_id.clone() else {
            return;
        };
        let args = serde_json::json!({
            "project_id": project_id,
            "clear_linked_board": true,
        });
        self.dispatch_mutation(
            cx,
            PROJECT_UPDATE_TOOL,
            args,
            "Unlink failed",
            |panel, cx| {
                panel.active_form = None;
                panel.status_notice = Some("Kanban board unlinked.".into());
                panel.fetch_project_detail(cx);
            },
        );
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
        let generation = self.selection_generation.get();
        let args = serde_json::json!({
            "board_id": board_id,
            "title": question,
            "description": format!("{LINKED_EVENT_MARKER} {event_id}"),
            "idempotency_key": uuid::Uuid::new_v4().to_string(),
        });
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(KANBAN_SERVER_NAME, KANBAN_TASK_CREATE_TOOL, args)
                .await;
            let _ = this.update(cx, |panel, cx| {
                if !panel.selection_generation.is_current(generation) {
                    return;
                }
                match result {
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
            .child(h_flex().gap_2().child(picker_menu).child(view_toggle))
            .child(
                h_flex()
                    .gap_2()
                    .when_some(cal_pill, |row, pill| {
                        row.child(Label::new(pill).size(LabelSize::XSmall).color(Color::Muted))
                    })
                    .child(
                        Button::new("hdr-new-project", "+ New Project")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_create_project_form(window, cx);
                            })),
                    )
                    .when(self.detail.is_some(), |row| {
                        row.child(
                            Button::new("hdr-add-event", "+ Add Event")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_create_event_form(window, cx);
                                })),
                        )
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
                        .child(
                            Button::new("hdr-delete-project", "Delete")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_delete_project_confirm(window, cx);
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
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("edit-charter", "Edit Charter")
                                        .style(ButtonStyle::Subtle)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_edit_charter_form(window, cx);
                                        })),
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
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.charter_expanded = !this.charter_expanded;
                                            cx.notify();
                                        },
                                    )),
                                ),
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
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("tree-add-event", "+ Add Event")
                            .style(ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_create_event_form(window, cx);
                            })),
                    )
                    .child(
                        Button::new("tree-launch-steer", "Launch Brainstorm & Extract in Steer")
                            .style(ButtonStyle::Subtle)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.prompt_in_steer(
                                    "Run scenario_brainstorm for the active project and propose candidate events with deadlines and dependencies.",
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }
}

impl EventEmitter<ItemEvent> for ScenariosPanel {}

impl SteerPanel for ScenariosPanel {
    fn steer_surface_mut(&mut self) -> &mut SteerSurface {
        &mut self.steer
    }

    /// Lazily construct the cross-domain ConversationView for Steer mode.
    /// The curator can create scenario projects, declare events, and compare
    /// forecasts with any other domain tools the analysis requires. The
    /// project-scoped system prompt is rebuilt from the current selection,
    /// so a resumed thread steers against the project on screen.
    fn ensure_steer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                compact_system_prompt: steer_compact_prompt(
                    self.selected_project_id.as_deref(),
                    fq,
                ),
                fs,
                project,
                workspace,
            },
            hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES,
            &["scenario_", "forecast_", "market_", "mcda_"],
            window,
            cx,
        );
    }
}

impl Render for ScenariosPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.steer.conversation().is_none() {
            self.ensure_steer(window, cx);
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
            .map(|form| render_active_form(form, self.submitting, cx));

        let body: AnyElement = match &self.detail {
            None => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .p_4()
                .child(
                    Label::new(if self.projects.is_empty() {
                        "No scenario projects yet. Create one above or start in the Steer pane below."
                    } else {
                        "Loading scenario project…"
                    })
                    .color(Color::Muted),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("empty-new-project", "+ New Project")
                                .style(ButtonStyle::Filled)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_create_project_form(window, cx);
                                })),
                        )
                        .child(
                            Button::new("empty-start-steer", "Start Scenario in Steer")
                                .style(ButtonStyle::Subtle)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prompt_in_steer(
                                        "Start a new scenario-planning project: triage my focal question and run the 7-turn framing conversation.",
                                        window,
                                        cx,
                                    );
                                })),
                        ),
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
        };

        let upper_workbench = v_flex()
            .size_full()
            .min_h_0()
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
            .child(div().flex_1().min_h_0().overflow_hidden().child(body));

        hkask_steer::render_vertical_split(
            "scenarios-panel",
            self.split.bottom_fraction(),
            upper_workbench,
            self.thread_picker.clone(),
            self.steer.conversation().cloned(),
            |this| &mut this.split,
            cx,
        )
    }
}

hkask_steer::center_pane_panel_impls! {
    panel = ScenariosPanel,
    serialized_kind = "ScenariosPanel",
    tab_title = |this: &ScenariosPanel| match &this.selected_project_id {
        Some(id) => format!("Scenarios: {id}").into(),
        None => "Scenarios".into(),
    },
    tab_icon = Icon::new(IconName::Sparkle).color(Color::Muted),
    telemetry = Some("Scenarios Panel Opened"),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EventNodeView, EventTreeView};
    use workspace::item::SerializableItem;

    static INVOKER_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[derive(Clone)]
    struct FakeInvoker {
        calls: Arc<std::sync::Mutex<Vec<(String, String, serde_json::Value)>>>,
        response: Arc<std::sync::Mutex<Result<String, hkask_tool_invoker::InvokeError>>>,
        fail_followups: bool,
    }

    impl FakeInvoker {
        fn new(response: Result<String, hkask_tool_invoker::InvokeError>) -> Self {
            Self {
                calls: Arc::new(std::sync::Mutex::new(Vec::new())),
                response: Arc::new(std::sync::Mutex::new(response)),
                fail_followups: false,
            }
        }

        fn success() -> Self {
            Self::new(Ok(serde_json::json!({"content": {}}).to_string()))
        }

        fn success_with_failed_followups() -> Self {
            Self {
                fail_followups: true,
                ..Self::success()
            }
        }
    }

    impl hkask_tool_invoker::ToolInvoker for FakeInvoker {
        fn invoke_tool(
            &self,
            server: &str,
            tool: &str,
            args: serde_json::Value,
        ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
            self.calls
                .lock()
                .expect("calls")
                .push((server.to_string(), tool.to_string(), args));
            if self.fail_followups && (tool == PROJECT_LIST_TOOL || tool == PROJECT_GET_TOOL) {
                return Task::ready(Ok(serde_json::json!({
                    "error": "follow-up refresh disabled in closure test",
                    "kind": "unavailable"
                })
                .to_string()));
            }
            Task::ready(self.response.lock().expect("response").clone())
        }
    }

    struct QueuedInvoker {
        responses: Arc<
            std::sync::Mutex<
                std::collections::VecDeque<Result<String, hkask_tool_invoker::InvokeError>>,
            >,
        >,
    }

    impl hkask_tool_invoker::ToolInvoker for QueuedInvoker {
        fn invoke_tool(
            &self,
            _server: &str,
            _tool: &str,
            _args: serde_json::Value,
        ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
            let response = self
                .responses
                .lock()
                .expect("responses")
                .pop_front()
                .expect("one queued response per invocation");
            Task::ready(response)
        }
    }

    /// An invoker that returns pre-built tasks, so a test decides exactly when
    /// each response lands — including an older request landing after a newer one.
    struct QueuedTaskInvoker {
        tasks: Arc<
            std::sync::Mutex<
                std::collections::VecDeque<Task<Result<String, hkask_tool_invoker::InvokeError>>>,
            >,
        >,
    }

    impl QueuedTaskInvoker {
        fn new(tasks: Vec<Task<Result<String, hkask_tool_invoker::InvokeError>>>) -> Self {
            Self {
                tasks: Arc::new(std::sync::Mutex::new(tasks.into())),
            }
        }
    }

    impl hkask_tool_invoker::ToolInvoker for QueuedTaskInvoker {
        fn invoke_tool(
            &self,
            _server: &str,
            _tool: &str,
            _args: serde_json::Value,
        ) -> Task<Result<String, hkask_tool_invoker::InvokeError>> {
            self.tasks
                .lock()
                .expect("tasks")
                .pop_front()
                .expect("one queued task per invocation")
        }
    }

    fn project_list_response(projects: &[(&str, &str)], changes: u64) -> String {
        let projects: Vec<_> = projects
            .iter()
            .map(|(id, subject)| serde_json::json!({ "project_id": id, "subject": subject }))
            .collect();
        serde_json::json!({
            "content": { "projects": projects, "changes": changes, "store_errors": [] }
        })
        .to_string()
    }

    fn tool_error(message: &str) -> String {
        serde_json::json!({ "error": message, "kind": "unavailable" }).to_string()
    }

    fn test_panel(cx: &mut Context<ScenariosPanel>) -> ScenariosPanel {
        let weak = cx.weak_entity();
        let thread_picker = hkask_steer::steering_thread_picker(&weak, cx);
        ScenariosPanel {
            projects: Vec::new(),
            selected_project_id: None,
            selection_generation: hkask_panel_ui::RequestGeneration::new(),
            project_list_generation: hkask_panel_ui::RequestGeneration::new(),
            mutation_generation: hkask_panel_ui::RequestGeneration::new(),
            evidence_generation: hkask_panel_ui::RequestGeneration::new(),
            detail: None,
            linked_tasks: Vec::new(),
            drifts: Vec::new(),
            last_changes: None,
            store_errors: Vec::new(),
            fetch_error: None,
            mutation_error: None,
            status_notice: None,
            active_view: ScenarioViewKind::EventTree,
            selected_event_id: None,
            graph_widget: None,
            last_tree_fingerprint: None,
            active_form: None,
            submitting: false,
            charter_expanded: true,
            project_picker_handle: PopoverMenuHandle::default(),
            steer: SteerSurface::new(),
            thread_picker,
            split: hkask_steer::VerticalSplitState::default(),
            project: None,
            fs: None,
            workspace_handle: None,
            focus_handle: cx.focus_handle(),
            _refresh_task: Task::ready(()),
        }
    }

    fn add_test_panel(
        cx: &mut gpui::TestAppContext,
    ) -> (Entity<ScenariosPanel>, &mut gpui::VisualTestContext) {
        init_test_globals(cx);
        let window = cx.add_window(|_, _| gpui::EmptyView);
        let cx = gpui::VisualTestContext::from_window(*window, cx).into_mut();
        let panel = cx.new(|cx| test_panel(cx));
        (panel, cx)
    }

    fn install_invoker(
        invoker: impl hkask_tool_invoker::ToolInvoker + 'static,
    ) -> std::sync::MutexGuard<'static, ()> {
        let guard = INVOKER_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        hkask_tool_invoker::set_tool_invoker(Some(Arc::new(invoker)));
        guard
    }

    fn init_test_globals(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            if !cx.has_global::<settings::SettingsStore>() {
                settings::init(cx);
            }
            cx.set_global(db::AppDatabase::test_new());
            if !cx.has_global::<theme::GlobalTheme>() {
                theme_settings::init(theme::LoadThemes::JustBase, cx);
            }
            editor::init(cx);
        });
    }

    fn sample_indicator() -> IndicatorView {
        IndicatorView {
            id: "indicator-1".into(),
            label: "Signpost".into(),
            target_event_id: None,
            status: "watching".into(),
            note: None,
        }
    }

    fn sample_detail() -> ProjectDetail {
        ProjectDetail {
            project_id: "P1".into(),
            subject: "Subject".into(),
            framing_document: None,
            last_tree: Some(EventTreeView {
                subject: "Subject".into(),
                time_horizon: "strategic".into(),
                scenario_type: "company_analysis".into(),
                event_count: 1,
                joint_probability: 0.5,
                root_ids: vec!["e1".into()],
                topo_order: vec!["e1".into()],
                approximation_note: None,
                nodes: vec![EventNodeView {
                    id: "e1".into(),
                    name: "Event".into(),
                    question: "Question?".into(),
                    deadline: "2027-01-01".into(),
                    time_horizon: "strategic".into(),
                    scenario_type: "company_analysis".into(),
                    subject: "Subject".into(),
                    probability: 0.5,
                    marginal_probability: 0.5,
                    certainty_distance: 0.0,
                    certainty_tier: "proximate".into(),
                    basis: None,
                    depends_on: Vec::new(),
                    sub_questions: Vec::new(),
                    base_rate: None,
                    reference_class: None,
                    update_count: 0,
                }],
            }),
            last_tree_at: None,
            linked_board_id: None,
            linked_goal_id: None,
            indicators: vec![sample_indicator()],
            update_history: Vec::new(),
            forecasts: Vec::new(),
            calibration: None,
            created_at: String::new(),
            updated_at: String::new(),
            changes: 0,
        }
    }

    #[test]
    fn serializable_item_registration_is_pinned() {
        assert_eq!(
            ScenariosPanel::serialized_item_kind(),
            "ScenariosPanel",
            "the serialized kind string is the dock persistence identity"
        );
        let source = include_str!("scenarios_panel.rs");
        assert!(
            source.contains("register_serializable_item::<ScenariosPanel>(cx)"),
            "scenarios_panel::init must register the serializable item — dock persistence depends on it"
        );
    }

    #[test]
    fn active_project_clause_is_byte_identical() {
        assert_eq!(active_project_clause(None, None), "");
        assert_eq!(active_project_clause(None, Some("ignored")), "");
        assert_eq!(
            active_project_clause(Some("ACME"), None),
            "\nThe active scenario project is `ACME`."
        );
        assert_eq!(
            active_project_clause(Some("ACME"), Some("   ")),
            "\nThe active scenario project is `ACME`."
        );
        assert_eq!(
            active_project_clause(Some("ACME"), Some("Will ACME ship v2?")),
            "\nThe active scenario project is `ACME` — focal question: \"Will ACME ship v2?\"."
        );
    }

    #[test]
    fn steer_prompt_advertises_only_known_scenario_tools() {
        // verify_tool_advertisement panics in debug builds on any unknown tool name.
        let prompt = steer_system_prompt(Some("ACME"), Some("Will ACME ship v2?"));
        assert!(prompt.contains("scenario_project_list"));
        assert!(prompt.contains("scenario_project_get"));
        assert!(prompt.contains("scenario_declare"));
        assert!(prompt.contains("scenario_score"));
        assert!(prompt.contains("ACME"));
        // The name promises containment, not mere presence: every tool the
        // prompt advertises under the advertised prefixes must exist in the
        // server's TOOL_NAMES (same check the kanban/nostr panels run).
        const PREFIXES: &[&str] = &["scenario_", "forecast_", "market_", "mcda_"];
        let advertised = hkask_steer::advertised_tool_names(&prompt, PREFIXES);
        assert!(
            !advertised.is_empty(),
            "the prompt must advertise tools for this check to mean anything"
        );
        for name in advertised {
            assert!(
                hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES.contains(&name.as_str()),
                "the prompt advertises `{name}`, which is not in the server's TOOL_NAMES"
            );
        }
    }

    /// The compact panel context must not claim the full MCP tool surface.
    #[test]
    fn steer_compact_prompt_omits_the_full_tool_surface_claim() {
        let compact = steer_compact_prompt(Some("ACME"), Some("Will ACME ship v2?"));
        assert!(compact.contains("compact profile exposes"));
        assert!(compact.contains("ACME"));
        assert!(!compact.contains("full MCP"));
        assert!(
            hkask_steer::advertised_tool_names(
                &compact,
                &["scenario_", "forecast_", "market_", "mcda_"],
            )
            .is_empty(),
            "the compact panel context must not advertise scenario tools"
        );
    }

    /// F012: detail and linked-board responses are applicable only when the
    /// selection generation (and, for linked tasks, the linked board) still
    /// matches the request.
    #[test]
    fn async_response_guards_reject_stale_selection_and_board() {
        assert!(hkask_panel_ui::response_is_current("P1", 2, Some("P1"), 2));
        assert!(!hkask_panel_ui::response_is_current("P1", 2, Some("P2"), 2));
        assert!(!hkask_panel_ui::response_is_current("P1", 2, Some("P1"), 3));
        assert!(!hkask_panel_ui::response_is_current("P1", 2, None, 2));

        assert!(hkask_panel_ui::response_is_current("b1", 2, Some("b1"), 2));
        assert!(!hkask_panel_ui::response_is_current("b1", 2, Some("b1"), 3));
        assert!(!hkask_panel_ui::response_is_current("b1", 2, Some("b2"), 2));
        assert!(!hkask_panel_ui::response_is_current("b1", 2, None, 2));
    }

    #[gpui::test]
    async fn dispatch_mutation_success_applies_closure_and_clears_submitting(
        cx: &mut gpui::TestAppContext,
    ) {
        let fake = FakeInvoker::success();
        let calls = Arc::clone(&fake.calls);
        let _guard = install_invoker(fake);
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.submitting = true;
            panel.mutation_error = Some("old".into());
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({"project_id": "P1"}),
                "Test failed",
                |panel, _cx| {
                    panel.status_notice = Some("done".into());
                    panel.active_form = None;
                    panel.last_changes = None;
                },
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.mutation_error, None);
            assert_eq!(panel.status_notice.as_deref(), Some("done"));
            assert!(panel.active_form.is_none());
            assert_eq!(panel.last_changes, None);
        });
        let calls = calls.lock().expect("calls");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, SCENARIOS_SERVER);
        assert_eq!(calls[0].1, PROJECT_UPDATE_TOOL);
        assert_eq!(calls[0].2["project_id"], "P1");
    }

    #[gpui::test]
    async fn dispatch_mutation_tool_error_uses_typed_message(cx: &mut gpui::TestAppContext) {
        let fake = FakeInvoker::new(Ok(serde_json::json!({
            "error": "boom",
            "kind": "unavailable"
        })
        .to_string()));
        let _guard = install_invoker(fake);
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.submitting = true;
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({}),
                "Test failed",
                |panel, _cx| panel.status_notice = Some("must not run".into()),
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.mutation_error.as_deref(), Some("boom"));
            assert_eq!(panel.status_notice, None);
        });
    }

    #[gpui::test]
    async fn dispatch_mutation_transport_error_uses_prefix(cx: &mut gpui::TestAppContext) {
        let fake = FakeInvoker::new(Err(hkask_tool_invoker::InvokeError::Unavailable(
            "down".into(),
        )));
        let _guard = install_invoker(fake);
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.submitting = true;
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({}),
                "Test failed",
                |panel, _cx| panel.status_notice = Some("must not run".into()),
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.mutation_error.as_deref(), Some("Test failed: down"));
            assert_eq!(panel.status_notice, None);
        });
    }

    #[gpui::test]
    async fn dispatch_mutation_ignores_a_stale_error_response(cx: &mut gpui::TestAppContext) {
        let responses = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            Err(hkask_tool_invoker::InvokeError::Unavailable("down".into())),
            Ok(serde_json::json!({"content": {}}).to_string()),
        ])));
        let _guard = install_invoker(QueuedInvoker { responses });
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({"project_id": "P1"}),
                "First failed",
                |panel, _cx| {
                    panel.last_changes = Some(1);
                },
            );
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({"project_id": "P2"}),
                "Second failed",
                |panel, _cx| {
                    panel.status_notice = Some("second".into());
                },
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.status_notice.as_deref(), Some("second"));
            assert_eq!(panel.mutation_error, None);
            assert_eq!(panel.last_changes, None);
        });
    }

    #[gpui::test]
    async fn dispatch_mutation_ignores_a_stale_success_response(cx: &mut gpui::TestAppContext) {
        let responses = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::from([
            Ok(serde_json::json!({"content": {}}).to_string()),
            Ok(serde_json::json!({"content": {}}).to_string()),
        ])));
        let _guard = install_invoker(QueuedInvoker { responses });
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({"project_id": "P1"}),
                "First failed",
                |panel, _cx| {
                    panel.last_changes = Some(1);
                    panel.status_notice = Some("first".into());
                },
            );
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({"project_id": "P2"}),
                "Second failed",
                |panel, _cx| {
                    panel.status_notice = Some("second".into());
                },
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.status_notice.as_deref(), Some("second"));
            assert_eq!(panel.mutation_error, None);
            assert_eq!(panel.last_changes, None);
        });
    }

    #[gpui::test]
    async fn dispatch_mutation_without_invoker_is_a_noop(cx: &mut gpui::TestAppContext) {
        let _guard = install_invoker(FakeInvoker::success());
        hkask_tool_invoker::set_tool_invoker(None);
        let (panel, cx) = add_test_panel(cx);
        panel.update(cx, |panel, cx| {
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({}),
                "Test failed",
                |panel, _cx| panel.status_notice = Some("must not run".into()),
            );
        });
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.mutation_error, None);
            assert_eq!(panel.status_notice, None);
        });
    }

    #[gpui::test]
    async fn mutation_success_closures_keep_their_distinct_effects(cx: &mut gpui::TestAppContext) {
        let _guard = install_invoker(FakeInvoker::success_with_failed_followups());
        let (panel, cx) = add_test_panel(cx);

        // delete project: clears last_changes and names the project.
        panel.update(cx, |panel, _cx| {
            panel.last_changes = Some(7);
            panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteProject {
                project_id: "P1".into(),
                subject: "Subject".into(),
                forecast_count: 0,
            });
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.submit_delete_project(window, cx);
            });
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert_eq!(panel.last_changes, None);
            assert_eq!(
                panel.status_notice.as_deref(),
                Some("Deleted scenario project 'P1'.")
            );
        });

        // quantify: clears last_changes and uses the supplied notice.
        panel.update(cx, |panel, cx| {
            panel.last_changes = Some(8);
            panel.quantify_events(Vec::new(), "Quantified.".into(), cx);
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.last_changes, None);
            assert_eq!(panel.status_notice.as_deref(), Some("Quantified."));
        });

        #[gpui::test]
        async fn delete_event_confirmation_refuses_a_different_project(
            cx: &mut gpui::TestAppContext,
        ) {
            let (panel, cx) = add_test_panel(cx);
            cx.update(|window, cx| {
                panel.update(cx, |panel, cx| {
                    panel.detail = Some(sample_detail());
                    panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteEvent {
                        project_id: "P2".into(),
                        event_id: "e1".into(),
                        event_name: "Event".into(),
                        dependent_children: Vec::new(),
                        is_last_event: true,
                    });
                    panel.submit_delete_event(window, cx);
                });
            });
            panel.read_with(cx, |panel, _| {
                assert!(panel.active_form.is_none());
                assert!(
                    panel
                        .mutation_error
                        .as_deref()
                        .is_some_and(|error| error.contains("project changed")),
                    "the refusal must be visible: {:?}",
                    panel.mutation_error
                );
            });
        }

        // final-event clear tree: intentionally does not touch last_changes.
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.detail = Some(sample_detail());
                panel.last_changes = Some(9);
                panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteEvent {
                    project_id: "P1".into(),
                    event_id: "e1".into(),
                    event_name: "Event".into(),
                    dependent_children: Vec::new(),
                    is_last_event: true,
                });
                panel.submit_delete_event(window, cx);
            });
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert_eq!(panel.last_changes, Some(9));
            assert_eq!(
                panel.status_notice.as_deref(),
                Some("Deleted final event 'e1'.")
            );
        });

        // indicators: conditional form close and detail refresh.
        panel.update(cx, |panel, cx| {
            panel.active_form = Some(ActiveScenarioForm::ConfirmDeleteProject {
                project_id: "P1".into(),
                subject: "Subject".into(),
                forecast_count: 0,
            });
            panel.persist_indicators("P1".into(), vec![sample_indicator()], true, cx);
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert_eq!(panel.status_notice.as_deref(), Some("Signposts updated."));
        });

        // link board: exact notice and form close.
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.selected_project_id = Some("P1".into());
                panel.active_form = Some(ActiveScenarioForm::LinkBoard {
                    board_id_editor: single_line_editor("board", Some("B1"), window, cx),
                });
            });
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.submit_link_board_form(window, cx);
            });
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert_eq!(
                panel.status_notice.as_deref(),
                Some("Linked Kanban board updated.")
            );
        });

        // unlink board: exact notice.
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.selected_project_id = Some("P1".into());
                panel.clear_linked_board(window, cx);
            });
        });
        cx.run_until_parked();
        panel.read_with(cx, |panel, _| {
            assert!(panel.active_form.is_none());
            assert_eq!(
                panel.status_notice.as_deref(),
                Some("Kanban board unlinked.")
            );
        });
    }

    #[test]
    fn dispatch_tool_literals_exist_in_wire_tool_lists() {
        // Every tool name this panel can dispatch must exist in the server's
        // published TOOL_NAMES — a server-side rename must fail compilation
        // of this test, not fail silently at runtime.
        const SCENARIO_TOOLS: &[&str] = &[
            PROJECT_LIST_TOOL,
            PROJECT_GET_TOOL,
            PROJECT_UPDATE_TOOL,
            PROJECT_DELETE_TOOL,
            FRAME_DOCUMENT_TOOL,
            QUANTIFY_TOOL,
            RECOMPUTE_POSTERIORS_TOOL,
            DECLARE_TOOL,
            SCORE_TOOL,
        ];
        for tool in SCENARIO_TOOLS {
            assert!(
                hkask_ipc_wire::scenarios_wire::SCENARIOS_TOOL_NAMES.contains(tool),
                "dispatch literal `{tool}` is not in the scenarios server's TOOL_NAMES"
            );
        }
        for tool in [KANBAN_TASK_LIST_TOOL, KANBAN_TASK_CREATE_TOOL] {
            assert!(
                hkask_kata_kanban::wire::TOOL_NAMES.contains(&tool),
                "dispatch literal `{tool}` is not in the kata-kanban server's TOOL_NAMES"
            );
        }
    }

    /// expect: a slow project-list response cannot overwrite a newer list or
    /// move the selection to a project the operator did not choose.
    #[gpui::test]
    async fn stale_project_list_response_does_not_replace_newer_selection(
        cx: &mut gpui::TestAppContext,
    ) {
        let (panel, cx) = add_test_panel(cx);
        let executor = cx.background_executor.clone();
        let (tx1, rx1) = futures::channel::oneshot::channel();
        let (tx2, rx2) = futures::channel::oneshot::channel();
        let (tx3, rx3) = futures::channel::oneshot::channel();
        let (tx4, rx4) = futures::channel::oneshot::channel();
        let _guard = install_invoker(QueuedTaskInvoker::new(vec![
            executor.spawn(async move { rx1.await.expect("tx1") }),
            executor.spawn(async move { rx2.await.expect("tx2") }),
            executor.spawn(async move { rx3.await.expect("tx3") }),
            executor.spawn(async move { rx4.await.expect("tx4") }),
        ]));
        panel.update(cx, |panel, _| {
            panel.selected_project_id = Some("P1".into());
            panel.detail = None;
            panel.last_changes = None;
        });

        panel.update(cx, |panel, cx| panel.fetch_projects(cx));
        panel.update(cx, |panel, cx| panel.fetch_projects(cx));
        tx2.send(Ok(project_list_response(&[("P1", "P1"), ("P2", "P2")], 2)))
            .unwrap();
        tx3.send(Ok(tool_error("skip"))).unwrap();
        cx.run_until_parked();
        tx1.send(Ok(project_list_response(&[("P2", "P2")], 1)))
            .unwrap();
        tx4.send(Ok(tool_error("skip"))).unwrap();
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.selected_project_id.as_deref(), Some("P1"));
            assert_eq!(
                panel
                    .projects
                    .iter()
                    .map(|project| project.project_id.as_str())
                    .collect::<Vec<_>>(),
                vec!["P1", "P2"]
            );
            assert_eq!(panel.last_changes, Some(2));
        });
    }

    /// expect: an older evidence-commit failure cannot overwrite the newer
    /// commit's success status.
    #[gpui::test]
    async fn stale_evidence_commit_does_not_overwrite_newer_status(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = add_test_panel(cx);
        let executor = cx.background_executor.clone();
        let (tx1, rx1) = futures::channel::oneshot::channel();
        let (tx2, rx2) = futures::channel::oneshot::channel();
        let (tx3, rx3) = futures::channel::oneshot::channel();
        let _guard = install_invoker(QueuedTaskInvoker::new(vec![
            executor.spawn(async move { rx1.await.expect("tx1") }),
            executor.spawn(async move { rx2.await.expect("tx2") }),
            executor.spawn(async move { rx3.await.expect("tx3") }),
        ]));
        panel.update(cx, |panel, _| {
            panel.selected_project_id = Some("P1".into());
            panel.detail = Some(sample_detail());
            panel.mutation_error = None;
            panel.status_notice = None;
        });
        let items = vec![EvidenceCommitItem {
            event_id: "e1".into(),
            kind: EvidenceKind::Hard(1.0),
        }];

        panel.update(cx, |panel, cx| {
            panel.commit_graph_evidence("P1", items.clone(), cx)
        });
        panel.update(cx, |panel, cx| panel.commit_graph_evidence("P1", items, cx));
        tx2.send(Ok(serde_json::json!({ "content": {} }).to_string()))
            .unwrap();
        tx3.send(Ok(tool_error("skip"))).unwrap();
        cx.run_until_parked();
        tx1.send(Ok(tool_error("first commit failed"))).unwrap();
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.mutation_error, None);
            assert_eq!(
                panel.status_notice.as_deref(),
                Some("Evidence update saved.")
            );
        });
    }

    /// expect: an evidence commit does not invalidate a concurrent
    /// dispatch_mutation, whose submitting flag must still clear.
    #[gpui::test]
    async fn evidence_commit_does_not_strand_a_concurrent_mutation(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = add_test_panel(cx);
        let executor = cx.background_executor.clone();
        let (tx1, rx1) = futures::channel::oneshot::channel();
        let (tx2, rx2) = futures::channel::oneshot::channel();
        let (tx3, rx3) = futures::channel::oneshot::channel();
        let _guard = install_invoker(QueuedTaskInvoker::new(vec![
            executor.spawn(async move { rx1.await.expect("tx1") }),
            executor.spawn(async move { rx2.await.expect("tx2") }),
            executor.spawn(async move { rx3.await.expect("tx3") }),
        ]));
        panel.update(cx, |panel, _| {
            panel.selected_project_id = Some("P1".into());
            panel.detail = Some(sample_detail());
            panel.mutation_error = None;
            panel.status_notice = None;
        });
        let items = vec![EvidenceCommitItem {
            event_id: "e1".into(),
            kind: EvidenceKind::Hard(1.0),
        }];

        panel.update(cx, |panel, cx| {
            panel.dispatch_mutation(
                cx,
                PROJECT_UPDATE_TOOL,
                serde_json::json!({}),
                "test mutation",
                |panel, _cx| {
                    panel.status_notice = Some("dispatch done".into());
                },
            );
        });
        panel.update(cx, |panel, cx| panel.commit_graph_evidence("P1", items, cx));
        tx2.send(Ok(serde_json::json!({ "content": {} }).to_string()))
            .unwrap();
        tx3.send(Ok(tool_error("skip"))).unwrap();
        cx.run_until_parked();
        tx1.send(Ok(serde_json::json!({ "content": {} }).to_string()))
            .unwrap();
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert!(!panel.submitting);
            assert_eq!(panel.status_notice.as_deref(), Some("dispatch done"));
        });
    }

    /// expect: linked-task completion feedback belongs to the project that
    /// started it, not whichever project is selected when it lands.
    #[gpui::test]
    async fn linked_task_feedback_does_not_leak_into_a_new_project(cx: &mut gpui::TestAppContext) {
        let (panel, cx) = add_test_panel(cx);
        let executor = cx.background_executor.clone();
        let (tx1, rx1) = futures::channel::oneshot::channel();
        let (tx2, rx2) = futures::channel::oneshot::channel();
        let _guard = install_invoker(QueuedTaskInvoker::new(vec![
            executor.spawn(async move { rx1.await.expect("tx1") }),
            executor.spawn(async move { rx2.await.expect("tx2") }),
        ]));
        panel.update(cx, |panel, _| {
            panel.selected_project_id = Some("P1".into());
            let mut detail = sample_detail();
            detail.linked_board_id = Some("B1".into());
            panel.detail = Some(detail);
            panel.status_notice = None;
            panel.mutation_error = None;
        });

        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.create_linked_kanban_task("e1".into(), "Question?".into(), window, cx)
            });
        });
        panel.update(cx, |panel, cx| panel.select_project("P2".into(), cx));
        panel.update(cx, |panel, _| {
            let mut detail = sample_detail();
            detail.project_id = "P2".into();
            detail.linked_board_id = Some("B2".into());
            panel.detail = Some(detail);
        });
        tx1.send(Ok(
            serde_json::json!({ "content": { "task_id": "t1" } }).to_string()
        ))
        .unwrap();
        cx.run_until_parked();
        tx2.send(Ok(
            serde_json::json!({ "content": { "tasks": [] } }).to_string()
        ))
        .unwrap();
        cx.run_until_parked();

        panel.read_with(cx, |panel, _| {
            assert_eq!(panel.status_notice, None);
            assert_eq!(panel.mutation_error, None);
        });
    }
}
