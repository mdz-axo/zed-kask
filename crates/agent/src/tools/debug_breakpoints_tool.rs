use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use crate::{AgentTool, ToolCallEventStream, ToolInput, ToolPermissionContext};
use agent_client_protocol::v2::schema as acp;
use anyhow::{Result, anyhow, bail};
use gpui::{App, Entity, SharedString, Task};
use language_model::LanguageModelToolResultContent;
use parking_lot::Mutex;
use project::debugger::breakpoint_store::{
    Breakpoint, BreakpointEditAction, BreakpointState, BreakpointWithPosition,
};
use project::{Project, WorktreeSettings};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use settings::Settings as _;
use text::{Bias, PointUtf16, Unclipped};

use super::tool_permissions::{
    ResolvedProjectPath, canonicalize_worktree_roots, resolve_project_path,
};

/// Manage breakpoints and logpoints in Zed's built-in debugger (`BreakpointStore` and per-session exception filters).
///
/// Breakpoints set by this tool appear live in the editor gutter and are tracked as agent-owned so
/// `clear` only ever removes agent-created breakpoints and never deletes user-placed breakpoints.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugBreakpointsToolInput {
    /// Operation: "list", "set", "clear", or "exception".
    pub action: DebugBreakpointAction,
    /// Project-relative file path (required for "set"; optional for "clear" to remove one specific agent breakpoint).
    #[serde(default)]
    pub path: Option<String>,
    /// 1-based line number (required for "set"; optional for "clear" with `path`).
    #[serde(default)]
    pub line: Option<u32>,
    /// Optional conditional expression (pause only when condition evaluates true).
    #[serde(default)]
    pub condition: Option<String>,
    /// Optional hit-count condition (e.g. "5" to pause on the 5th hit).
    #[serde(default)]
    pub hit_condition: Option<String>,
    /// Optional logpoint message (logs without pausing; `{expr}` interpolated by adapter).
    #[serde(default)]
    pub log_message: Option<String>,
    /// Target debug session ID (optional for "list" to include exception filters; required for "exception").
    #[serde(default)]
    pub session_id: Option<u32>,
    /// Exception breakpoint filter ID (required for "exception"; discover via "list" with `session_id`).
    #[serde(default)]
    pub filter_id: Option<String>,
    /// Whether to enable or disable the exception filter (required for "exception").
    #[serde(default)]
    pub enabled: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DebugBreakpointAction {
    List,
    Set,
    Clear,
    Exception,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DebugBreakpointsToolOutput {
    List(BreakpointListOutput),
    Set(BreakpointSetOutput),
    Clear(BreakpointClearOutput),
    Exception(ExceptionFilterOutput),
    Error { error: String },
}

impl From<DebugBreakpointsToolOutput> for LanguageModelToolResultContent {
    fn from(value: DebugBreakpointsToolOutput) -> Self {
        match serde_json::to_string_pretty(&value) {
            Ok(json) => json.into(),
            Err(error) => format!("Debug breakpoints serialization failed: {error}").into(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BreakpointEntry {
    pub path: String,
    pub line: u32,
    pub enabled: bool,
    pub condition: Option<String>,
    pub hit_condition: Option<String>,
    pub log_message: Option<String>,
    pub owned_by_agent: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExceptionFilterEntry {
    pub filter: String,
    pub label: String,
    pub enabled: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BreakpointListOutput {
    pub action: String,
    pub breakpoints: Vec<BreakpointEntry>,
    pub exception_filters: Vec<ExceptionFilterEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BreakpointSetOutput {
    pub action: String,
    pub path: String,
    pub line: u32,
    pub kind: String,
    pub already_existed: bool,
    pub owned_by_agent: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct BreakpointClearOutput {
    pub action: String,
    pub cleared_count: usize,
    pub remaining_agent_breakpoints: usize,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExceptionFilterOutput {
    pub action: String,
    pub session_id: u32,
    pub filter_id: String,
    pub enabled: bool,
}

pub struct DebugBreakpointsTool {
    project: Entity<Project>,
    agent_owned: Arc<Mutex<HashSet<(PathBuf, u32)>>>,
}

impl DebugBreakpointsTool {
    pub fn new(project: Entity<Project>) -> Self {
        Self {
            project,
            agent_owned: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

fn validate_input(input: &DebugBreakpointsToolInput) -> Result<()> {
    match input.action {
        DebugBreakpointAction::List => Ok(()),
        DebugBreakpointAction::Set => {
            if input.path.as_deref().is_none_or(|p| p.trim().is_empty()) {
                bail!("path is required for \"set\" action");
            }
            let line = input
                .line
                .ok_or_else(|| anyhow!("line (1-based) is required for \"set\" action"))?;
            if line == 0 {
                bail!("line must be >= 1 (1-based line number)");
            }
            Ok(())
        }
        DebugBreakpointAction::Clear => {
            if let Some(path) = input.path.as_deref() {
                if path.trim().is_empty() {
                    bail!("path must be non-empty when provided");
                }
            }
            if let Some(line) = input.line {
                if line == 0 {
                    bail!("line must be >= 1 (1-based line number)");
                }
                if input.path.as_deref().is_none_or(|p| p.trim().is_empty()) {
                    bail!("path is required when clearing a specific line");
                }
            }
            Ok(())
        }
        DebugBreakpointAction::Exception => {
            if input.session_id.is_none() {
                bail!("session_id is required for \"exception\" action");
            }
            if input
                .filter_id
                .as_deref()
                .is_none_or(|id| id.trim().is_empty())
            {
                bail!("filter_id is required for \"exception\" action");
            }
            if input.enabled.is_none() {
                bail!("enabled (true/false) is required for \"exception\" action");
            }
            Ok(())
        }
    }
}

impl AgentTool for DebugBreakpointsTool {
    type Input = DebugBreakpointsToolInput;
    type Output = DebugBreakpointsToolOutput;

    const NAME: &'static str = "debug_breakpoints";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Other
    }

    fn allow_in_restricted_mode() -> bool {
        false
    }

    fn initial_title(
        &self,
        input: Result<Self::Input, serde_json::Value>,
        _cx: &mut App,
    ) -> SharedString {
        match input {
            Ok(input) => match (input.action, input.path.as_deref(), input.line) {
                (DebugBreakpointAction::Set, Some(path), Some(line)) => {
                    format!("Set breakpoint at {path}:{line}").into()
                }
                (DebugBreakpointAction::Clear, Some(path), Some(line)) => {
                    format!("Clear agent breakpoint at {path}:{line}").into()
                }
                (DebugBreakpointAction::Clear, Some(path), None) => {
                    format!("Clear agent breakpoints in {path}").into()
                }
                (DebugBreakpointAction::Clear, _, _) => "Clear agent breakpoints".into(),
                (DebugBreakpointAction::Exception, _, _) => "Configure exception breakpoint".into(),
                _ => "List breakpoints".into(),
            },
            Err(_) => "Manage debug breakpoints".into(),
        }
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        let project = self.project.clone();
        let agent_owned = self.agent_owned.clone();
        cx.spawn(async move |cx| {
            let result: Result<DebugBreakpointsToolOutput> = async {
                let input = input.recv().await.map_err(|e| anyhow!("{e}"))?;
                validate_input(&input)?;

                let (permission_target, prompt_text) = match input.action {
                    DebugBreakpointAction::List => (
                        "list".to_string(),
                        "List active Zed breakpoints and exception filters?".to_string(),
                    ),
                    DebugBreakpointAction::Set => {
                        let path = input.path.as_deref().unwrap_or("");
                        let line = input.line.unwrap_or(0);
                        let kind = if input.log_message.is_some() {
                            "logpoint"
                        } else {
                            "breakpoint"
                        };
                        (
                            format!("set:{path}:{line}"),
                            format!("Set agent {kind} at {path}:{line}?"),
                        )
                    }
                    DebugBreakpointAction::Clear => match (input.path.as_deref(), input.line) {
                        (Some(path), Some(line)) => (
                            format!("clear:{path}:{line}"),
                            format!("Clear agent-owned breakpoint at {path}:{line}?"),
                        ),
                        (Some(path), None) => (
                            format!("clear:{path}"),
                            format!(
                                "Clear agent-owned breakpoints in {path} (leaving user breakpoints untouched)?"
                            ),
                        ),
                        _ => (
                            "clear:all_agent".to_string(),
                            "Clear all agent-owned breakpoints (leaving user breakpoints untouched)?"
                                .to_string(),
                        ),
                    },
                    DebugBreakpointAction::Exception => {
                        let sid = input.session_id.unwrap_or_default();
                        let filter = input.filter_id.as_deref().unwrap_or("");
                        let enabled = input.enabled.unwrap_or(false);
                        (
                            format!("exception:session:{sid}:{filter}"),
                            format!(
                                "{} exception filter {filter:?} on debug session #{sid}?",
                                if enabled { "Enable" } else { "Disable" }
                            ),
                        )
                    }
                };

                let auth = cx.update(|cx| {
                    event_stream.authorize(
                        prompt_text,
                        ToolPermissionContext::new(Self::NAME, vec![permission_target]),
                        cx,
                    )
                });
                auth.await?;

                match input.action {
                    DebugBreakpointAction::List => run_list(&project, &agent_owned, &input, cx),
                    DebugBreakpointAction::Set => run_set(&project, &agent_owned, &input, cx).await,
                    DebugBreakpointAction::Clear => {
                        run_clear(&project, &agent_owned, &input, cx).await
                    }
                    DebugBreakpointAction::Exception => run_exception(&project, &input, cx),
                }
            }
            .await;

            match result {
                Ok(output) => Ok(output),
                Err(error) => Err(DebugBreakpointsToolOutput::Error {
                    error: error.to_string(),
                }),
            }
        })
    }
}

fn run_list(
    project: &Entity<Project>,
    agent_owned: &Arc<Mutex<HashSet<(PathBuf, u32)>>>,
    input: &DebugBreakpointsToolInput,
    cx: &gpui::AsyncApp,
) -> Result<DebugBreakpointsToolOutput> {
    let owned_snapshot = agent_owned.lock().clone();
    let (breakpoints, exception_filters) = project.read_with(cx, |project, cx| {
        let bp_store = project.breakpoint_store();
        let all = bp_store.read(cx).all_source_breakpoints(cx);
        let mut entries = Vec::new();
        for (path, bps) in all {
            for bp in bps {
                let key = (path.to_path_buf(), bp.row);
                entries.push(BreakpointEntry {
                    path: path.to_string_lossy().into_owned(),
                    line: bp.row + 1,
                    enabled: bp.state.is_enabled(),
                    condition: bp.condition.map(|s| s.to_string()),
                    hit_condition: bp.hit_condition.map(|s| s.to_string()),
                    log_message: bp.message.map(|s| s.to_string()),
                    owned_by_agent: owned_snapshot.contains(&key),
                });
            }
        }

        let mut filters = Vec::new();
        if let Some(sid) = input.session_id {
            let dap_store = project.dap_store();
            if let Some(session) = dap_store
                .read(cx)
                .sessions()
                .find(|s| s.read(cx).session_id().0 == sid)
            {
                filters = session
                    .read(cx)
                    .inspect_exception_breakpoints()
                    .into_iter()
                    .map(|f| ExceptionFilterEntry {
                        filter: f.filter,
                        label: f.label,
                        enabled: f.enabled,
                    })
                    .collect();
            }
        }
        (entries, filters)
    });

    Ok(DebugBreakpointsToolOutput::List(BreakpointListOutput {
        action: "list".to_string(),
        breakpoints,
        exception_filters,
    }))
}

async fn resolve_safe_path(
    project: &Entity<Project>,
    raw_path: &str,
    cx: &mut gpui::AsyncApp,
) -> Result<(project::ProjectPath, PathBuf)> {
    let fs = project.read_with(cx, |project, _| project.fs().clone());
    let roots = canonicalize_worktree_roots(project, &fs, cx).await;
    project.read_with(cx, |project, cx| {
        if !project.is_local() {
            bail!("debug_breakpoints requires a local project worktree");
        }
        let project_path = match resolve_project_path(project, raw_path, &roots, cx)? {
            ResolvedProjectPath::Safe(path) => path,
            ResolvedProjectPath::SymlinkEscape { .. } => {
                bail!("debug_breakpoints refuses symlink escapes")
            }
        };
        for settings in [
            WorktreeSettings::get_global(cx),
            WorktreeSettings::get(Some((&project_path).into()), cx),
        ] {
            if settings.is_path_excluded(&project_path.path)
                || settings.is_path_private(&project_path.path)
            {
                bail!("debug_breakpoints refuses private or excluded paths");
            }
        }
        let abs_path = project
            .absolute_path(&project_path, cx)
            .ok_or_else(|| anyhow!("could not resolve absolute path for {raw_path:?}"))?;
        Ok((project_path, abs_path))
    })
}

async fn run_set(
    project: &Entity<Project>,
    agent_owned: &Arc<Mutex<HashSet<(PathBuf, u32)>>>,
    input: &DebugBreakpointsToolInput,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugBreakpointsToolOutput> {
    let raw_path = input.path.as_deref().unwrap_or("");
    let line = input.line.unwrap_or(1);
    let row = line - 1;
    let (project_path, abs_path) = resolve_safe_path(project, raw_path, cx).await?;

    let buffer = project
        .update(cx, |project, cx| project.open_buffer(project_path, cx))
        .await?;

    let (clipped_row, anchor) = buffer.read_with(cx, |buffer, _| {
        let snapshot = buffer.snapshot();
        let point = snapshot.clip_point_utf16(Unclipped(PointUtf16::new(row, 0)), Bias::Left);
        (point.row, snapshot.anchor_after(point))
    });

    let already_existed = project.read_with(cx, |project, cx| {
        project
            .breakpoint_store()
            .read(cx)
            .breakpoint_at_row(&abs_path, clipped_row, cx)
            .is_some()
    });

    let kind = if input.log_message.is_some() {
        "logpoint"
    } else if input.condition.is_some() {
        "conditional_breakpoint"
    } else {
        "breakpoint"
    };

    if !already_existed {
        let bp = Breakpoint {
            message: input.log_message.as_deref().map(Arc::from),
            hit_condition: input.hit_condition.as_deref().map(Arc::from),
            condition: input.condition.as_deref().map(Arc::from),
            state: BreakpointState::Enabled,
        };
        let bp_store = project.read_with(cx, |project, _| project.breakpoint_store());
        bp_store.update(cx, |store, cx| {
            store.toggle_breakpoint(
                buffer,
                BreakpointWithPosition {
                    position: anchor,
                    bp,
                },
                BreakpointEditAction::Toggle,
                cx,
            );
        });
        agent_owned.lock().insert((abs_path.clone(), clipped_row));
    }

    let owned_by_agent = agent_owned.lock().contains(&(abs_path, clipped_row));
    Ok(DebugBreakpointsToolOutput::Set(BreakpointSetOutput {
        action: "set".to_string(),
        path: raw_path.to_string(),
        line: clipped_row + 1,
        kind: kind.to_string(),
        already_existed,
        owned_by_agent,
    }))
}

async fn run_clear(
    project: &Entity<Project>,
    agent_owned: &Arc<Mutex<HashSet<(PathBuf, u32)>>>,
    input: &DebugBreakpointsToolInput,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugBreakpointsToolOutput> {
    let targets: Vec<(PathBuf, u32)> = match (input.path.as_deref(), input.line) {
        (Some(raw_path), Some(line)) => {
            let (_, abs_path) = resolve_safe_path(project, raw_path, cx).await?;
            let key = (abs_path, line - 1);
            if !agent_owned.lock().contains(&key) {
                bail!(
                    "refusing to clear breakpoint at {raw_path}:{line}: it is not owned by the agent (user breakpoints are preserved)"
                );
            }
            vec![key]
        }
        (Some(raw_path), None) => {
            let (_, abs_path) = resolve_safe_path(project, raw_path, cx).await?;
            agent_owned
                .lock()
                .iter()
                .filter(|(p, _)| *p == abs_path)
                .cloned()
                .collect()
        }
        (None, _) => agent_owned.lock().iter().cloned().collect(),
    };

    let mut cleared_count = 0usize;
    let bp_store = project.read_with(cx, |project, _| project.breakpoint_store());
    for (abs_path, row) in targets {
        let existing =
            bp_store.read_with(cx, |store, cx| store.breakpoint_at_row(&abs_path, row, cx));
        if let Some((buffer, bp)) = existing {
            bp_store.update(cx, |store, cx| {
                store.toggle_breakpoint(buffer, bp, BreakpointEditAction::Toggle, cx);
            });
            cleared_count += 1;
        }
        agent_owned.lock().remove(&(abs_path, row));
    }

    let remaining = agent_owned.lock().len();
    Ok(DebugBreakpointsToolOutput::Clear(BreakpointClearOutput {
        action: "clear".to_string(),
        cleared_count,
        remaining_agent_breakpoints: remaining,
    }))
}

fn run_exception(
    project: &Entity<Project>,
    input: &DebugBreakpointsToolInput,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugBreakpointsToolOutput> {
    let sid = input
        .session_id
        .ok_or_else(|| anyhow!("session_id is required"))?;
    let filter_id = input
        .filter_id
        .as_deref()
        .ok_or_else(|| anyhow!("filter_id is required"))?;
    let enabled = input
        .enabled
        .ok_or_else(|| anyhow!("enabled is required"))?;

    let session = project.read_with(cx, |project, cx| {
        project
            .dap_store()
            .read(cx)
            .sessions()
            .find(|s| s.read(cx).session_id().0 == sid)
            .cloned()
    });
    let Some(session) = session else {
        bail!("debug session #{sid} not found");
    };
    session.update(cx, |session, cx| {
        session.set_exception_breakpoint_enabled(filter_id, enabled, cx)
    })?;

    Ok(DebugBreakpointsToolOutput::Exception(
        ExceptionFilterOutput {
            action: "exception".to_string(),
            session_id: sid,
            filter_id: filter_id.to_string(),
            enabled,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_breakpoints_is_disallowed_in_restricted_mode() {
        assert!(!DebugBreakpointsTool::allow_in_restricted_mode());
    }

    #[test]
    fn input_validation_enforces_required_fields_and_rejects_unknown_keys() {
        let unknown: Result<DebugBreakpointsToolInput, _> =
            serde_json::from_str(r#"{"action":"list","extra":true}"#);
        assert!(unknown.is_err());

        let zero_line: DebugBreakpointsToolInput =
            serde_json::from_str(r#"{"action":"set","path":"src/main.rs","line":0}"#).unwrap();
        assert!(validate_input(&zero_line).is_err());

        let missing_filter: DebugBreakpointsToolInput =
            serde_json::from_str(r#"{"action":"exception","session_id":1,"enabled":true}"#)
                .unwrap();
        assert!(validate_input(&missing_filter).is_err());

        let valid_logpoint: DebugBreakpointsToolInput = serde_json::from_str(
            r#"{"action":"set","path":"src/main.rs","line":12,"log_message":"x={x}"}"#,
        )
        .unwrap();
        assert!(validate_input(&valid_logpoint).is_ok());
    }

    fn init_bp_test(cx: &mut gpui::TestAppContext) {
        use settings::Settings as _;
        cx.update(|cx| {
            let store = settings::SettingsStore::test(cx);
            cx.set_global(store);
            let mut updated = agent_settings::AgentSettings::get_global(cx).clone();
            updated.tool_permissions.default = settings::ToolPermissionMode::Allow;
            agent_settings::AgentSettings::override_global(updated, cx);
        });
    }

    #[gpui::test]
    async fn clear_with_path_only_clears_only_that_file(cx: &mut gpui::TestAppContext) {
        init_bp_test(cx);
        let fs = project::FakeFs::new(cx.executor());
        fs.insert_tree(
            util::path!("/project"),
            serde_json::json!({
                "a.rs": "line1\nline2\nline3\nline4\nline5\n",
                "b.rs": "line1\nline2\nline3\nline4\nline5\n",
            }),
        )
        .await;
        let project = Project::test(fs, [util::path!("/project").as_ref()], cx).await;

        // Place a user-owned breakpoint at a.rs:1 (row 0) directly in BreakpointStore.
        let (a_proj, a_abs) = cx.update(|cx| {
            let wt = project.read(cx).visible_worktrees(cx).next().unwrap();
            let wt_id = wt.read(cx).id();
            let abs = wt.read(cx).abs_path().join("a.rs");
            (
                project::ProjectPath {
                    worktree_id: wt_id,
                    path: util::rel_path::rel_path("a.rs").into(),
                },
                abs,
            )
        });
        let b_abs = cx.update(|cx| {
            project
                .read(cx)
                .visible_worktrees(cx)
                .next()
                .unwrap()
                .read(cx)
                .abs_path()
                .join("b.rs")
        });
        let a_buf = project
            .update(cx, |p, cx| p.open_buffer(a_proj, cx))
            .await
            .unwrap();
        let user_anchor =
            a_buf.read_with(cx, |b, _| b.snapshot().anchor_after(PointUtf16::new(0, 0)));
        project.update(cx, |p, cx| {
            p.breakpoint_store().update(cx, |store, cx| {
                store.toggle_breakpoint(
                    a_buf,
                    BreakpointWithPosition {
                        position: user_anchor,
                        bp: Breakpoint::new_standard(),
                    },
                    BreakpointEditAction::Toggle,
                    cx,
                );
            });
        });

        let tool = Arc::new(DebugBreakpointsTool::new(project.clone()));

        // Set agent breakpoints at a.rs:2, a.rs:3, and b.rs:2.
        for (path, line) in [("a.rs", 2), ("a.rs", 3), ("b.rs", 2)] {
            let (stream, _rx) = ToolCallEventStream::test();
            let res = cx
                .update(|cx| {
                    tool.clone().run(
                        ToolInput::resolved(DebugBreakpointsToolInput {
                            action: DebugBreakpointAction::Set,
                            path: Some(path.to_string()),
                            line: Some(line),
                            condition: None,
                            hit_condition: None,
                            log_message: None,
                            session_id: None,
                            filter_id: None,
                            enabled: None,
                        }),
                        stream,
                        cx,
                    )
                })
                .await
                .expect("set breakpoint should succeed");
            assert!(matches!(
                res,
                DebugBreakpointsToolOutput::Set(BreakpointSetOutput {
                    owned_by_agent: true,
                    already_existed: false,
                    ..
                })
            ));
        }

        // SF3: path-only clear on a.rs clears only a.rs agent breakpoints, leaving b.rs and user bp.
        let (stream, _rx) = ToolCallEventStream::test();
        let clear_a = cx
            .update(|cx| {
                tool.clone().run(
                    ToolInput::resolved(DebugBreakpointsToolInput {
                        action: DebugBreakpointAction::Clear,
                        path: Some("a.rs".to_string()),
                        line: None,
                        condition: None,
                        hit_condition: None,
                        log_message: None,
                        session_id: None,
                        filter_id: None,
                        enabled: None,
                    }),
                    stream,
                    cx,
                )
            })
            .await
            .expect("path-only clear should succeed");
        match clear_a {
            DebugBreakpointsToolOutput::Clear(out) => {
                assert_eq!(out.cleared_count, 2);
                assert_eq!(out.remaining_agent_breakpoints, 1);
            }
            other => panic!("expected Clear output, got: {other:?}"),
        }

        project.read_with(cx, |p, cx| {
            let store = p.breakpoint_store().read(cx);
            assert!(
                store.breakpoint_at_row(&a_abs, 0, cx).is_some(),
                "user bp at a.rs:1 preserved"
            );
            assert!(
                store.breakpoint_at_row(&a_abs, 1, cx).is_none(),
                "a.rs:2 cleared"
            );
            assert!(
                store.breakpoint_at_row(&a_abs, 2, cx).is_none(),
                "a.rs:3 cleared"
            );
            assert!(
                store.breakpoint_at_row(&b_abs, 1, cx).is_some(),
                "b.rs:2 must remain untouched"
            );
        });

        // Clear all remaining agent breakpoints (path: None, line: None).
        let (stream, _rx) = ToolCallEventStream::test();
        let clear_all = cx
            .update(|cx| {
                tool.clone().run(
                    ToolInput::resolved(DebugBreakpointsToolInput {
                        action: DebugBreakpointAction::Clear,
                        path: None,
                        line: None,
                        condition: None,
                        hit_condition: None,
                        log_message: None,
                        session_id: None,
                        filter_id: None,
                        enabled: None,
                    }),
                    stream,
                    cx,
                )
            })
            .await
            .expect("clear-all should succeed");
        match clear_all {
            DebugBreakpointsToolOutput::Clear(out) => {
                assert_eq!(out.cleared_count, 1);
                assert_eq!(out.remaining_agent_breakpoints, 0);
            }
            other => panic!("expected Clear output, got: {other:?}"),
        }
        project.read_with(cx, |p, cx| {
            let store = p.breakpoint_store().read(cx);
            assert!(
                store.breakpoint_at_row(&a_abs, 0, cx).is_some(),
                "user bp still preserved"
            );
            assert!(
                store.breakpoint_at_row(&b_abs, 1, cx).is_none(),
                "b.rs:2 now cleared"
            );
        });
    }

    #[gpui::test]
    async fn set_out_of_range_line_tracks_clipped_row_ownership(cx: &mut gpui::TestAppContext) {
        init_bp_test(cx);
        let fs = project::FakeFs::new(cx.executor());
        fs.insert_tree(
            util::path!("/project"),
            serde_json::json!({
                "short.rs": "line1\nline2\nline3\n",
            }),
        )
        .await;
        let project = Project::test(fs, [util::path!("/project").as_ref()], cx).await;
        let abs = cx.update(|cx| {
            project
                .read(cx)
                .visible_worktrees(cx)
                .next()
                .unwrap()
                .read(cx)
                .abs_path()
                .join("short.rs")
        });
        let tool = Arc::new(DebugBreakpointsTool::new(project.clone()));

        // Request line 999 on a 4-row buffer (3 lines + trailing newline -> max row 3, 1-based line 4).
        let (stream, _rx) = ToolCallEventStream::test();
        let set_res = cx
            .update(|cx| {
                tool.clone().run(
                    ToolInput::resolved(DebugBreakpointsToolInput {
                        action: DebugBreakpointAction::Set,
                        path: Some("short.rs".to_string()),
                        line: Some(999),
                        condition: None,
                        hit_condition: None,
                        log_message: None,
                        session_id: None,
                        filter_id: None,
                        enabled: None,
                    }),
                    stream,
                    cx,
                )
            })
            .await
            .expect("set with out-of-range line should clip and succeed");

        let clipped_line = match set_res {
            DebugBreakpointsToolOutput::Set(out) => {
                assert!(out.owned_by_agent, "clipped breakpoint must be agent-owned");
                assert!(!out.already_existed);
                assert!(
                    out.line < 999,
                    "reported line should be the clipped line, got {}",
                    out.line
                );
                out.line
            }
            other => panic!("expected Set output, got: {other:?}"),
        };
        let clipped_row = clipped_line - 1;
        project.read_with(cx, |p, cx| {
            assert!(
                p.breakpoint_store()
                    .read(cx)
                    .breakpoint_at_row(&abs, clipped_row, cx)
                    .is_some(),
                "breakpoint should exist at clipped row {clipped_row}"
            );
        });

        // SF3: clearing at the clipped line must recognize agent ownership and remove it.
        let (stream, _rx) = ToolCallEventStream::test();
        let clear_res = cx
            .update(|cx| {
                tool.clone().run(
                    ToolInput::resolved(DebugBreakpointsToolInput {
                        action: DebugBreakpointAction::Clear,
                        path: Some("short.rs".to_string()),
                        line: Some(clipped_line),
                        condition: None,
                        hit_condition: None,
                        log_message: None,
                        session_id: None,
                        filter_id: None,
                        enabled: None,
                    }),
                    stream,
                    cx,
                )
            })
            .await
            .expect("clearing clipped agent breakpoint must succeed");
        match clear_res {
            DebugBreakpointsToolOutput::Clear(out) => {
                assert_eq!(out.cleared_count, 1);
                assert_eq!(out.remaining_agent_breakpoints, 0);
            }
            other => panic!("expected Clear output, got: {other:?}"),
        }
        project.read_with(cx, |p, cx| {
            assert!(
                p.breakpoint_store()
                    .read(cx)
                    .breakpoint_at_row(&abs, clipped_row, cx)
                    .is_none(),
                "clipped breakpoint should be removed from BreakpointStore"
            );
        });
    }
}
