//! Panel-driven Git-Nostr operation forms and operation center.
//!
//! Every action goes through the managed `git-nostr` MCP server, so the panel
//! sees the same durable queued/running/succeeded/failed/cancelled/reconciling
//! state as any other caller. No Nostr key or Git signing credential is held
//! here.

use std::time::Duration;

use editor::Editor;
use gpui::{
    App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
    WeakEntity, Window,
};
use hkask_tool_invoker::shared_tool_invoker;
use hkask_types::tool_response::{parse_tool_error, parse_tool_response};
use serde::Deserialize;
use serde_json::{Value, json};
use ui::{Button, Color, Label, LabelSize, prelude::*};
use workspace::{ModalView, Workspace};

const SERVER: &str = "git-nostr";
const POLL_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NostrOperationKind {
    Clone,
    Login,
    Init,
    Create,
    Announce,
    Fork,
    SetPushUrl,
    PrOpen,
    PrUpdate,
    PrCheckout,
    SendPatch,
    Am,
    Backup,
    Restore,
}

impl NostrOperationKind {
    fn title(self) -> &'static str {
        match self {
            Self::Clone => "Git Nostr: Clone Repository",
            Self::Login => "Git Nostr: Hosting Login",
            Self::Init => "Git Nostr: Init Repository",
            Self::Create => "Git Nostr: Create Repository",
            Self::Announce => "Git Nostr: Announce Repository",
            Self::Fork => "Git Nostr: Fork Repository",
            Self::SetPushUrl => "Git Nostr: Set Push URL",
            Self::PrOpen => "Git Nostr: Open Pull Request",
            Self::PrUpdate => "Git Nostr: Update Pull Request",
            Self::PrCheckout => "Git Nostr: Checkout Pull Request",
            Self::SendPatch => "Git Nostr: Send Patch Series",
            Self::Am => "Git Nostr: Apply Patch Series",
            Self::Backup => "Git Nostr: Backup Repository",
            Self::Restore => "Git Nostr: Restore Repository",
        }
    }

    fn tool(self) -> &'static str {
        match self {
            Self::Clone => "git_nostr_clone",
            Self::Login => "git_nostr_login",
            Self::Init => "git_nostr_init",
            Self::Create => "git_nostr_create",
            Self::Announce => "git_nostr_announce",
            Self::Fork => "git_nostr_fork",
            Self::SetPushUrl => "git_nostr_set_push_url",
            Self::PrOpen => "git_nostr_pr_open",
            Self::PrUpdate => "git_nostr_pr_update",
            Self::PrCheckout => "git_nostr_pr_checkout",
            Self::SendPatch => "git_nostr_send_patch",
            Self::Am => "git_nostr_am",
            Self::Backup => "git_nostr_backup",
            Self::Restore => "git_nostr_restore",
        }
    }

    /// (JSON field, label, placeholder). Empty values are omitted.
    fn fields(self) -> Vec<(&'static str, &'static str, &'static str)> {
        match self {
            Self::Clone => vec![
                ("repository", "Repository", "nostr://npub…/repo"),
                ("directory", "Absolute directory", "/home/me/src/repo"),
            ],
            Self::Login => vec![
                ("provider", "Provider", "github, gitlab, or custom"),
                ("token", "Access token", "stored in Git credential helper"),
                ("username", "Username (custom only)", "git"),
            ],
            Self::Init => vec![
                ("repo_id", "Repository ID", "zed-kask"),
                ("name", "Name", "optional"),
                ("description", "Description", "optional"),
            ],
            Self::Create => vec![
                ("repo_id", "Repository ID", "zed-kask"),
                ("directory", "Absolute directory", "/home/me/src/zed-kask"),
                ("provider", "Provider", "github, gitlab, or custom"),
                ("name", "Name", "optional"),
                ("description", "Description", "optional"),
            ],
            Self::Announce => vec![
                ("name", "Name", "optional"),
                ("description", "Description", "optional"),
            ],
            Self::Fork => vec![
                ("repo_id", "Repository ID", "defaults to upstream id"),
                ("provider", "Provider", "github, gitlab, or custom"),
            ],
            Self::SetPushUrl => vec![("push_url", "Push URL", "ssh://git@host/owner/repo.git")],
            Self::PrOpen => vec![
                ("destination", "Destination", "upstream or nostr:// URL"),
                ("subject", "Subject", "defaults to the commit subject"),
                ("body", "Body", "optional Markdown"),
            ],
            Self::PrUpdate => vec![("force", "Force", "true or false (default false)")],
            Self::PrCheckout => vec![
                ("nevent", "Pull request", "nevent, note, or event id"),
                ("branch", "Branch", "optional"),
            ],
            Self::SendPatch => vec![
                ("range", "Revision range", "main..HEAD or -3"),
                ("target", "Target", "upstream or nostr:// URL"),
            ],
            Self::Am => vec![("nevent", "Patch series", "nevent, note, or event id")],
            Self::Backup => vec![("backup_dir", "Backup directory", "optional absolute path")],
            Self::Restore => vec![
                ("backup_dir", "Backup directory", "/path/to/backup"),
                ("target_dir", "Restore target", "/path/to/fresh/directory"),
            ],
        }
    }

    fn args(self, repo_path: &str, values: &[(String, String)]) -> Value {
        let mut map = serde_json::Map::new();
        if !repo_path.is_empty() {
            map.insert("repo_path".to_string(), json!(repo_path));
        }
        for (key, value) in values {
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            if *key == "force" {
                map.insert(key.clone(), json!(value.eq_ignore_ascii_case("true")));
            } else {
                map.insert(key.clone(), json!(value));
            }
        }
        Value::Object(map)
    }
}

pub(crate) fn open_operation_form(
    kind: NostrOperationKind,
    repo_path: String,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    open_operation_form_prefill(kind, repo_path, Vec::new(), workspace, window, cx);
}

pub(crate) fn open_clone_form(
    repository: String,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    open_operation_form_prefill(
        NostrOperationKind::Clone,
        String::new(),
        vec![("repository".to_string(), repository)],
        workspace,
        window,
        cx,
    );
}

fn open_operation_form_prefill(
    kind: NostrOperationKind,
    repo_path: String,
    prefill: Vec<(String, String)>,
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let form_workspace = workspace.clone();
    workspace
        .update(cx, |workspace, cx| {
            workspace.toggle_modal(window, cx, |window, cx| {
                NostrOperationForm::new(
                    kind,
                    repo_path,
                    prefill,
                    form_workspace.clone(),
                    window,
                    cx,
                )
            });
        })
        .ok();
}

pub(crate) fn open_operation_center(
    workspace: WeakEntity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    workspace
        .update(cx, |workspace, cx| {
            workspace.toggle_modal(window, cx, |window, cx| {
                NostrOperationsModal::new(window, cx)
            });
        })
        .ok();
}

pub(crate) struct NostrOperationForm {
    kind: NostrOperationKind,
    repo_path: String,
    workspace: WeakEntity<Workspace>,
    inputs: Vec<(String, Entity<Editor>)>,
    focus_handle: FocusHandle,
    error: Option<String>,
}

impl NostrOperationForm {
    fn new(
        kind: NostrOperationKind,
        repo_path: String,
        prefill: Vec<(String, String)>,
        workspace: WeakEntity<Workspace>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inputs = kind
            .fields()
            .into_iter()
            .map(|(key, _label, placeholder)| {
                let initial = prefill
                    .iter()
                    .find(|(prefill_key, _)| prefill_key == key)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_default();
                let editor = cx.new(|cx| {
                    let mut editor = Editor::single_line(window, cx);
                    editor.set_placeholder_text(placeholder, window, cx);
                    if !initial.is_empty() {
                        editor.set_text(initial, window, cx);
                    }
                    editor
                });
                (key.to_string(), editor)
            })
            .collect::<Vec<_>>();
        let focus_handle = inputs
            .first()
            .map(|(_, editor)| editor.focus_handle(cx))
            .unwrap_or_else(|| cx.focus_handle());
        window.focus(&focus_handle, cx);
        Self {
            kind,
            repo_path,
            workspace,
            inputs,
            focus_handle,
            error: None,
        }
    }

    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        let values = self
            .inputs
            .iter()
            .map(|(key, editor)| (key.clone(), editor.read(cx).text(cx)))
            .collect::<Vec<_>>();
        let args = self.kind.args(&self.repo_path, &values);
        let tool = self.kind.tool();
        let workspace = self.workspace_weak();
        cx.spawn_in(window, async move |this, cx| {
            let result = invoker.invoke_tool(SERVER, tool, args).await;
            this.update_in(cx, |this, window, cx| match result {
                Ok(output) => {
                    if let Some(error) = parse_tool_error(&output) {
                        this.error = Some(error.message);
                        cx.notify();
                        return;
                    }
                    let operation_id = parse_tool_response(&output)
                        .and_then(|content| {
                            content
                                .get("operation_id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .unwrap_or_else(|| "queued".to_string());
                    let _ = operation_id;
                    cx.emit(DismissEvent);
                    open_operation_center(workspace.clone(), window, cx);
                }
                Err(error) => {
                    this.error = Some(error.to_string());
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn workspace_weak(&self) -> WeakEntity<Workspace> {
        self.workspace.clone()
    }

    fn cancel(&mut self, _: &menu::Cancel, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(DismissEvent);
    }
}

impl EventEmitter<DismissEvent> for NostrOperationForm {}
impl ModalView for NostrOperationForm {}

impl Focusable for NostrOperationForm {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NostrOperationForm {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = self
            .inputs
            .iter()
            .map(|(key, editor)| {
                let label = self
                    .kind
                    .fields()
                    .into_iter()
                    .find(|(field, _, _)| field == key)
                    .map(|(_, label, _)| label)
                    .unwrap_or(key.as_str());
                v_flex()
                    .gap_0p5()
                    .child(Label::new(label.to_string()).size(LabelSize::Small))
                    .child(editor.clone())
            })
            .collect::<Vec<_>>();
        v_flex()
            .key_context("NostrOperationForm")
            .on_action(cx.listener(Self::cancel))
            .on_action(cx.listener(|this, _: &menu::Confirm, window, cx| {
                this.confirm(window, cx);
            }))
            .elevation_3(cx)
            .w(rems(38.))
            .p_3()
            .gap_2()
            .child(Label::new(self.kind.title()).size(LabelSize::Large))
            .child(
                Label::new(format!("Repository: {}", self.repo_path))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
            )
            .children(fields)
            .when_some(self.error.clone(), |this, error| {
                this.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_1()
                    .child(Button::new("cancel", "Cancel").on_click(
                        cx.listener(|this, _, window, cx| this.cancel(&menu::Cancel, window, cx)),
                    ))
                    .child(
                        Button::new("confirm", "Run")
                            .style(ui::ButtonStyle::Filled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm(window, cx);
                            })),
                    ),
            )
    }
}

#[derive(Debug, Clone, Deserialize)]
struct OperationView {
    id: String,
    kind: String,
    state: String,
    repo_key: String,
    #[serde(default)]
    repo_path: Option<String>,
    #[serde(default)]
    repository: Option<String>,
    #[serde(default)]
    object_store: Option<String>,
    created_at: String,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    event_ids: Vec<String>,
    #[serde(default)]
    progress: Vec<ProgressView>,
    #[serde(default)]
    stages: Vec<StageView>,
    #[serde(default)]
    relay_outcomes: Vec<Value>,
    #[serde(default)]
    read_back: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
struct ProgressView {
    at: String,
    message: String,
}

#[derive(Debug, Clone, Deserialize)]
struct StageView {
    name: String,
    state: String,
    #[serde(default)]
    detail: Option<String>,
}

pub(crate) struct NostrOperationsModal {
    operations: Vec<OperationView>,
    selected: Option<String>,
    error: Option<String>,
    focus_handle: FocusHandle,
}

impl NostrOperationsModal {
    fn new(_window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut modal = Self {
            operations: Vec::new(),
            selected: None,
            error: None,
            focus_handle: cx.focus_handle(),
        };
        modal.refresh(cx);
        modal
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let result = fetch_operations().await;
                let alive = this
                    .update(cx, |this, cx| {
                        match result {
                            Ok(operations) => {
                                this.operations = operations;
                                this.error = None;
                            }
                            Err(error) => this.error = Some(error),
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
                cx.background_executor().timer(POLL_INTERVAL).await;
            }
        })
        .detach();
    }

    fn retry(&mut self, operation_id: String, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    SERVER,
                    "git_nostr_operation_retry",
                    json!({"operation_id": operation_id}),
                )
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(output) => {
                        if let Some(error) = parse_tool_error(&output) {
                            this.error = Some(error.message);
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn cancel(&mut self, operation_id: String, cx: &mut Context<Self>) {
        let Some(invoker) = shared_tool_invoker() else {
            self.error = Some(hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string());
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = invoker
                .invoke_tool(
                    SERVER,
                    "git_nostr_operation_cancel",
                    json!({"operation_id": operation_id}),
                )
                .await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(output) => {
                        if let Some(error) = parse_tool_error(&output) {
                            this.error = Some(error.message);
                        }
                    }
                    Err(error) => {
                        this.error = Some(error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn selected_operation(&self) -> Option<&OperationView> {
        let selected = self.selected.as_ref()?;
        self.operations
            .iter()
            .find(|operation| &operation.id == selected)
    }
}

impl EventEmitter<DismissEvent> for NostrOperationsModal {}
impl ModalView for NostrOperationsModal {}

impl Focusable for NostrOperationsModal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for NostrOperationsModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows = self
            .operations
            .iter()
            .map(|operation| {
                let selected = self.selected.as_deref() == Some(operation.id.as_str());
                let state_color = match operation.state.as_str() {
                    "succeeded" => Color::Success,
                    "failed" | "cancelled" => Color::Error,
                    "reconciling" => Color::Warning,
                    _ => Color::Muted,
                };
                let id = operation.id.clone();
                let retry_id = operation.id.clone();
                let cancel_id = operation.id.clone();
                h_flex()
                    .id(SharedString::from(operation.id.clone()))
                    .w_full()
                    .gap_2()
                    .p_1()
                    .rounded_sm()
                    .when(selected, |this| {
                        this.bg(cx.theme().colors().element_selected)
                    })
                    .child(
                        Label::new(operation.state.clone())
                            .size(LabelSize::Small)
                            .color(state_color),
                    )
                    .child(
                        Label::new(operation.kind.clone())
                            .size(LabelSize::Small)
                            .color(Color::Muted),
                    )
                    .child(
                        Label::new(
                            operation
                                .repository
                                .clone()
                                .or_else(|| operation.repo_path.clone())
                                .unwrap_or_else(|| operation.repo_key.clone()),
                        )
                        .size(LabelSize::Small)
                        .truncate(),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new(
                            SharedString::from(format!("retry-{}", operation.id)),
                            "Retry",
                        )
                        .label_size(LabelSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.retry(retry_id.clone(), cx);
                        })),
                    )
                    .child(
                        Button::new(
                            SharedString::from(format!("cancel-{}", operation.id)),
                            "Cancel",
                        )
                        .label_size(LabelSize::Small)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.cancel(cancel_id.clone(), cx);
                        })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(id.clone());
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();

        let detail = self.selected_operation().map(|operation| {
            let mut detail = v_flex()
                .gap_1()
                .child(Label::new(format!("Operation {}", operation.id)).size(LabelSize::Small))
                .child(
                    Label::new(format!(
                        "{} · {} · {}",
                        operation.kind, operation.state, operation.created_at
                    ))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                );
            if let Some(object_store) = &operation.object_store {
                detail = detail.child(
                    Label::new(format!("Object store: {object_store}"))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            if let Some(error) = &operation.error {
                detail = detail.child(
                    Label::new(format!("Error: {error}"))
                        .size(LabelSize::Small)
                        .color(Color::Error),
                );
            }
            for stage in &operation.stages {
                detail = detail.child(
                    Label::new(format!(
                        "stage {}: {}{}",
                        stage.name,
                        stage.state,
                        stage
                            .detail
                            .as_ref()
                            .map(|detail| format!(" — {detail}"))
                            .unwrap_or_default()
                    ))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                );
            }
            if !operation.event_ids.is_empty() {
                detail = detail.child(
                    Label::new(format!("event ids: {}", operation.event_ids.join(", ")))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            if let Some(read_back) = &operation.read_back {
                detail = detail.child(
                    Label::new(format!("read-back: {read_back}"))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            for event in operation.progress.iter().rev().take(12) {
                detail = detail.child(
                    Label::new(format!("{} {}", event.at, event.message))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            if let Some(result) = &operation.result {
                detail = detail.child(
                    Label::new(format!("receipt: {result}"))
                        .size(LabelSize::Small)
                        .color(Color::Muted),
                );
            }
            if !operation.relay_outcomes.is_empty() {
                detail = detail.child(
                    Label::new(format!(
                        "relays: {}",
                        Value::Array(operation.relay_outcomes.clone())
                    ))
                    .size(LabelSize::Small)
                    .color(Color::Muted),
                );
            }
            detail
        });

        v_flex()
            .key_context("NostrOperationsModal")
            .on_action(cx.listener(|_, _: &menu::Cancel, _, cx| cx.emit(DismissEvent)))
            .elevation_3(cx)
            .w(rems(64.))
            .h(rems(40.))
            .p_3()
            .gap_2()
            .child(Label::new("Git-Nostr Operations").size(LabelSize::Large))
            .when_some(self.error.clone(), |this, error| {
                this.child(Label::new(error).size(LabelSize::Small).color(Color::Error))
            })
            .child(
                v_flex()
                    .id("git-nostr-operations-list")
                    .flex_1()
                    .overflow_y_scroll()
                    .gap_0p5()
                    .children(rows),
            )
            .when_some(detail, |this, detail| {
                this.child(
                    v_flex()
                        .id("git-nostr-operation-detail")
                        .max_h(rems(18.))
                        .overflow_y_scroll()
                        .border_t_1()
                        .border_color(cx.theme().colors().border_variant)
                        .pt_2()
                        .child(detail),
                )
            })
    }
}

async fn fetch_operations() -> Result<Vec<OperationView>, String> {
    let invoker =
        shared_tool_invoker().ok_or_else(|| hkask_tool_invoker::NOT_WIRED_MESSAGE.to_string())?;
    let output = invoker
        .invoke_tool(SERVER, "git_nostr_operation_list", json!({"limit": 50}))
        .await
        .map_err(|error| error.to_string())?;
    if let Some(error) = parse_tool_error(&output) {
        return Err(error.message);
    }
    let content =
        parse_tool_response(&output).ok_or_else(|| "unreadable operation list".to_string())?;
    let operations = content
        .get("operations")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    serde_json::from_value(operations).map_err(|error| format!("operation list: {error}"))
}
