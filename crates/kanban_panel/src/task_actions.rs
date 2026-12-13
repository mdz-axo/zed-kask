//! Task action forms and their handlers — create, edit, spawn, and delete
//! task UI, plus the board lifecycle handlers (create/rename/delete/export/
//! import board). Extracted from `kanban_panel.rs` — the handlers stay
//! methods on `KanbanPanel` (they mutate panel state and dispatch through the
//! panel's mutation pipeline); this module owns the form structs, the form
//! renderers, and the action handlers.
//!
//! Each form is a lightweight inline panel rendered below the board header.
//! Forms use `Editor::single_line` for text input (the panel-wide
//! compose form pattern). Form state is owned by the `KanbanPanel` so it
//! persists across re-renders.

use editor::Editor;
use gpui::{ClipboardItem, Context, Entity, Window};
use gpui_util::ResultExt;
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use serde_json::json;
use ui::prelude::*;

use crate::KanbanPanel;
use crate::{
    BOARD_CREATE_TOOL, BOARD_DELETE_TOOL, BOARD_EXPORT_NIP100_TOOL, BOARD_EXPORT_TOOL,
    BOARD_IMPORT_NIP100_TOOL, BOARD_IMPORT_TOOL, BOARD_UPDATE_TOOL, KANBAN_SERVER,
    NOSTR_ACCOUNT_TOOL, NOSTR_CLIENT_SERVER, NOSTR_DECODE_TOOL, NOSTR_FETCH_EVENTS_TOOL,
    NOSTR_PUBLISH_KANBAN_TOOL, RefreshTarget, TASK_ASSIGN_TOOL, TASK_CREATE_TOOL, TASK_DELETE_TOOL,
    TASK_SPAWN_TOOL, TASK_UNASSIGN_TOOL, TASK_UPDATE_TOOL, TaskActionKind, board_name_cap_error,
};

/// The form state for creating a new task.
pub(crate) struct CreateTaskForm {
    pub title: Entity<Editor>,
    pub description: Entity<Editor>,
    pub criteria: Entity<Editor>,
}

impl CreateTaskForm {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<KanbanPanel>) -> Self {
        Self {
            title: cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Task title", window, cx);
                editor
            }),
            description: cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text("Description (optional)", window, cx);
                editor
            }),
            criteria: cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text(
                    "Acceptance criteria, semicolon-separated (optional)",
                    window,
                    cx,
                );
                editor
            }),
        }
    }

    /// Collect the form values into a `kanban_task_create` args JSON.
    pub(crate) fn collect_args(&self, board_id: &str, cx: &gpui::App) -> serde_json::Value {
        let title = self.title.read(cx).text(cx);
        let description = self.description.read(cx).text(cx);
        let criteria_text = self.criteria.read(cx).text(cx);

        let mut args = json!({
            "board_id": board_id,
            "title": title,
        });

        if !description.trim().is_empty() {
            args["description"] = json!(description);
        }
        if !criteria_text.trim().is_empty() {
            let criteria: Vec<String> = criteria_text
                .split(';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !criteria.is_empty() {
                args["criteria"] = json!(criteria);
            }
        }
        args
    }
}

/// The form state for editing an existing task.
pub(crate) struct EditTaskForm {
    pub title: Entity<Editor>,
    pub description: Entity<Editor>,
    pub priority: Entity<Editor>,
    pub labels: Entity<Editor>,
    /// The task id being edited.
    pub task_id: String,
    initial_description: Option<String>,
    initial_priority: Option<String>,
    initial_labels: Vec<String>,
    /// The operator-reserved marker's current toggle state (P4).
    pub(crate) reserved: bool,
    /// The reserved state when the form opened — the patch sends
    /// `reserved` only when the toggle moved, like the description rule.
    initial_reserved: bool,
}

impl EditTaskForm {
    pub(crate) fn for_task(
        task_id: &str,
        current_title: &str,
        current_description: Option<&str>,
        current_priority: Option<&str>,
        current_labels: &[String],
        current_reserved: bool,
        window: &mut Window,
        cx: &mut Context<KanbanPanel>,
    ) -> Self {
        let title = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Task title", window, cx);
            editor.set_text(current_title.to_string(), window, cx);
            editor
        });
        let description = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Description (empty to clear)", window, cx);
            if let Some(desc) = current_description {
                editor.set_text(desc.to_string(), window, cx);
            }
            editor
        });
        let priority = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Priority: low, medium, high, critical", window, cx);
            if let Some(p) = current_priority {
                editor.set_text(p.to_string(), window, cx);
            }
            editor
        });
        let labels = cx.new(|cx| {
            let mut editor = Editor::single_line(window, cx);
            editor.set_placeholder_text("Labels, comma-separated", window, cx);
            if !current_labels.is_empty() {
                editor.set_text(current_labels.join(", "), window, cx);
            }
            editor
        });
        Self {
            title,
            description,
            priority,
            labels,
            task_id: task_id.to_string(),
            initial_description: current_description.map(str::to_string),
            initial_priority: current_priority.map(str::to_string),
            initial_labels: current_labels.to_vec(),
            reserved: current_reserved,
            initial_reserved: current_reserved,
        }
    }

    /// Collect the form values into a `kanban_task_update` args JSON.
    pub(crate) fn collect_args(&self, cx: &gpui::App) -> serde_json::Value {
        let title = self.title.read(cx).text(cx);
        let description = self.description.read(cx).text(cx);
        let priority = self.priority.read(cx).text(cx);
        let labels_text = self.labels.read(cx).text(cx);

        task_edit_args(
            &self.task_id,
            &title,
            &description,
            self.initial_description.as_deref(),
            &priority,
            self.initial_priority.as_deref(),
            &labels_text,
            &self.initial_labels,
            self.reserved,
            self.initial_reserved,
        )
    }
}

/// Build the edit patch: omitted fields keep their current server value.
/// Explicitly emptied prefilled description, priority, and labels clear them;
/// a moved reserved toggle sends its new value, an untouched one sends nothing (P4).
fn task_edit_args(
    task_id: &str,
    title: &str,
    description: &str,
    initial_description: Option<&str>,
    priority: &str,
    initial_priority: Option<&str>,
    labels_text: &str,
    initial_labels: &[String],
    reserved: bool,
    initial_reserved: bool,
) -> serde_json::Value {
    let mut args = json!({ "task_id": task_id });
    if !title.trim().is_empty() {
        args["title"] = json!(title);
    }
    if description != initial_description.unwrap_or_default() {
        args["description"] = json!(description);
    }
    let priority = priority.trim();
    if priority != initial_priority.unwrap_or_default().trim() {
        args["priority"] = json!(priority);
    }
    let labels: Vec<String> = labels_text
        .split(',')
        .map(str::trim)
        .filter(|label| !label.is_empty())
        .map(str::to_string)
        .collect();
    if labels != initial_labels {
        args["labels"] = json!(labels);
    }
    if reserved != initial_reserved {
        args["reserved"] = json!(reserved);
    }
    args
}

/// The form state for spawning a subagent on a task.
pub(crate) struct SpawnTaskForm {
    pub skills: Entity<Editor>,
    /// The task id to spawn.
    pub task_id: String,
}

impl SpawnTaskForm {
    pub(crate) fn for_task(
        task_id: &str,
        window: &mut Window,
        cx: &mut Context<KanbanPanel>,
    ) -> Self {
        Self {
            skills: cx.new(|cx| {
                let mut editor = Editor::single_line(window, cx);
                editor.set_placeholder_text(
                    "Skills, comma-separated (e.g. tdd, bug-hunt)",
                    window,
                    cx,
                );
                editor
            }),
            task_id: task_id.to_string(),
        }
    }

    /// Collect the form values into a `kanban_task_spawn` args JSON.
    pub(crate) fn collect_args(&self, cx: &gpui::App) -> serde_json::Value {
        task_spawn_args(&self.task_id, &self.skills.read(cx).text(cx))
    }
}

/// Build the `kanban_task_spawn` arguments: the task and the skills named
/// in the child's prompt. The server refuses any other field.
fn task_spawn_args(task_id: &str, skills_text: &str) -> serde_json::Value {
    let mut args = json!({ "task_id": task_id });
    let skills: Vec<&str> = skills_text
        .split(',')
        .map(str::trim)
        .filter(|skill| !skill.is_empty())
        .collect();
    if !skills.is_empty() {
        args["delegated_skills"] = json!(skills);
    }
    args
}

// ── Shared form and confirm-dialog UI ────────────────────────────────────
// Every inline form and confirm dialog renders the same bordered scaffold
// and the same muted Cancel button; only the header, the submit label, and
// the submit callback vary. These helpers are the single copy — the
// renderers below compose them.

/// The shared inline-form scaffold: the bordered panel plus its header row
/// (small label + the header editor filling the row). Form-specific fields
/// chain as children; the action row goes last.
fn form_panel(
    cx: &mut Context<KanbanPanel>,
    header_label: &str,
    header_editor: Entity<Editor>,
) -> Div {
    let border_color = cx.theme().colors().border;
    let bg = cx.theme().colors().editor_background;
    v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border_color)
        .bg(bg)
        .child(
            h_flex()
                .gap_2()
                .items_center()
                .child(Label::new(header_label).size(LabelSize::Small))
                .child(div().flex_1().child(header_editor)),
        )
}

/// The shared confirm-dialog scaffold: the bordered panel plus its warning
/// label. The confirm row chains as the last child.
pub(crate) fn confirm_panel(cx: &mut Context<KanbanPanel>, warning: &str) -> Div {
    let border_color = cx.theme().colors().border;
    let bg = cx.theme().colors().editor_background;
    v_flex()
        .gap_2()
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(border_color)
        .bg(bg)
        .child(
            Label::new(warning)
                .size(LabelSize::Small)
                .color(Color::Warning),
        )
}

/// The muted Cancel button every form and dialog shares: clears
/// `active_action` and re-renders. Id: `kanban-<action>-cancel`.
fn cancel_button(cx: &mut Context<KanbanPanel>, action: &str) -> impl IntoElement {
    div()
        .id(format!("kanban-{action}-cancel"))
        .cursor_pointer()
        .px_2()
        .py_1()
        .on_click(cx.listener(|this, _, _, cx| {
            this.active_action = None;
            cx.notify();
        }))
        .child(
            Label::new("Cancel")
                .size(LabelSize::Small)
                .color(Color::Muted),
        )
}

/// The submit/cancel row for editor forms: an accent submit button
/// (`kanban-<action>-submit`) plus the shared cancel.
fn action_row(
    cx: &mut Context<KanbanPanel>,
    action: &str,
    submit_label: &str,
    on_submit: fn(&mut KanbanPanel, &mut Context<KanbanPanel>),
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .child(
            div()
                .id(format!("kanban-{action}-submit"))
                .cursor_pointer()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(Color::Accent.color(cx))
                .on_click(cx.listener(move |this, _, _, cx| on_submit(this, cx)))
                .child(
                    Label::new(submit_label)
                        .size(LabelSize::Small)
                        .color(Color::Default),
                ),
        )
        .child(cancel_button(cx, action))
}

/// The confirm/cancel row for delete dialogs: a warning-styled confirm
/// button (`kanban-<action>-confirm`) plus the shared cancel. The confirm
/// callback is a closure so it can capture the target id.
pub(crate) fn confirm_row(
    cx: &mut Context<KanbanPanel>,
    action: &str,
    confirm_label: &str,
    on_confirm: impl Fn(&mut KanbanPanel, &mut Context<KanbanPanel>) + 'static,
) -> impl IntoElement {
    h_flex()
        .gap_2()
        .child(
            div()
                .id(format!("kanban-{action}-confirm"))
                .cursor_pointer()
                .px_3()
                .py_1()
                .rounded_md()
                .bg(cx.theme().colors().border)
                .on_click(cx.listener(move |this, _, _, cx| on_confirm(this, cx)))
                .child(
                    Label::new(confirm_label)
                        .size(LabelSize::Small)
                        .color(Color::Warning),
                ),
        )
        .child(cancel_button(cx, action))
}

/// Render the create-task form.
pub(crate) fn render_create_task_form(
    form: &CreateTaskForm,
    cx: &mut Context<KanbanPanel>,
) -> impl IntoElement {
    form_panel(cx, "New Task", form.title.clone())
        .child(div().child(form.description.clone()))
        .child(div().child(form.criteria.clone()))
        .child(action_row(
            cx,
            "create-task",
            "Create Task",
            KanbanPanel::submit_create_task,
        ))
}

/// Render the edit-task form.
pub(crate) fn render_edit_task_form(
    form: &EditTaskForm,
    cx: &mut Context<KanbanPanel>,
) -> impl IntoElement {
    form_panel(cx, "Edit Task", form.title.clone())
        .child(div().child(form.description.clone()))
        .child(
            h_flex()
                .gap_2()
                .child(div().w_48().child(form.priority.clone()))
                .child(div().flex_1().child(form.labels.clone())),
        )
        .child(
            // P4: the operator-reserved toggle — a structural boundary (the
            // server's claim tools refuse reserved tasks; compact listings
            // skip them), set from the panel because reserved work is the
            // operator's own.
            div()
                .id("kanban-edit-task-reserved-toggle")
                .cursor_pointer()
                .px_2()
                .py_1()
                .rounded_md()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_edit_task_reserved(cx);
                }))
                .child(
                    Label::new(if form.reserved {
                        "Reserved (operator-only): ON — claim tools and compact listings skip it"
                    } else {
                        "Reserved (operator-only): OFF"
                    })
                    .size(LabelSize::Small)
                    .color(if form.reserved {
                        Color::Warning
                    } else {
                        Color::Muted
                    }),
                ),
        )
        .child(action_row(
            cx,
            "edit-task",
            "Save",
            KanbanPanel::submit_edit_task,
        ))
}

/// Render the spawn-task form.
pub(crate) fn render_spawn_task_form(
    form: &SpawnTaskForm,
    cx: &mut Context<KanbanPanel>,
) -> impl IntoElement {
    form_panel(cx, "Spawn Subagent", form.skills.clone()).child(action_row(
        cx,
        "spawn-task",
        "Spawn",
        KanbanPanel::submit_spawn_task,
    ))
}

/// Render the create-board form.
pub(crate) fn render_create_board_form(
    name_editor: &Entity<Editor>,
    cx: &mut Context<KanbanPanel>,
) -> impl IntoElement {
    form_panel(cx, "New Board", name_editor.clone()).child(action_row(
        cx,
        "create-board",
        "Create Board",
        KanbanPanel::submit_create_board,
    ))
}

/// The inline rename form for the selected board. Same shape as the create
/// form — a single-line name editor with submit/cancel — differing only in
/// framing labels (reference model R6: rename is first-class).
pub(crate) fn render_rename_board_form(
    name_editor: &Entity<Editor>,
    cx: &mut Context<KanbanPanel>,
) -> impl IntoElement {
    form_panel(cx, "Rename Board", name_editor.clone()).child(action_row(
        cx,
        "rename-board",
        "Rename",
        KanbanPanel::submit_rename_board,
    ))
}

impl KanbanPanel {
    // ── Task action handlers ───────────────────────────────────────────────

    /// Start the create-task flow: show the inline form.
    pub(crate) fn start_create_task(&mut self, cx: &mut Context<Self>) {
        // The form is created lazily in `render` where a Window is available.
        self.create_task_form = None;
        self.active_action = Some(TaskActionKind::CreateTask);
        cx.notify();
    }

    /// Submit the create-task form. Calls `kanban_task_create` and refreshes.
    pub(crate) fn submit_create_task(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.create_task_form else {
            return;
        };
        let Some(board_id) = self.selected_board_id.clone() else {
            return;
        };
        let args = form.collect_args(&board_id, cx);
        self.active_action = None;
        self.create_task_form = None;
        self.dispatch_mutation(
            TASK_CREATE_TOOL,
            args,
            "create task",
            RefreshTarget::Tasks,
            cx,
        );
    }

    /// Start the edit-task flow for a specific task.
    pub(crate) fn start_edit_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        // The form is created lazily in `render` where a Window is available.
        self.edit_task_form = None;
        self.active_action = Some(TaskActionKind::EditTask(task_id));
        cx.notify();
    }

    /// Submit the edit-task form. Calls `kanban_task_update` and refreshes.
    pub(crate) fn submit_edit_task(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.edit_task_form else {
            return;
        };
        let args = form.collect_args(cx);
        self.active_action = None;
        self.edit_task_form = None;
        self.dispatch_mutation(
            TASK_UPDATE_TOOL,
            args,
            "update task",
            RefreshTarget::Tasks,
            cx,
        );
    }

    /// Toggle the edit form's operator-reserved marker (P4) — the form
    /// state flips; `submit_edit_task` sends it only when it moved.
    pub(crate) fn toggle_edit_task_reserved(&mut self, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.edit_task_form {
            form.reserved = !form.reserved;
        }
        cx.notify();
    }

    /// Start the spawn-task flow for a specific task.
    pub(crate) fn start_spawn_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.spawn_task_form = None;
        self.active_action = Some(TaskActionKind::SpawnTask(task_id));
        cx.notify();
    }

    /// Submit the spawn-task form. Calls `kanban_task_spawn`.
    pub(crate) fn submit_spawn_task(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.spawn_task_form else {
            return;
        };
        let args = form.collect_args(cx);
        self.active_action = None;
        self.spawn_task_form = None;
        // A spawn starts a subagent, which burns gas. `dispatch_mutation` only
        // retries requests that provably never left, so a spawn cannot be
        // double-started by the retry path.
        self.dispatch_mutation(
            TASK_SPAWN_TOOL,
            args,
            "spawn subagent",
            RefreshTarget::Tasks,
            cx,
        );
    }

    /// Toggle task assignment. If assigned, unassign; if unassigned, assign.
    pub(crate) fn toggle_task_assignment(
        &mut self,
        task_id: String,
        is_assigned: bool,
        cx: &mut Context<Self>,
    ) {
        let tool = if is_assigned {
            TASK_UNASSIGN_TOOL
        } else {
            TASK_ASSIGN_TOOL
        };
        let args = json!({ "task_id": task_id });
        self.dispatch_mutation(tool, args, "toggle assignment", RefreshTarget::Tasks, cx);
    }

    /// Show the delete-task confirmation dialog.
    pub(crate) fn confirm_delete_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.active_action = Some(TaskActionKind::ConfirmDeleteTask(task_id));
        cx.notify();
    }

    /// Execute the task deletion.
    pub(crate) fn execute_delete_task(&mut self, task_id: String, cx: &mut Context<Self>) {
        self.active_action = None;
        let args = json!({ "task_id": task_id });
        self.dispatch_mutation(
            TASK_DELETE_TOOL,
            args,
            "delete task",
            RefreshTarget::Tasks,
            cx,
        );
    }

    // ── Board action handlers ──────────────────────────────────────────────

    /// Start the create-board flow.
    pub(crate) fn start_create_board(&mut self, cx: &mut Context<Self>) {
        // The form is created lazily in `render` where a Window is available.
        self.create_board_editor = None;
        self.active_action = Some(TaskActionKind::CreateBoard);
        cx.notify();
    }

    /// Submit the create-board form. Sends the trimmed name, captures the
    /// minted board id from the response, and the following board-list
    /// refresh opens the created board (reference model R7: creating a
    /// board lands you in it). The service also trims — the single
    /// enforcement point — so the gesture stays clean regardless of
    /// caller.
    pub(crate) fn submit_create_board(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.create_board_editor else {
            return;
        };
        let name = editor.read(cx).text(cx).trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(message) = board_name_cap_error(&name) {
            // Refuse client-side so the typed text survives in the open
            // form; the service boundary enforces the same cap for every
            // caller (MCP agents, import).
            self.error = Some(message);
            cx.notify();
            return;
        }
        self.active_action = None;
        self.create_board_editor = None;
        let args = json!({ "name": name });
        self.dispatch_mutation_with(
            BOARD_CREATE_TOOL,
            args,
            "create board",
            RefreshTarget::Boards,
            None,
            None,
            true,
            cx,
        );
    }

    /// Start the rename flow for the selected board.
    pub(crate) fn start_rename_board(&mut self, cx: &mut Context<Self>) {
        // The form is created lazily in `render` where a Window is available.
        self.rename_board_editor = None;
        self.active_action = Some(TaskActionKind::RenameBoard);
        cx.notify();
    }

    /// Submit the rename form. The identity surfaces pick up the new name
    /// from the board-list refresh's reconcile step (no re-selection needed);
    /// the Steer conversation is dropped so its next rebuild binds the new
    /// name — the same invalidation `select_board` performs on a board
    /// switch (reference model R2/R6).
    pub(crate) fn submit_rename_board(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(board_id)) =
            (&self.rename_board_editor, self.selected_board_id.clone())
        else {
            return;
        };
        let name = editor.read(cx).text(cx).trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(message) = board_name_cap_error(&name) {
            // Same client-side refusal as create: keep the typed text in
            // the open form; the service boundary enforces the cap for
            // every caller.
            self.error = Some(message);
            cx.notify();
            return;
        }
        self.active_action = None;
        self.rename_board_editor = None;
        let args = json!({ "board_id": board_id, "name": name });
        self.dispatch_mutation(
            BOARD_UPDATE_TOOL,
            args,
            "rename board",
            RefreshTarget::Boards,
            cx,
        );
        self.steer.invalidate();
    }

    /// Show the delete-board confirmation dialog.
    pub(crate) fn confirm_delete_board(&mut self, cx: &mut Context<Self>) {
        self.active_action = Some(TaskActionKind::ConfirmDeleteBoard);
        cx.notify();
    }

    /// Execute the board deletion.
    pub(crate) fn execute_delete_board(&mut self, cx: &mut Context<Self>) {
        let Some(board_id) = self.selected_board_id.clone() else {
            return;
        };
        self.active_action = None;
        let args = json!({ "board_id": board_id });
        // A deleted board invalidates the selection, so clear it before the
        // refresh when it is still selected. The fixup runs on success and on
        // an unknown outcome — in the latter case the board may be gone, and
        // re-reading the board list against a cleared selection is the safe
        // reconciliation. If the operator switched boards while the delete was
        // in flight, the newer selection is left alone.
        self.dispatch_mutation_with(
            BOARD_DELETE_TOOL,
            args,
            "delete board",
            RefreshTarget::Boards,
            Some(Self::clear_deleted_board_selection),
            Some(board_id),
            false,
            cx,
        );
    }

    /// Clear the selection only when the deleted board is still selected.
    /// A delete that completes after the operator switched boards must not
    /// clear the newer selection.
    fn clear_deleted_board_selection(panel: &mut Self, deleted_board_id: &str) {
        if panel.selected_board_id.as_deref() == Some(deleted_board_id) {
            panel.clear_board_selection();
        }
    }

    /// Drop the selected board and everything derived from it.
    pub(crate) fn clear_board_selection(&mut self) {
        self.selected_board_id = None;
        self.selection_generation.bump();
        self.board_name = None;
        self.reset_board_scoped_state();
    }

    /// Export the selected board as mermaid kanban markdown and copy it to
    /// the system clipboard. The markdown round-trips through `import_board`.
    /// Only the board owner can export (the server enforces P12); a
    /// permission error surfaces in the error strip.
    pub(crate) fn export_board(&mut self, cx: &mut Context<Self>) {
        let Some(board_id) = self.selected_board_id.clone() else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.into());
            cx.notify();
            return;
        };
        self.fetching = true;
        self.error = None;
        cx.notify();
        let args = json!({ "board_id": board_id });
        let task = invoker.invoke_tool(KANBAN_SERVER, BOARD_EXPORT_TOOL, args);
        cx.spawn(async move |this, cx| match task.await {
            Ok(output) => {
                if let Some(err) = parse_tool_error(&output) {
                    this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error =
                            Some(format!("Failed to export board: {}", err.message).into());
                        cx.notify();
                    })
                    .log_err();
                    return;
                }
                let markdown = parse_tool_response(&output).and_then(|content| {
                    serde_json::from_value::<serde_json::Value>(content)
                        .ok()
                        .and_then(|v| v.get("markdown")?.as_str().map(|s| s.to_string()))
                });
                this.update(cx, |this, cx| {
                    this.fetching = false;
                    match markdown {
                        Some(md) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(md));
                            this.error = None;
                        }
                        None => {
                            this.error =
                                Some(format!("Failed to parse export response: {output}").into());
                        }
                    }
                    cx.notify();
                })
                .log_err();
            }
            Err(error) => {
                this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(if error.is_retryable() {
                        format!("Reconnecting to the kanban server… ({error})").into()
                    } else {
                        error.message().into()
                    });
                    cx.notify();
                })
                .log_err();
            }
        })
        .detach();
    }

    /// Import a board from mermaid kanban markdown read from the system
    /// clipboard. Creates a new board with columns and tasks matching the
    /// parsed markdown, then refreshes the board list. Replay-safe via the
    /// server's idempotency key (generated per gesture).
    pub(crate) fn import_board(&mut self, cx: &mut Context<Self>) {
        let Some(clipboard) = cx.read_from_clipboard() else {
            self.error = Some("Clipboard is empty — copy mermaid kanban markdown first".into());
            cx.notify();
            return;
        };
        let Some(markdown) = clipboard.text() else {
            self.error = Some("Clipboard has no text — copy mermaid kanban markdown first".into());
            cx.notify();
            return;
        };
        if markdown.trim().is_empty() {
            self.error = Some("Clipboard is empty — copy mermaid kanban markdown first".into());
            cx.notify();
            return;
        }
        let args = json!({
            "markdown": markdown,
            // The server falls back to the parsed board name or "Imported Board",
            // so we do not set board_name here — preserve the exported name.
        });
        self.dispatch_mutation_with(
            BOARD_IMPORT_TOOL,
            args,
            "import board",
            RefreshTarget::Boards,
            None,
            None,
            // Reference model R7: importing a board lands you in it — capture
            // the minted board id from the response and open it once the
            // refreshed list lands.
            true,
            cx,
        );
    }

    /// Two-server Phase 1 NIP-100 publish:
    /// 1. `nostr-client::nostr_account` (checks configured identity & availability)
    /// 2. `kata-kanban::kanban_board_export_nip100` (leak gate + opt-in)
    /// 3. `nostr-client::nostr_publish_kanban` for the `30301` board (native approval)
    ///    and each `30302` card, reporting partial/full receipts cleanly.
    pub(crate) fn publish_board_to_nostr(&mut self, cx: &mut Context<Self>) {
        let Some(board_id) = self.selected_board_id.clone() else {
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.into());
            cx.notify();
            return;
        };
        self.fetching = true;
        self.error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let account_out = match invoker
                .invoke_tool(NOSTR_CLIENT_SERVER, NOSTR_ACCOUNT_TOOL, json!({}))
                .await
            {
                Ok(out) => out,
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(
                            format!(
                                "Nostr client unavailable ({err}); enable nostr-client in Settings > Kask > Nostr"
                            )
                            .into(),
                        );
                        cx.notify();
                    });
                    return;
                }
            };
            if let Some(err) = parse_tool_error(&account_out) {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error =
                        Some(format!("Nostr account check failed: {}", err.message).into());
                    cx.notify();
                });
                return;
            }
            let pubkey_hex = parse_tool_response(&account_out).and_then(|v| {
                v.get("identity")?
                    .get("public_key_hex")?
                    .as_str()
                    .map(str::to_string)
            });
            let Some(creator_pubkey_hex) = pubkey_hex else {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(
                        "No Nostr identity configured — set your key in Settings > Kask > Nostr first"
                            .into(),
                    );
                    cx.notify();
                });
                return;
            };

            let export_out = match invoker
                .invoke_tool(
                    KANBAN_SERVER,
                    BOARD_EXPORT_NIP100_TOOL,
                    json!({
                        "board_id": board_id,
                        "creator_pubkey_hex": creator_pubkey_hex,
                        "publish_opt_in": true,
                    }),
                )
                .await
            {
                Ok(out) => out,
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("NIP-100 export failed: {err}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            if let Some(err) = parse_tool_error(&export_out) {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(format!("NIP-100 export refused: {}", err.message).into());
                    cx.notify();
                });
                return;
            }
            let Some(export_val) = parse_tool_response(&export_out) else {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some("Failed to parse NIP-100 export response".into());
                    cx.notify();
                });
                return;
            };

            let Some(board_ev) = export_val.get("board_event").cloned() else {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some("NIP-100 export omitted board_event".into());
                    cx.notify();
                });
                return;
            };
            let card_events = export_val
                .get("card_events")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            let board_pub = invoker
                .invoke_tool(
                    NOSTR_CLIENT_SERVER,
                    NOSTR_PUBLISH_KANBAN_TOOL,
                    json!({
                        "kind": board_ev["kind"],
                        "tags": board_ev["tags"],
                        "content": board_ev["content"].as_str().unwrap_or(""),
                    }),
                )
                .await;
            match board_pub {
                Ok(out) if parse_tool_error(&out).is_none() => {}
                Ok(out) => {
                    let msg = parse_tool_error(&out)
                        .map(|e| e.message)
                        .unwrap_or_else(|| "board publish refused".to_string());
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("Board publish failed: {msg}").into());
                        this.fetch_boards(cx);
                        cx.notify();
                    });
                    return;
                }
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("Board publish failed: {err}").into());
                        cx.notify();
                    });
                    return;
                }
            }

            let total_cards = card_events.len();
            let mut failed_cards = 0usize;
            for card in card_events {
                let res = invoker
                    .invoke_tool(
                        NOSTR_CLIENT_SERVER,
                        NOSTR_PUBLISH_KANBAN_TOOL,
                        json!({
                            "kind": card["kind"],
                            "tags": card["tags"],
                            "content": card["content"].as_str().unwrap_or(""),
                        }),
                    )
                    .await;
                let ok = matches!(res, Ok(ref out) if parse_tool_error(out).is_none());
                if !ok {
                    failed_cards += 1;
                }
            }

            let _ = this.update(cx, |this, cx| {
                this.fetching = false;
                if failed_cards > 0 {
                    this.error = Some(
                        format!(
                            "Published board to Nostr, but {failed_cards}/{total_cards} cards failed — retry Publish Board to Nostr"
                        )
                        .into(),
                    );
                } else {
                    this.error = None;
                }
                this.fetch_boards(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Two-server Phase 1 NIP-100 import from clipboard (`naddr1…` or `30301:<hex>:<d>`):
    /// fetches verified `30301`/`30302` events via `nostr-client`, imports them offline
    /// via `kata-kanban::kanban_board_import_nip100` as a `ReadOnlyMirror`, and opens
    /// the imported board immediately (R7).
    pub(crate) fn import_nostr_board(&mut self, cx: &mut Context<Self>) {
        let Some(raw) = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        else {
            self.error = Some(
                "Clipboard is empty — copy a NIP-100 board naddr1… or 30301:<pubkey>:<d> coordinate first"
                    .into(),
            );
            cx.notify();
            return;
        };
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.into());
            cx.notify();
            return;
        };
        self.fetching = true;
        self.error = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            let (author_hex, d_tag) = if let Some(rest) = raw.strip_prefix("30301:") {
                let mut parts = rest.splitn(2, ':');
                match (parts.next(), parts.next()) {
                    (Some(pk), Some(d)) if pk.len() == 64 && !d.is_empty() => {
                        (pk.to_string(), d.to_string())
                    }
                    _ => {
                        let _ = this.update(cx, |this, cx| {
                            this.fetching = false;
                            this.error = Some(
                                "Invalid coordinate; expected naddr1… or 30301:<64-hex-pubkey>:<d-tag>"
                                    .into(),
                            );
                            cx.notify();
                        });
                        return;
                    }
                }
            } else {
                let decoded_out = match invoker
                    .invoke_tool(
                        NOSTR_CLIENT_SERVER,
                        NOSTR_DECODE_TOOL,
                        json!({ "identifier": raw }),
                    )
                    .await
                {
                    Ok(out) => out,
                    Err(err) => {
                        let _ = this.update(cx, |this, cx| {
                            this.fetching = false;
                            this.error = Some(format!("Nostr decode failed: {err}").into());
                            cx.notify();
                        });
                        return;
                    }
                };
                if let Some(err) = parse_tool_error(&decoded_out) {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("Invalid Nostr address: {}", err.message).into());
                        cx.notify();
                    });
                    return;
                }
                let parsed = parse_tool_response(&decoded_out);
                let kind = parsed.as_ref().and_then(|v| v.get("kind")?.as_u64());
                let author = parsed
                    .as_ref()
                    .and_then(|v| v.get("author")?.as_str())
                    .map(str::to_string);
                let ident = parsed
                    .as_ref()
                    .and_then(|v| v.get("identifier")?.as_str())
                    .map(str::to_string);
                match (kind, author, ident) {
                    (Some(30_301), Some(pk), Some(d)) if !d.is_empty() => (pk, d),
                    _ => {
                        let _ = this.update(cx, |this, cx| {
                            this.fetching = false;
                            this.error = Some(
                                "Clipboard address is not a NIP-100 kind:30301 board naddr".into(),
                            );
                            cx.notify();
                        });
                        return;
                    }
                }
            };

            let fetch_out = match invoker
                .invoke_tool(
                    NOSTR_CLIENT_SERVER,
                    NOSTR_FETCH_EVENTS_TOOL,
                    json!({
                        "authors": [author_hex],
                        "kinds": [30301, 30302],
                        "limit": 100,
                        "use_outbox": true,
                    }),
                )
                .await
            {
                Ok(out) => out,
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("Failed to fetch Nostr board: {err}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            if let Some(err) = parse_tool_error(&fetch_out) {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(format!("Nostr fetch failed: {}", err.message).into());
                    cx.notify();
                });
                return;
            }
            let events = parse_tool_response(&fetch_out)
                .and_then(|v| v.get("events")?.as_array().cloned())
                .unwrap_or_default();
            let target_a = format!("30301:{author_hex}:{d_tag}");
            let board_ev = events.iter().find(|e| {
                e.get("kind").and_then(|k| k.as_u64()) == Some(30_301)
                    && e.get("tags").and_then(|t| t.as_array()).is_some_and(|tags| {
                        tags.iter().any(|t| {
                            t.as_array().is_some_and(|a| {
                                a.len() >= 2
                                    && a[0].as_str() == Some("d")
                                    && a[1].as_str() == Some(d_tag.as_str())
                            })
                        })
                    })
            });
            let Some(board_ev) = board_ev else {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(
                        format!("No NIP-100 board event found on relays for `{target_a}`").into(),
                    );
                    cx.notify();
                });
                return;
            };
            let card_jsons: Vec<String> = events
                .iter()
                .filter(|e| {
                    e.get("kind").and_then(|k| k.as_u64()) == Some(30_302)
                        && e.get("tags").and_then(|t| t.as_array()).is_some_and(|tags| {
                            tags.iter().any(|t| {
                                t.as_array().is_some_and(|a| {
                                    a.len() >= 2
                                        && a[0].as_str() == Some("a")
                                        && a[1].as_str() == Some(target_a.as_str())
                                })
                            })
                        })
                })
                .filter_map(|e| serde_json::to_string(e).ok())
                .collect();
            let board_json = match serde_json::to_string(board_ev) {
                Ok(s) => s,
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error =
                            Some(format!("Failed to serialize board event: {err}").into());
                        cx.notify();
                    });
                    return;
                }
            };

            let import_out = match invoker
                .invoke_tool(
                    KANBAN_SERVER,
                    BOARD_IMPORT_NIP100_TOOL,
                    json!({
                        "board_event_json": board_json,
                        "card_events_json": card_jsons,
                    }),
                )
                .await
            {
                Ok(out) => out,
                Err(err) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fetching = false;
                        this.error = Some(format!("NIP-100 import failed: {err}").into());
                        cx.notify();
                    });
                    return;
                }
            };
            if let Some(err) = parse_tool_error(&import_out) {
                let _ = this.update(cx, |this, cx| {
                    this.fetching = false;
                    this.error = Some(format!("NIP-100 import refused: {}", err.message).into());
                    cx.notify();
                });
                return;
            }
            let imported_id = parse_tool_response(&import_out)
                .and_then(|v| v.get("board_id")?.as_str().map(str::to_string));

            let _ = this.update(cx, |this, cx| {
                this.fetching = false;
                this.error = None;
                if let Some(id) = imported_id {
                    this.pending_select_board = Some(id);
                }
                this.fetch_boards(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod spawn_form_contract_tests {
    use super::task_spawn_args;

    /// expect: "Spawning from the panel sends only what the server accepts."
    /// The server's spawn request refuses unknown fields, so a stray key
    /// here would fail every spawn from the panel.
    /// post: the arguments deserialize as the server's `TaskSpawnRequest`
    #[test]
    fn spawn_args_match_the_servers_request() {
        let bare = task_spawn_args("task-1", "  ");
        assert_eq!(bare, serde_json::json!({ "task_id": "task-1" }));

        let with_skills = task_spawn_args("task-1", " tdd, ,bug-hunt ");
        assert_eq!(
            with_skills["delegated_skills"],
            serde_json::json!(["tdd", "bug-hunt"])
        );
        for args in [bare, with_skills] {
            serde_json::from_value::<hkask_kata_kanban::wire::TaskSpawnRequest>(args)
                .expect("the server accepts the panel's spawn arguments");
        }
    }
}

#[cfg(test)]
mod edit_form_contract_tests {
    use super::task_edit_args;

    /// expect: "Editing a title does not rewrite a description the operator left unchanged."
    /// [P3] Motivating: Generative Space — existing task detail survives unrelated edits.
    /// post: an untouched description is omitted; deliberately clearing it sends an empty string
    #[test]
    fn unchanged_description_is_not_sent_but_explicit_clear_is() {
        let kept = task_edit_args(
            "task-1",
            "New title",
            "keep",
            Some("keep"),
            "",
            None,
            "",
            &[],
            false,
            false,
        );
        assert!(kept.get("description").is_none());
        assert_eq!(kept["title"], "New title");
        let cleared = task_edit_args(
            "task-1",
            "New title",
            "",
            Some("keep"),
            "",
            None,
            "",
            &[],
            false,
            false,
        );
        assert_eq!(cleared["description"], "");
    }

    /// expect: "The reserved toggle sends a patch only when it moved."
    /// [P1] Motivating: User Sovereignty — the operator's marker is
    /// explicit, and an untouched toggle never rewrites the server state.
    /// post: reserved is in the patch iff it differs from the initial value
    #[test]
    fn reserved_toggle_is_sent_only_when_moved() {
        let untouched = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "",
            None,
            "",
            &[],
            false,
            false,
        );
        assert!(untouched.get("reserved").is_none());
        let turned_on = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "",
            None,
            "",
            &[],
            true,
            false,
        );
        assert_eq!(turned_on["reserved"], true);
        let turned_off = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "",
            None,
            "",
            &[],
            false,
            true,
        );
        assert_eq!(turned_off["reserved"], false);
        let stayed_on =
            task_edit_args("task-1", "T", "d", Some("d"), "", None, "", &[], true, true);
        assert!(stayed_on.get("reserved").is_none());
    }

    /// Empty text is a patch only when it replaces a value that was present
    /// when the form opened. Unchanged fields stay omitted from the patch.
    #[test]
    fn empty_priority_and_labels_are_explicit_clears_not_unchanged_omissions() {
        let initial_labels = vec!["ops".to_string(), "research".to_string()];
        let cleared = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "",
            Some("high"),
            "",
            &initial_labels,
            false,
            false,
        );
        assert_eq!(cleared["priority"], "");
        assert_eq!(cleared["labels"], serde_json::json!([]));

        let whitespace_cleared = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "  ",
            Some("high"),
            "",
            &initial_labels,
            false,
            false,
        );
        assert_eq!(whitespace_cleared["priority"], "");

        let unchanged = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "high",
            Some("high"),
            "ops, research",
            &initial_labels,
            false,
            false,
        );
        assert!(unchanged.get("priority").is_none());
        assert!(unchanged.get("labels").is_none());

        let initially_empty = task_edit_args(
            "task-1",
            "T",
            "d",
            Some("d"),
            "",
            None,
            "",
            &[],
            false,
            false,
        );
        assert!(initially_empty.get("priority").is_none());
        assert!(initially_empty.get("labels").is_none());
    }
}
