use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::Duration,
};

use crate::{AgentTool, ToolCallEventStream, ToolInput, ToolPermissionContext};
use agent_client_protocol::v2::schema as acp;
use anyhow::{Result, anyhow, bail};
use futures::FutureExt as _;
use gpui::{App, Entity, SharedString, Task};
use language_model::LanguageModelToolResultContent;
use parking_lot::Mutex;
use project::Project;
use project::debugger::dap_store::{HeadlessCargoTest, HeadlessLaunchRequest};
use project::debugger::session::{
    Session, SessionStepKind, StopWaitOutcome, ThreadId, ThreadStatus,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const DEFAULT_TIMEOUT_SECS: u64 = 30;
const MAX_TIMEOUT_SECS: u64 = 120;

/// Launch, step, pause, and terminate Zed debugger sessions headlessly (`CodeLLDB`, `GDB`, `Debugpy`, `Delve`, `JavaScript`).
///
/// Launches route stdio to DAP `OutputEvent`s (never `RunInTerminal`) and support Rust `cargo test`
/// targets via `CargoLocator` or explicit `program`/`args`. Every launch and control step is bounded
/// by a timeout, and cancelling a launch automatically shuts down the spawned session.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebugSessionToolInput {
    /// Operation: "launch", "continue", "step_over", "step_in", "step_out", "pause", or "terminate".
    pub action: DebugSessionAction,
    /// Debug adapter name for "launch" (default: "CodeLLDB"; built-ins: CodeLLDB, GDB, Debugpy, Delve, JavaScript).
    #[serde(default)]
    pub adapter: Option<String>,
    /// Optional human-readable label for "launch".
    #[serde(default)]
    pub label: Option<String>,
    /// Rust cargo-test launch specification via `CargoLocator` (mutually exclusive with `program`).
    #[serde(default)]
    pub cargo_test: Option<CargoTestInput>,
    /// Explicit binary or script path for "launch" (mutually exclusive with `cargo_test`).
    #[serde(default)]
    pub program: Option<String>,
    /// Optional arguments passed to `program` for "launch".
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional working directory for "launch" (defaults to the first project worktree root).
    #[serde(default)]
    pub cwd: Option<String>,
    /// Optional environment variables for "launch".
    #[serde(default)]
    pub env: HashMap<String, String>,
    /// Target debug session ID (required for continue/step_*/pause/terminate).
    #[serde(default)]
    pub session_id: Option<u32>,
    /// Optional thread ID for stepping/continue/pause (defaults to the first stopped thread).
    #[serde(default)]
    pub thread_id: Option<i64>,
    /// Maximum seconds to wait for a stop/exit event (default 30, max 120).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CargoTestInput {
    /// Optional Cargo package name (`-p <package>`).
    #[serde(default)]
    pub package: Option<String>,
    /// Test filter name passed after `--` (e.g. `my_mod::my_test`).
    pub test_name: String,
    /// Optional extra cargo test flags before `--` (e.g. `["--lib"]`).
    #[serde(default)]
    pub extra_args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DebugSessionAction {
    Launch,
    Continue,
    StepOver,
    StepIn,
    StepOut,
    Pause,
    Terminate,
}

impl DebugSessionAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Launch => "launch",
            Self::Continue => "continue",
            Self::StepOver => "step_over",
            Self::StepIn => "step_in",
            Self::StepOut => "step_out",
            Self::Pause => "pause",
            Self::Terminate => "terminate",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DebugSessionToolOutput {
    Outcome(SessionActionOutput),
    Error { error: String },
}

impl From<DebugSessionToolOutput> for LanguageModelToolResultContent {
    fn from(value: DebugSessionToolOutput) -> Self {
        match serde_json::to_string_pretty(&value) {
            Ok(json) => json.into(),
            Err(error) => format!("Debug session serialization failed: {error}").into(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SessionActionOutput {
    pub action: String,
    pub session_id: u32,
    pub status: String,
    pub stopped_thread_id: Option<i64>,
    pub owned_by_agent: bool,
}

pub struct DebugSessionTool {
    project: Entity<Project>,
    agent_owned_sessions: Arc<Mutex<HashSet<u32>>>,
}

impl DebugSessionTool {
    pub fn new(project: Entity<Project>) -> Self {
        Self {
            project,
            agent_owned_sessions: Arc::new(Mutex::new(HashSet::new())),
        }
    }
}

fn validate_input(input: &DebugSessionToolInput) -> Result<()> {
    if let Some(secs) = input.timeout_secs {
        if secs == 0 || secs > MAX_TIMEOUT_SECS {
            bail!("timeout_secs must be in 1..={MAX_TIMEOUT_SECS} (got {secs})");
        }
    }
    match input.action {
        DebugSessionAction::Launch => {
            if input.cargo_test.is_some() && input.program.is_some() {
                bail!("supply either `cargo_test` or `program`, not both");
            }
            if input.cargo_test.is_none()
                && input.program.as_deref().is_none_or(|p| p.trim().is_empty())
            {
                bail!("launch requires either `cargo_test` or a non-empty `program`");
            }
            if let Some(ct) = &input.cargo_test {
                if ct.test_name.trim().is_empty() {
                    bail!("cargo_test.test_name must be non-empty");
                }
            }
            Ok(())
        }
        DebugSessionAction::Continue
        | DebugSessionAction::StepOver
        | DebugSessionAction::StepIn
        | DebugSessionAction::StepOut
        | DebugSessionAction::Pause
        | DebugSessionAction::Terminate => {
            if input.session_id.is_none() {
                bail!(
                    "session_id is required for {:?} action",
                    input.action.as_str()
                );
            }
            Ok(())
        }
    }
}

impl AgentTool for DebugSessionTool {
    type Input = DebugSessionToolInput;
    type Output = DebugSessionToolOutput;

    const NAME: &'static str = "debug_session";

    fn kind() -> acp::ToolKind {
        acp::ToolKind::Execute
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
            Ok(input) => match input.action {
                DebugSessionAction::Launch => {
                    if let Some(ct) = &input.cargo_test {
                        format!("Debug cargo test `{}`", ct.test_name).into()
                    } else if let Some(prog) = &input.program {
                        format!("Debug launch `{prog}`").into()
                    } else {
                        "Launch debug session".into()
                    }
                }
                action => match input.session_id {
                    Some(id) => format!("Debug {} (session #{id})", action.as_str()).into(),
                    None => format!("Debug {}", action.as_str()).into(),
                },
            },
            Err(_) => "Control debug session".into(),
        }
    }

    fn run(
        self: Arc<Self>,
        input: ToolInput<Self::Input>,
        event_stream: ToolCallEventStream,
        cx: &mut App,
    ) -> Task<Result<Self::Output, Self::Output>> {
        let project = self.project.clone();
        let owned = self.agent_owned_sessions.clone();
        cx.spawn(async move |cx| {
            let result: Result<DebugSessionToolOutput> = async {
                let input = input.recv().await.map_err(|e| anyhow!("{e}"))?;
                validate_input(&input)?;

                let (permission_target, prompt_text) = match input.action {
                    DebugSessionAction::Launch => {
                        let adapter = input.adapter.as_deref().unwrap_or("CodeLLDB");
                        let target_desc = if let Some(ct) = &input.cargo_test {
                            format!("cargo test {}", ct.test_name)
                        } else {
                            input.program.clone().unwrap_or_default()
                        };
                        (
                            format!("launch:{adapter}:{target_desc}"),
                            format!(
                                "Launch debug session under {adapter} for `{target_desc}`? (Executes project code.)"
                            ),
                        )
                    }
                    DebugSessionAction::Terminate => {
                        let sid = input.session_id.unwrap_or_default();
                        let is_agent = owned.lock().contains(&sid);
                        let owner_label = if is_agent {
                            "agent-owned"
                        } else {
                            "user-owned"
                        };
                        (
                            format!("terminate:session:{sid}"),
                            format!("Terminate {owner_label} debug session #{sid}?"),
                        )
                    }
                    action => {
                        let sid = input.session_id.unwrap_or_default();
                        (
                            format!("{}:session:{sid}", action.as_str()),
                            format!("Run `{}` on debug session #{sid}?", action.as_str()),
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

                let timeout = Duration::from_secs(
                    input
                        .timeout_secs
                        .unwrap_or(DEFAULT_TIMEOUT_SECS)
                        .clamp(1, MAX_TIMEOUT_SECS),
                );

                match input.action {
                    DebugSessionAction::Launch => {
                        run_launch(&project, &owned, &input, timeout, &event_stream, cx).await
                    }
                    DebugSessionAction::Terminate => {
                        run_terminate(&project, &owned, &input, timeout, &event_stream, cx).await
                    }
                    action => {
                        run_control(&project, &owned, action, &input, timeout, &event_stream, cx)
                            .await
                    }
                }
            }
            .await;

            match result {
                Ok(output) => Ok(output),
                Err(error) => Err(DebugSessionToolOutput::Error {
                    error: error.to_string(),
                }),
            }
        })
    }
}

fn find_session(
    project: &Entity<Project>,
    session_id: u32,
    cx: &gpui::AsyncApp,
) -> Result<Entity<Session>> {
    project
        .read_with(cx, |project, cx| {
            project
                .dap_store()
                .read(cx)
                .sessions()
                .find(|s| s.read(cx).session_id().0 == session_id)
                .cloned()
        })
        .ok_or_else(|| anyhow!("debug session #{session_id} not found"))
}

async fn await_with_timeout_and_cancel<T: 'static>(
    task: Task<Result<T>>,
    timeout: Duration,
    event_stream: &ToolCallEventStream,
    timeout_msg: impl FnOnce() -> String,
    cancel_msg: impl FnOnce() -> String,
    cx: &gpui::AsyncApp,
) -> Result<T> {
    let timer = cx.background_executor().timer(timeout);
    futures::select! {
        res = task.fuse() => res,
        _ = timer.fuse() => bail!("{}", timeout_msg()),
        _ = event_stream.cancelled_by_user().fuse() => bail!("{}", cancel_msg()),
    }
}

async fn run_launch(
    project: &Entity<Project>,
    owned: &Arc<Mutex<HashSet<u32>>>,
    input: &DebugSessionToolInput,
    timeout: Duration,
    event_stream: &ToolCallEventStream,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugSessionToolOutput> {
    let worktree = project.read_with(cx, |project, cx| {
        if !project.is_local() {
            return None;
        }
        project.visible_worktrees(cx).next()
    });
    let Some(worktree) = worktree else {
        bail!("debug_session launch requires an open local project worktree");
    };

    let adapter = input
        .adapter
        .clone()
        .unwrap_or_else(|| "CodeLLDB".to_string());
    let launch_req = HeadlessLaunchRequest {
        adapter,
        label: input.label.clone(),
        program: input.program.clone(),
        args: input.args.clone(),
        cwd: input.cwd.as_deref().map(PathBuf::from),
        env: input
            .env
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        cargo_test: input.cargo_test.as_ref().map(|ct| HeadlessCargoTest {
            package: ct.package.clone(),
            test_name: ct.test_name.clone(),
            extra_args: ct.extra_args.clone(),
        }),
    };

    let dap_store = project.read_with(cx, |project, _| project.dap_store());
    let launch_task = dap_store.update(cx, |store, cx| {
        store.launch_headless(launch_req, worktree, cx)
    });

    let session_id = await_with_timeout_and_cancel(
        launch_task,
        timeout,
        event_stream,
        || {
            format!(
                "debug_session launch timed out after {}s",
                timeout.as_secs()
            )
        },
        || "debug_session launch cancelled by user".to_string(),
        cx,
    )
    .await?;
    owned.lock().insert(session_id);

    let session = find_session(project, session_id, cx)?;
    let wait_task = session.update(cx, |session, cx| {
        session.wait_for_initial_stop_or_exit(timeout, cx)
    });

    let outcome = futures::select! {
        outcome = wait_task.fuse() => outcome,
        _ = event_stream.cancelled_by_user().fuse() => {
            let _ = dap_store.update(cx, |store, cx| store.shutdown_session_by_u32(session_id, cx)).await;
            owned.lock().remove(&session_id);
            bail!("debug_session launch cancelled by user; spawned session #{session_id} terminated");
        }
    };

    Ok(finish_wait_outcome("launch", session_id, outcome, owned))
}

fn finish_wait_outcome(
    action: &str,
    session_id: u32,
    outcome: StopWaitOutcome,
    owned: &Arc<Mutex<HashSet<u32>>>,
) -> DebugSessionToolOutput {
    let (status, stopped_thread_id) = match outcome {
        StopWaitOutcome::Stopped { thread_id } => ("stopped", thread_id),
        StopWaitOutcome::Exited => {
            owned.lock().remove(&session_id);
            ("exited", None)
        }
        StopWaitOutcome::TimedOut => ("timed_out_running", None),
    };

    DebugSessionToolOutput::Outcome(SessionActionOutput {
        action: action.to_string(),
        session_id,
        status: status.to_string(),
        stopped_thread_id,
        owned_by_agent: owned.lock().contains(&session_id),
    })
}

async fn run_control(
    project: &Entity<Project>,
    owned: &Arc<Mutex<HashSet<u32>>>,
    action: DebugSessionAction,
    input: &DebugSessionToolInput,
    timeout: Duration,
    event_stream: &ToolCallEventStream,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugSessionToolOutput> {
    let session_id = input
        .session_id
        .ok_or_else(|| anyhow!("session_id is required"))?;
    let session = find_session(project, session_id, cx)?;

    let tid = if let Some(id) = input.thread_id {
        ThreadId(id)
    } else {
        let threads_task = session.update(cx, |session, cx| session.inspect_threads(None, cx));
        let threads = await_with_timeout_and_cancel(
            threads_task,
            timeout,
            event_stream,
            || {
                format!(
                    "debug_session {} timed out waiting for threads after {}s",
                    action.as_str(),
                    timeout.as_secs()
                )
            },
            || format!("debug_session {} cancelled by user", action.as_str()),
            cx,
        )
        .await?;
        let picked = threads
            .iter()
            .find(|t| t.status == ThreadStatus::Stopped)
            .or_else(|| threads.first())
            .ok_or_else(|| anyhow!("no threads found in debug session #{session_id}"))?;
        ThreadId(picked.id)
    };

    let step_kind = match action {
        DebugSessionAction::Continue => SessionStepKind::Continue,
        DebugSessionAction::StepOver => SessionStepKind::StepOver,
        DebugSessionAction::StepIn => SessionStepKind::StepIn,
        DebugSessionAction::StepOut => SessionStepKind::StepOut,
        DebugSessionAction::Pause => SessionStepKind::Pause,
        _ => unreachable!(),
    };

    let wait_task = session.update(cx, |session, cx| {
        let wait = session.wait_for_stop_or_exit(timeout, cx);
        session.control_step(step_kind, tid, cx);
        wait
    });

    let outcome = futures::select! {
        outcome = wait_task.fuse() => outcome,
        _ = event_stream.cancelled_by_user().fuse() => {
            bail!("debug_session {} cancelled by user", action.as_str());
        }
    };

    Ok(finish_wait_outcome(
        action.as_str(),
        session_id,
        outcome,
        owned,
    ))
}

async fn run_terminate(
    project: &Entity<Project>,
    owned: &Arc<Mutex<HashSet<u32>>>,
    input: &DebugSessionToolInput,
    timeout: Duration,
    event_stream: &ToolCallEventStream,
    cx: &mut gpui::AsyncApp,
) -> Result<DebugSessionToolOutput> {
    let session_id = input
        .session_id
        .ok_or_else(|| anyhow!("session_id is required"))?;
    let dap_store = project.read_with(cx, |project, _| project.dap_store());
    let shutdown_task = dap_store.update(cx, |store, cx| {
        store.shutdown_session_by_u32(session_id, cx)
    });
    await_with_timeout_and_cancel(
        shutdown_task,
        timeout,
        event_stream,
        || {
            format!(
                "debug_session terminate timed out after {}s for session #{session_id}",
                timeout.as_secs()
            )
        },
        || "debug_session terminate cancelled by user".to_string(),
        cx,
    )
    .await?;
    owned.lock().remove(&session_id);

    Ok(DebugSessionToolOutput::Outcome(SessionActionOutput {
        action: "terminate".to_string(),
        session_id,
        status: "terminated".to_string(),
        stopped_thread_id: None,
        owned_by_agent: false,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_session_is_disallowed_in_restricted_mode() {
        assert!(!DebugSessionTool::allow_in_restricted_mode());
    }

    #[test]
    fn input_validation_enforces_launch_and_control_invariants() {
        let unknown: Result<DebugSessionToolInput, _> =
            serde_json::from_str(r#"{"action":"pause","session_id":1,"bogus":true}"#);
        assert!(unknown.is_err());

        let both_targets: DebugSessionToolInput = serde_json::from_str(
            r#"{"action":"launch","program":"/bin/true","cargo_test":{"test_name":"t"}}"#,
        )
        .unwrap();
        assert!(validate_input(&both_targets).is_err());

        let no_target: DebugSessionToolInput =
            serde_json::from_str(r#"{"action":"launch"}"#).unwrap();
        assert!(validate_input(&no_target).is_err());

        let bad_timeout: DebugSessionToolInput =
            serde_json::from_str(r#"{"action":"pause","session_id":1,"timeout_secs":999}"#)
                .unwrap();
        assert!(validate_input(&bad_timeout).is_err());

        let valid_cargo: DebugSessionToolInput = serde_json::from_str(
            r#"{"action":"launch","cargo_test":{"package":"agent","test_name":"my_test"}}"#,
        )
        .unwrap();
        assert!(validate_input(&valid_cargo).is_ok());
    }

    fn init_tool_test(cx: &mut gpui::TestAppContext) -> &'static str {
        use settings::Settings as _;
        cx.update(|cx| {
            let settings_store = settings::SettingsStore::test(cx);
            cx.set_global(settings_store);
            let mut settings = agent_settings::AgentSettings::get_global(cx).clone();
            settings.tool_permissions.default = settings::ToolPermissionMode::Allow;
            agent_settings::AgentSettings::override_global(settings, cx);
            project::debugger::dap_store::DapStore::register_stalling_adapter_for_test(cx)
        })
    }

    async fn test_project(cx: &mut gpui::TestAppContext) -> Entity<Project> {
        let fs = project::FakeFs::new(cx.executor());
        fs.insert_tree(
            util::path!("/project"),
            serde_json::json!({ "main.rs": "fn main() {}\n" }),
        )
        .await;
        Project::test(fs, [util::path!("/project").as_ref()], cx).await
    }

    fn launch_input(adapter: &str, timeout_secs: u64) -> ToolInput<DebugSessionToolInput> {
        ToolInput::resolved(DebugSessionToolInput {
            action: DebugSessionAction::Launch,
            adapter: Some(adapter.to_string()),
            label: None,
            cargo_test: None,
            program: Some("/bin/true".to_string()),
            args: vec![],
            cwd: None,
            env: HashMap::new(),
            session_id: None,
            thread_id: None,
            timeout_secs: Some(timeout_secs),
        })
    }

    async fn setup_stalling_launch_tool(
        cx: &mut gpui::TestAppContext,
    ) -> (
        &'static str,
        Entity<project::debugger::dap_store::DapStore>,
        Arc<DebugSessionTool>,
    ) {
        let adapter = init_tool_test(cx);
        let project = test_project(cx).await;
        let dap_store = project.read_with(cx, |p, _| p.dap_store());
        let tool = Arc::new(DebugSessionTool::new(project));
        (adapter, dap_store, tool)
    }

    #[gpui::test]
    async fn run_launch_times_out_and_cleans_up_session(cx: &mut gpui::TestAppContext) {
        let (adapter, dap_store, tool) = setup_stalling_launch_tool(cx).await;
        let (event_stream, _rx) = ToolCallEventStream::test();
        let input = launch_input(adapter, 1);

        let task = cx.update(|cx| tool.run(input, event_stream, cx));
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        let result = task.await;
        cx.run_until_parked();

        match result {
            Err(DebugSessionToolOutput::Error { error }) => {
                assert!(
                    error.contains("timed out"),
                    "expected launch timeout error, got: {error}"
                );
            }
            other => panic!("expected launch timeout error, got: {other:?}"),
        }
        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            0,
            "B5: timed-out launch must tear down the eagerly inserted session"
        );
    }

    #[gpui::test]
    async fn run_launch_cancelled_by_user_cleans_up_session(cx: &mut gpui::TestAppContext) {
        let (adapter, dap_store, tool) = setup_stalling_launch_tool(cx).await;
        let (event_stream, _rx, mut cancel_tx) = ToolCallEventStream::test_with_cancellation();
        let input = launch_input(adapter, 30);

        let task = cx.update(|cx| tool.run(input, event_stream, cx));
        cx.run_until_parked();
        cancel_tx.send(true).unwrap();
        let result = task.await;
        cx.run_until_parked();

        match result {
            Err(DebugSessionToolOutput::Error { error }) => {
                assert!(
                    error.contains("cancelled by user"),
                    "expected user cancellation error, got: {error}"
                );
            }
            other => panic!("expected launch cancellation error, got: {other:?}"),
        }
        assert_eq!(
            dap_store.read_with(cx, |store, _| store.sessions().count()),
            0,
            "B5: cancelled launch must tear down the eagerly inserted session"
        );
    }

    #[gpui::test]
    async fn await_with_timeout_and_cancel_enforces_both_bounds(cx: &mut gpui::TestAppContext) {
        // SF2: verify the shared helper used by run_launch, run_control (inspect_threads),
        // and run_terminate enforces both bounded timeout and user cancellation.
        let (event_stream, _rx) = ToolCallEventStream::test();
        let timeout_task = cx.spawn(async move |cx| {
            let stalled: Task<Result<()>> = cx.spawn(async move |_| std::future::pending().await);
            await_with_timeout_and_cancel(
                stalled,
                Duration::from_secs(1),
                &event_stream,
                || "timed out waiting for threads".to_string(),
                || "cancelled by user".to_string(),
                &cx,
            )
            .await
        });
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(2));
        let err = timeout_task.await.unwrap_err();
        assert!(err.to_string().contains("timed out waiting for threads"));

        let (event_stream, _rx, mut cancel_tx) = ToolCallEventStream::test_with_cancellation();
        let cancel_task = cx.spawn(async move |cx| {
            let stalled: Task<Result<()>> = cx.spawn(async move |_| std::future::pending().await);
            await_with_timeout_and_cancel(
                stalled,
                Duration::from_secs(30),
                &event_stream,
                || "terminate timed out".to_string(),
                || "debug_session terminate cancelled by user".to_string(),
                &cx,
            )
            .await
        });
        cx.run_until_parked();
        cancel_tx.send(true).unwrap();
        let err = cancel_task.await.unwrap_err();
        assert!(err.to_string().contains("terminate cancelled by user"));
    }
}
